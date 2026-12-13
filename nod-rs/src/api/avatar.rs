use crate::db::Store;
use crate::util::uuid;
use serde_json::Value;

const CHARACTERS: [&str; 47] = [
    "blob",
    "diamond",
    "pill",
    "bolt",
    "star",
    "ghost",
    "drop",
    "cube",
    "sphere",
    "clover",
    "hexagon",
    "triangle",
    "robot",
    "pet",
    "rover",
    "computer",
    "ufo-2",
    "helmet",
    "bear",
    "dog",
    "penguin-2",
    "duck",
    "mushroom",
    "floppy",
    "owl",
    "elephant",
    "octopus",
    "hedgehog",
    "phone",
    "tv",
    "monitor",
    "handheld",
    "top",
    "unicycle",
    "floppy-bot",
    "cloud",
    "crystal-kite",
    "crystal-scoop-wide",
    "invader",
    "pixel-heart",
    "pixel-skull",
    "pixel-cat",
    "pixel-slime",
    "pixel-rocket",
    "pixel-cactus",
    "pixel-potion",
    "pixel-star",
];
const COLORS: [&str; 8] = [
    "pink",
    "tangerine",
    "butter",
    "leaf",
    "mint",
    "sky",
    "iris",
    "ink",
];
const HEADS: [&str; 5] = ["cap", "beanie", "headband", "headphones", "pencil"];
const FACES: [&str; 3] = ["goggles", "shades", "cateye"];
const BODIES: [&str; 1] = ["bowtie"];
const BARE: [&str; 22] = [
    "robot",
    "pet",
    "phone",
    "tv",
    "computer",
    "helmet",
    "monitor",
    "rover",
    "handheld",
    "top",
    "unicycle",
    "floppy-bot",
    "ufo-2",
    "invader",
    "pixel-heart",
    "pixel-skull",
    "pixel-cat",
    "pixel-slime",
    "pixel-rocket",
    "pixel-cactus",
    "pixel-potion",
    "pixel-star",
];
const CREATURES: [&str; 8] = [
    "bear",
    "dog",
    "penguin-2",
    "owl",
    "duck",
    "elephant",
    "octopus",
    "hedgehog",
];
const CREATURE_WEAR: [&str; 4] = ["pencil", "goggles", "shades", "cateye"];
const PRESETS: [&str; 9] = [
    "clay:bear:mint",
    "clay:owl:sky",
    "clay:robot:tangerine",
    "clay:ghost:iris",
    "clay:hedgehog:leaf",
    "clay:star:butter",
    "clay:dog:tangerine",
    "clay:clover:mint",
    "clay:duck:butter",
];
const UPLOAD_PREFIX: &str = "/api/artifacts/";
const UPLOAD_MIME: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];
const EMOJI_CHARS: usize = 12;

pub const INVALID_AVATAR: &str = "Choose a valid avatar.";
pub const INVALID_UPLOAD: &str = "Choose a PNG, JPG or WebP image for the avatar.";

fn can_wear_item(character: &str, item: &str) -> bool {
    !BARE.contains(&character) && (!CREATURES.contains(&character) || CREATURE_WEAR.contains(&item))
}

pub fn is_clay_avatar(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("clay:") else {
        return false;
    };
    let parts: Vec<&str> = rest.split(':').collect();
    if parts.len() < 2 || parts.len() > 5 {
        return false;
    }
    let (character, color) = (parts[0], parts[1]);
    if !CHARACTERS.contains(&character) || !COLORS.contains(&color) {
        return false;
    }
    if parts.len() > 2 && BARE.contains(&character) {
        return false;
    }
    let mut seen: Vec<char> = Vec::new();
    for part in &parts[2..] {
        let mut chars = part.chars();
        let (Some(slot), Some('=')) = (chars.next(), chars.next()) else {
            return false;
        };
        let item = chars.as_str();
        if seen.contains(&slot) {
            return false;
        }
        seen.push(slot);
        let listed = match slot {
            'h' => HEADS.contains(&item),
            'f' => FACES.contains(&item),
            'b' => BODIES.contains(&item),
            _ => false,
        };
        if !listed || !can_wear_item(character, item) {
            return false;
        }
    }
    true
}

pub fn pick_clay_avatar(used: &[String]) -> String {
    let free: Vec<&str> = PRESETS
        .iter()
        .copied()
        .filter(|preset| !used.iter().any(|taken| taken == preset))
        .collect();
    let choices: &[&str] = if free.is_empty() { &PRESETS } else { &free };
    let seed = uuid()
        .bytes()
        .fold(0_usize, |total, byte| total.wrapping_add(byte as usize));
    choices[seed % choices.len()].to_string()
}

pub fn upload_id(avatar: &str) -> Option<&str> {
    let id = avatar.strip_prefix(UPLOAD_PREFIX)?;
    crate::util::is_uuid(id).then_some(id)
}

pub fn is_emoji(value: &str) -> bool {
    let count = value.chars().count();
    count > 0
        && count <= EMOJI_CHARS
        && !value.is_ascii()
        && value
            .chars()
            .all(|character| !character.is_alphanumeric() && !character.is_whitespace())
}

pub fn validate(store: &Store, avatar: &str) -> Result<(), String> {
    if avatar.is_empty() || is_clay_avatar(avatar) || is_emoji(avatar) {
        return Ok(());
    }
    if avatar.starts_with(UPLOAD_PREFIX) {
        let Some(id) = upload_id(avatar) else {
            return Err(INVALID_AVATAR.to_string());
        };
        let mime = store
            .get("artifacts", id)
            .map(|artifact| {
                artifact
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            })
            .unwrap_or_default();
        return if UPLOAD_MIME.contains(&mime.as_str()) {
            Ok(())
        } else {
            Err(INVALID_UPLOAD.to_string())
        };
    }
    Err(INVALID_AVATAR.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_formats_follow_the_shared_schema() {
        assert!(is_clay_avatar("clay:bear:mint"));
        assert!(is_clay_avatar("clay:blob:pink:h=cap:f=shades:b=bowtie"));
        assert!(!is_clay_avatar("clay:robot:sky:h=cap"));
        assert!(!is_clay_avatar("clay:bear:sky:h=cap"));
        assert!(!is_clay_avatar("clay:bear:magenta"));
        assert!(!is_clay_avatar("clay:blob:pink:h=cap:h=beanie"));
        assert!(is_emoji("\u{1F9FE}"));
        assert!(!is_emoji("ab"));
        assert!(!is_emoji("<script>"));
        assert_eq!(
            upload_id("/api/artifacts/../etc"),
            None,
            "an upload path must be a UUID"
        );
        let used: Vec<String> = PRESETS.iter().take(8).map(|p| p.to_string()).collect();
        assert_eq!(pick_clay_avatar(&used), PRESETS[8]);
    }
}
