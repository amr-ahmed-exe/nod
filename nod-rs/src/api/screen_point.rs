use std::sync::Arc;

use serde_json::{Value, json};

use super::browser;
use crate::db::Store;

pub(super) const CHANGED: &str = "The page changed since Nod looked at it, so nothing was done. Read the page again, then ask again.";

#[derive(Clone)]
pub(super) struct Shot {
    pub place: Value,
    pub width: u32,
    pub height: u32,
    pub png: Arc<Vec<u8>>,
}

impl Shot {
    pub fn point(&self, args: &Value) -> Result<(f64, f64), String> {
        let at = |key: &str, side: u32| {
            args.get(key)
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite() && *value >= 0.0 && *value < f64::from(side))
                .ok_or_else(|| {
                    format!(
                        "click_at needs x and y in picture pixels; {key} must be from 0 to below {side}."
                    )
                })
        };
        Ok((at("x", self.width)?, at("y", self.height)?))
    }

    pub fn same_place(&self, found: &Value) -> bool {
        ["url", "w", "h", "sx", "sy"]
            .iter()
            .all(|key| self.place[*key] == found[*key])
    }

    pub fn mark(
        &self,
        store: &Store,
        thread: &str,
        (x, y): (f64, f64),
        prefix: &str,
    ) -> Result<(Value, Value), String> {
        let bytes = marked(&self.png, x, y)?;
        let artifact = browser::save_screenshot(store, thread, &bytes, prefix)?;
        let point = json!({
            "x": x.round() as u64,
            "y": y.round() as u64,
            "width": self.width,
            "height": self.height,
        });
        Ok((artifact, point))
    }
}

fn marked(png: &[u8], x: f64, y: f64) -> Result<Vec<u8>, String> {
    let mut picture = image::load_from_memory(png)
        .map_err(|error| format!("The screenshot could not be read: {error}"))?
        .to_rgb8();
    let (width, height) = picture.dimensions();
    let (center_x, center_y) = (x.round() as i64, y.round() as i64);
    for dy in -24_i64..=24 {
        for dx in -24_i64..=24 {
            let distance = ((dx * dx + dy * dy) as f64).sqrt();
            let ring = (13.0..=17.0).contains(&distance);
            let cross = (dx.abs() <= 1 || dy.abs() <= 1) && (5.0..=24.0).contains(&distance);
            if !ring && !cross {
                continue;
            }
            let (at_x, at_y) = (center_x + dx, center_y + dy);
            if at_x >= 0 && at_y >= 0 && at_x < i64::from(width) && at_y < i64::from(height) {
                picture.put_pixel(at_x as u32, at_y as u32, image::Rgb([230, 20, 60]));
            }
        }
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|error| format!("The screenshot could not be marked: {error}"))?;
    Ok(bytes.into_inner())
}
