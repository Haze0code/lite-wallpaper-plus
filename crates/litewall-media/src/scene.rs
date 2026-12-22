//! Animated scenes: an ordinary still image plus a `<image>.lwfx` sidecar that
//! describes a precompiled shader effect. The rest of the product keeps seeing
//! an image; only the media engine animates it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use litewall_core::{Error, Json, Result};
use litewall_win::error::require;

/// Redraw rate of an animated scene.
pub const SCENE_FPS: u32 = 30;

/// Wallpaper Engine's "foliage sway" effect in its default UV mode.
pub struct SceneEffect {
    pub speed: f32,
    pub strength: f32,
    pub friction: [f32; 2],
    pub scale: f32,
    pub ratio: f32,
    /// BGRA noise texture driving the direction and phase of the sway.
    pub noise: Vec<u8>,
    pub noise_width: u32,
    pub noise_height: u32,
}

pub fn sidecar_path(image: &Path) -> PathBuf {
    let mut path = image.as_os_str().to_owned();
    path.push(".lwfx");
    PathBuf::from(path)
}

fn number(json: &Json, key: &str) -> Result<f32> {
    let value = json
        .num_field(key)
        .ok_or_else(|| Error::new(format!("scene effect field {key}")))?;
    require(
        value.is_finite() && value.abs() <= 1000.0,
        "scene effect value range",
    )?;
    Ok(value as f32)
}

/// Returns `None` for a plain image, and an error for a broken sidecar.
pub fn load(image: &Path) -> Result<Option<Arc<SceneEffect>>> {
    let sidecar = sidecar_path(image);
    if !sidecar.is_file() {
        return Ok(None);
    }
    require(
        std::fs::metadata(&sidecar).is_ok_and(|meta| meta.len() <= 64 * 1024),
        "scene effect file size",
    )?;
    let text = std::fs::read_to_string(&sidecar).map_err(|_| Error::new("scene effect file"))?;
    let json = Json::parse(&text).map_err(|_| Error::new("scene effect JSON"))?;
    require(
        json.str_field("effect") == Some("foliagesway"),
        "supported scene effect",
    )?;
    let noise_path = json
        .str_field("noise")
        .ok_or_else(|| Error::new("scene noise texture"))?;
    let noise = litewall_win::imaging::read_still(Path::new(noise_path), 1024, 1024)?;
    Ok(Some(Arc::new(SceneEffect {
        speed: number(&json, "speed")?,
        strength: number(&json, "strength")?,
        friction: [number(&json, "friction_x")?, number(&json, "friction_y")?],
        scale: number(&json, "scale")?,
        ratio: number(&json, "ratio")?,
        noise: noise.pixels,
        noise_width: noise.width,
        noise_height: noise.height,
    })))
}
