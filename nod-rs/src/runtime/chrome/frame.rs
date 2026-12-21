use super::MAX_MESSAGE_BYTES;
use std::fmt;
use std::io::{self, BufRead, Read};

#[derive(Debug)]
pub enum FrameError {
    Empty,
    TooLarge(usize),
    Truncated,
    NotJson(String),
    Io(io::Error),
}

impl fmt::Display for FrameError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(formatter, "Chrome sent an empty message."),
            Self::TooLarge(size) => write!(
                formatter,
                "A message of {size} bytes is larger than the {MAX_MESSAGE_BYTES} byte limit."
            ),
            Self::Truncated => write!(formatter, "The message ended before its announced length."),
            Self::NotJson(reason) => write!(formatter, "The message is not valid JSON: {reason}"),
            Self::Io(error) => write!(formatter, "{error}"),
        }
    }
}

impl From<io::Error> for FrameError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub fn encode_frame(payload: &[u8]) -> Result<Vec<u8>, FrameError> {
    if payload.is_empty() {
        return Err(FrameError::Empty);
    }
    if payload.len() > MAX_MESSAGE_BYTES {
        return Err(FrameError::TooLarge(payload.len()));
    }
    let mut frame = Vec::with_capacity(payload.len() + 4);
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    Ok(frame)
}

pub fn read_frame<R: Read>(reader: &mut R) -> Result<Option<Vec<u8>>, FrameError> {
    let mut header = [0u8; 4];
    let mut filled = 0;
    while filled < header.len() {
        match reader.read(&mut header[filled..]) {
            Ok(0) if filled == 0 => return Ok(None),
            Ok(0) => return Err(FrameError::Truncated),
            Ok(count) => filled += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
    let length = u32::from_le_bytes(header) as usize;
    if length == 0 {
        return Err(FrameError::Empty);
    }
    if length > MAX_MESSAGE_BYTES {
        return Err(FrameError::TooLarge(length));
    }
    let mut payload = vec![0u8; length];
    reader.read_exact(&mut payload).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            FrameError::Truncated
        } else {
            error.into()
        }
    })?;
    Ok(Some(payload))
}

pub fn frame_to_line(payload: &[u8]) -> Result<String, FrameError> {
    let value: serde_json::Value =
        serde_json::from_slice(payload).map_err(|error| FrameError::NotJson(error.to_string()))?;
    if !value.is_object() {
        return Err(FrameError::NotJson(
            "the message is not an object".to_string(),
        ));
    }
    Ok(value.to_string())
}

pub fn read_line_capped<R: BufRead>(reader: &mut R, cap: usize) -> io::Result<Option<Vec<u8>>> {
    let mut line: Vec<u8> = Vec::new();
    loop {
        let available = match reader.fill_buf() {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if available.is_empty() {
            return if line.is_empty() {
                Ok(None)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "The connection closed in the middle of a line.",
                ))
            };
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let take = newline.unwrap_or(available.len());
        if line.len() + take > cap {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("A line is longer than the {cap} byte limit."),
            ));
        }
        line.extend_from_slice(&available[..take]);
        let consumed = newline.map_or(take, |_| take + 1);
        reader.consume(consumed);
        if newline.is_some() {
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return Ok(Some(line));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor};

    struct OneByteAtATime<R: Read>(R);

    impl<R: Read> Read for OneByteAtATime<R> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let limit = buffer.len().min(1);
            self.0.read(&mut buffer[..limit])
        }
    }

    #[test]
    fn a_frame_round_trips_and_a_split_read_still_decodes() {
        let message = br#"{"type":"hello","version":"0.1.0"}"#;
        let bytes = encode_frame(message).unwrap();
        assert_eq!(&bytes[..4], &(message.len() as u32).to_le_bytes());
        let mut reader = OneByteAtATime(Cursor::new(bytes));
        assert_eq!(read_frame(&mut reader).unwrap().unwrap(), message);
        assert!(read_frame(&mut reader).unwrap().is_none());
    }

    #[test]
    fn two_frames_in_a_row_are_read_in_order() {
        let mut bytes = encode_frame(b"{\"a\":1}").unwrap();
        bytes.extend(encode_frame(b"{\"b\":2}").unwrap());
        let mut reader = Cursor::new(bytes);
        assert_eq!(read_frame(&mut reader).unwrap().unwrap(), b"{\"a\":1}");
        assert_eq!(read_frame(&mut reader).unwrap().unwrap(), b"{\"b\":2}");
        assert!(read_frame(&mut reader).unwrap().is_none());
    }

    #[test]
    fn zero_length_oversize_and_truncated_frames_are_errors() {
        assert!(matches!(encode_frame(b""), Err(FrameError::Empty)));
        assert!(matches!(
            encode_frame(&vec![b'x'; MAX_MESSAGE_BYTES + 1]),
            Err(FrameError::TooLarge(_))
        ));
        assert!(encode_frame(&vec![b'x'; MAX_MESSAGE_BYTES]).is_ok());
        assert!(matches!(
            read_frame(&mut Cursor::new(0u32.to_le_bytes().to_vec())),
            Err(FrameError::Empty)
        ));
        let oversize = (MAX_MESSAGE_BYTES as u32 + 1).to_le_bytes().to_vec();
        assert!(matches!(
            read_frame(&mut Cursor::new(oversize)),
            Err(FrameError::TooLarge(_))
        ));
        let mut short = 10u32.to_le_bytes().to_vec();
        short.extend_from_slice(b"{\"a\"");
        assert!(matches!(
            read_frame(&mut Cursor::new(short)),
            Err(FrameError::Truncated)
        ));
        assert!(matches!(
            read_frame(&mut Cursor::new(vec![1, 0])),
            Err(FrameError::Truncated)
        ));
    }

    #[test]
    fn only_a_json_object_becomes_one_line() {
        assert_eq!(
            frame_to_line(b"{\"a\":\n 1,\n\"b\":\"x\\ny\"}").unwrap(),
            "{\"a\":1,\"b\":\"x\\ny\"}"
        );
        assert!(matches!(frame_to_line(b"[1]"), Err(FrameError::NotJson(_))));
        assert!(matches!(
            frame_to_line(b"nope"),
            Err(FrameError::NotJson(_))
        ));
        assert!(matches!(
            frame_to_line(&[0xff, 0xfe]),
            Err(FrameError::NotJson(_))
        ));
    }

    #[test]
    fn a_line_is_read_up_to_its_cap_and_no_further() {
        let mut reader = BufReader::with_capacity(4, Cursor::new(b"abc\r\ndefgh\nlast".to_vec()));
        assert_eq!(read_line_capped(&mut reader, 5).unwrap().unwrap(), b"abc");
        assert_eq!(read_line_capped(&mut reader, 5).unwrap().unwrap(), b"defgh");
        assert!(read_line_capped(&mut reader, 5).is_err());
        let mut long = BufReader::new(Cursor::new(b"abcdef\n".to_vec()));
        let error = read_line_capped(&mut long, 5).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        let mut empty = BufReader::new(Cursor::new(Vec::new()));
        assert!(read_line_capped(&mut empty, 5).unwrap().is_none());
    }
}
