use std::path::Path;

use anyhow::{Context, Result};
use image::RgbaImage;
use serde::{Deserialize, Serialize};

use crate::capture::Shot;
use crate::draw::Canvas;
use crate::{Menu, Rect, Target};

/// One look at an app: its picture and everything that can be pointed at.
#[derive(Serialize, Deserialize)]
pub struct Snapshot {
    pub app: String,
    pub region: Rect,
    pub scale: f64,
    pub targets: Vec<Target>,
    /// What the closed menus hold.
    #[serde(default)]
    pub menus: Vec<Menu>,
    #[serde(skip)]
    pub pid: i32,
    #[serde(skip)]
    pub image: RgbaImage,
}

impl Snapshot {
    pub fn new(shot: &Shot, targets: Vec<Target>, menus: Vec<Menu>) -> Result<Self> {
        let (width, height) = shot.image.size();
        let mut canvas = Canvas::new(width, height, [0; 3])?;
        canvas.paste(&shot.image, width as f64, height as f64);
        let image = RgbaImage::from_raw(width as u32, height as u32, canvas.pixels().to_vec())
            .context("the picture has the wrong size")?;
        Ok(Self {
            app: shot.app.clone(),
            region: shot.region,
            scale: shot.scale,
            targets,
            menus,
            pid: shot.pid,
            image,
        })
    }

    /// Writes `NAME.json` and `NAME.png`.
    pub fn save(&self, base: &Path) -> Result<()> {
        std::fs::write(base.with_extension("json"), serde_json::to_string_pretty(self)?)?;
        self.image.save(base.with_extension("png"))?;
        Ok(())
    }

    pub fn load(base: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(base.with_extension("json"))
            .with_context(|| format!("no snapshot at {}", base.display()))?;
        let mut snapshot: Self = serde_json::from_str(&text)?;
        snapshot.image = image::open(base.with_extension("png"))?.into_rgba8();
        Ok(snapshot)
    }
}
