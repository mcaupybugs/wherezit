pub mod ax;
pub mod capture;
pub mod draw;
pub mod guide;
pub mod hotkey;
pub mod icons;
pub mod merge;
pub mod model;
pub mod models;
pub mod ocr;
pub mod overlay;
pub mod place;
pub mod scan;
pub mod single;
pub mod snapshot;
pub mod ui;
pub mod voice;

use serde::{Deserialize, Serialize};

/// A box in screen points, measured from the top left of the main display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    pub fn area(&self) -> f64 {
        self.w.max(0.0) * self.h.max(0.0)
    }

    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn contains(&self, (x, y): (f64, f64)) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }

    pub fn overlap(&self, other: &Rect) -> f64 {
        let w = (self.x + self.w).min(other.x + other.w) - self.x.max(other.x);
        let h = (self.y + self.h).min(other.y + other.h) - self.y.max(other.y);
        w.max(0.0) * h.max(0.0)
    }

    /// Shared area over combined area: 1 is the same box, 0 is no contact.
    pub fn iou(&self, other: &Rect) -> f64 {
        let shared = self.overlap(other);
        shared / (self.area() + other.area() - shared).max(f64::MIN_POSITIVE)
    }

    /// The part of this box that lies within `area`.
    pub fn clip(&self, area: &Rect) -> Rect {
        let (x, y) = (self.x.max(area.x), self.y.max(area.y));
        let right = (self.x + self.w).min(area.x + area.w);
        let bottom = (self.y + self.h).min(area.y + area.h);
        Rect::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0))
    }

    pub fn union(&self, other: &Rect) -> Rect {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        let right = (self.x + self.w).max(other.x + other.w);
        let bottom = (self.y + self.h).max(other.y + other.h);
        Rect::new(x, y, right - x, bottom - y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Accessibility,
    Text,
    Icon,
}

/// What a closed menu holds.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Menu {
    pub name: String,
    pub items: Vec<String>,
}

/// Something on screen that the arrow could point at.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Target {
    pub id: usize,
    pub rect: Rect,
    pub name: String,
    pub role: String,
    pub source: Source,
}

impl Target {
    pub fn new(rect: Rect, name: impl Into<String>, role: impl Into<String>, source: Source) -> Self {
        Self { id: 0, rect, name: name.into(), role: role.into(), source }
    }
}
