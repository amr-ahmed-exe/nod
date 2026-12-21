use sha2::{Digest, Sha256, Sha512};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    Sha1,
    Sha256,
    Sha512,
}

pub struct Settings {
    pub secret: Vec<u8>,
    pub algorithm: Algorithm,
    pub digits: u32,
    pub period: u64,
}

fn base32(value: &str) -> Option<Vec<u8>> {
    let mut bits: u32 = 0;
    let mut have: u32 = 0;
    let mut out = Vec::new();
    for character in value.chars().filter(|c| !c.is_whitespace() && *c != '-') {
        if character == '=' {
            break;
        }
        let digit = match character.to_ascii_uppercase() {
            letter @ 'A'..='Z' => letter as u32 - 'A' as u32,
            digit @ '2'..='7' => digit as u32 - '2' as u32 + 26,
            _ => return None,
        };
        bits = (bits << 5) | digit;
        have += 5;
        if have >= 8 {
            have -= 8;
            out.push(((bits >> have) & 0xff) as u8);
            bits &= (1 << have) - 1;
        }
    }
    (!out.is_empty()).then_some(out)
}

fn parameter(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then(|| crate::util::percent_decode(value))
    })
}

pub fn settings(uri: &str) -> Result<Settings, String> {
    let invalid = || "The saved authenticator key could not be read.".to_string();
    let (_, query) = uri.split_once('?').ok_or_else(invalid)?;
    let secret = base32(&parameter(query, "secret").ok_or_else(invalid)?).ok_or_else(invalid)?;
    let algorithm = match parameter(query, "algorithm")
        .unwrap_or_else(|| "SHA1".to_string())
        .to_ascii_uppercase()
        .as_str()
    {
        "SHA1" => Algorithm::Sha1,
        "SHA256" => Algorithm::Sha256,
        "SHA512" => Algorithm::Sha512,
        _ => return Err(invalid()),
    };
    let digits: u32 = parameter(query, "digits")
        .unwrap_or_else(|| "6".to_string())
        .parse()
        .map_err(|_| invalid())?;
    let period: u64 = parameter(query, "period")
        .unwrap_or_else(|| "30".to_string())
        .parse()
        .map_err(|_| invalid())?;
    if !(6..=8).contains(&digits) || !(1..=300).contains(&period) {
        return Err(invalid());
    }
    Ok(Settings {
        secret,
        algorithm,
        digits,
        period,
    })
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in message.chunks(64) {
        let mut words = [0u32; 80];
        for (index, word) in block.chunks(4).enumerate() {
            words[index] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for index in 16..80 {
            words[index] =
                (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16])
                    .rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (index, word) in words.iter().enumerate() {
            let (mix, constant) = match index {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(mix)
                .wrapping_add(e)
                .wrapping_add(constant)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = next;
        }
        for (slot, value) in state.iter_mut().zip([a, b, c, d, e]) {
            *slot = slot.wrapping_add(value);
        }
    }
    let mut out = [0u8; 20];
    for (index, word) in state.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn hash(algorithm: Algorithm, data: &[u8]) -> Vec<u8> {
    match algorithm {
        Algorithm::Sha1 => sha1(data).to_vec(),
        Algorithm::Sha256 => Sha256::digest(data).to_vec(),
        Algorithm::Sha512 => Sha512::digest(data).to_vec(),
    }
}

fn hmac(algorithm: Algorithm, key: &[u8], message: &[u8]) -> Vec<u8> {
    let block = if algorithm == Algorithm::Sha512 {
        128
    } else {
        64
    };
    let mut key = if key.len() > block {
        hash(algorithm, key)
    } else {
        key.to_vec()
    };
    key.resize(block, 0);
    let mut inner: Vec<u8> = key.iter().map(|byte| byte ^ 0x36).collect();
    inner.extend_from_slice(message);
    let mut outer: Vec<u8> = key.iter().map(|byte| byte ^ 0x5c).collect();
    outer.extend_from_slice(&hash(algorithm, &inner));
    hash(algorithm, &outer)
}

pub fn code_at(settings: &Settings, unix_seconds: u64) -> String {
    let counter = (unix_seconds / settings.period).to_be_bytes();
    let digest = hmac(settings.algorithm, &settings.secret, &counter);
    let offset = (digest[digest.len() - 1] & 0x0f) as usize;
    let truncated = u32::from_be_bytes([
        digest[offset] & 0x7f,
        digest[offset + 1],
        digest[offset + 2],
        digest[offset + 3],
    ]);
    let modulus = 10u32.pow(settings.digits);
    format!(
        "{:0width$}",
        truncated % modulus,
        width = settings.digits as usize
    )
}

pub fn code(uri: &str, unix_seconds: u64) -> Result<String, String> {
    settings(uri).map(|settings| code_at(&settings, unix_seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eight(algorithm: Algorithm, secret: &[u8], time: u64) -> String {
        code_at(
            &Settings {
                secret: secret.to_vec(),
                algorithm,
                digits: 8,
                period: 30,
            },
            time,
        )
    }

    #[test]
    fn matches_the_rfc_6238_vectors() {
        let sha1_secret = b"12345678901234567890";
        let sha256_secret = b"12345678901234567890123456789012";
        let sha512_secret = b"1234567890123456789012345678901234567890123456789012345678901234";
        let vectors = [
            (59, "94287082", "46119246", "90693936"),
            (1111111109, "07081804", "68084774", "25091201"),
            (1111111111, "14050471", "67062674", "99943326"),
            (1234567890, "89005924", "91819424", "93441116"),
            (2000000000, "69279037", "90698825", "38618901"),
            (20000000000, "65353130", "77737706", "47863826"),
        ];
        for (time, one, two_five_six, five_twelve) in vectors {
            assert_eq!(
                eight(Algorithm::Sha1, sha1_secret, time),
                one,
                "sha1 {time}"
            );
            assert_eq!(
                eight(Algorithm::Sha256, sha256_secret, time),
                two_five_six,
                "sha256 {time}"
            );
            assert_eq!(
                eight(Algorithm::Sha512, sha512_secret, time),
                five_twelve,
                "sha512 {time}"
            );
        }
    }

    #[test]
    fn reads_a_saved_key_with_its_digits_and_period() {
        let uri = "otpauth://totp/?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&algorithm=SHA1&digits=6&period=30";
        assert_eq!(code(uri, 59).unwrap(), "287082");
        let slow = "otpauth://totp/?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&algorithm=SHA1&digits=8&period=60";
        assert_eq!(code(slow, 59).unwrap().len(), 8);
        assert!(code("otpauth://totp/?secret=!!&digits=6", 1).is_err());
        assert!(code("otpauth://totp/?secret=GEZDGNBVGY3TQOJQ&digits=12", 1).is_err());
        assert!(code("otpauth://totp/?secret=GEZDGNBVGY3TQOJQ&period=0", 1).is_err());
        assert!(code("no query", 1).is_err());
    }
}
