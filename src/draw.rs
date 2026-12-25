use anyhow::{Context, Result};
use image::RgbaImage;
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGInterpolationQuality,
};

use crate::capture::Image;
use crate::snapshot::Snapshot;
use crate::{Source, Target};

/// RGBA pixels that screenshots and boxes can be drawn onto.
pub struct Canvas {
    // Declared first so it is dropped before the pixels it points to.
    context: CFRetained<CGContext>,
    data: Vec<u8>,
    width: usize,
    height: usize,
}

impl Canvas {
    pub fn new(width: usize, height: usize, [r, g, b]: [u8; 3]) -> Result<Self> {
        let mut data = [r, g, b, 255].repeat(width * height);
        let space = CGColorSpace::new_device_rgb().context("no colour space")?;
        let context = unsafe {
            CGBitmapContextCreate(
                data.as_mut_ptr().cast(),
                width,
                height,
                8,
                width * 4,
                Some(&space),
                CGImageAlphaInfo::PremultipliedLast.0,
            )
        }
        .context("could not make a drawing canvas")?;
        Ok(Self { context, data, width, height })
    }

    /// Draws the image at the top left, resized to the given size.
    pub fn paste(&mut self, image: &Image, width: f64, height: f64) {
        CGContext::set_interpolation_quality(Some(&self.context), CGInterpolationQuality::High);
        let at = CGPoint::new(0.0, self.height as f64 - height);
        let area = CGRect::new(at, CGSize::new(width, height));
        CGContext::draw_image(Some(&self.context), area, Some(&image.0));
    }

    pub fn pixels(&self) -> &[u8] {
        &self.data
    }

    fn fill(&mut self, x: i64, y: i64, w: i64, h: i64, [r, g, b]: [u8; 3]) {
        for row in y.max(0)..(y + h).min(self.height as i64) {
            for column in x.max(0)..(x + w).min(self.width as i64) {
                let i = (row as usize * self.width + column as usize) * 4;
                self.data[i..i + 4].copy_from_slice(&[r, g, b, 255]);
            }
        }
    }

    fn outline(&mut self, x: i64, y: i64, w: i64, h: i64, line: i64, color: [u8; 3]) {
        self.fill(x, y, w, line, color);
        self.fill(x, y + h - line, w, line, color);
        self.fill(x, y, line, h, color);
        self.fill(x + w - line, y, line, h, color);
    }

    fn number(&mut self, value: usize, x: i64, y: i64, dot: i64, color: [u8; 3]) {
        let text = value.to_string();
        self.fill(x, y, (text.len() as i64 * 4 + 1) * dot, 7 * dot, color);
        for (i, digit) in text.bytes().enumerate() {
            let left = x + dot + i as i64 * 4 * dot;
            for (row, bits) in DIGITS[(digit - b'0') as usize].iter().enumerate() {
                for column in 0..3 {
                    if bits >> (2 - column) & 1 == 1 {
                        self.fill(left + column * dot, y + dot + row as i64 * dot, dot, dot, [255; 3]);
                    }
                }
            }
        }
    }
}

const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7], [2, 6, 2, 2, 7], [7, 1, 7, 4, 7], [7, 1, 7, 1, 7], [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7], [7, 4, 7, 5, 7], [7, 1, 1, 1, 1], [7, 5, 7, 5, 7], [7, 5, 7, 1, 7],
];

/// The screenshot with every given target boxed and numbered. `dot` is the size
/// of the numbers' pixels.
pub fn numbered<'a>(
    snapshot: &Snapshot,
    targets: impl Iterator<Item = &'a Target>,
    dot: i64,
) -> Result<RgbaImage> {
    let (width, height) = snapshot.image.dimensions();
    let mut canvas = Canvas::new(width as usize, height as usize, [0; 3])?;
    canvas.data.copy_from_slice(snapshot.image.as_raw());
    for target in targets {
        let color = match target.source {
            Source::Accessibility => [0, 140, 60],
            Source::Text => [30, 90, 230],
            Source::Icon => [220, 40, 60],
        };
        let r = target.rect;
        let place = |v: f64| (v * snapshot.scale).round() as i64;
        let (x, y) = (place(r.x - snapshot.region.x), place(r.y - snapshot.region.y));
        canvas.outline(x, y, place(r.w), place(r.h), (dot + 1) / 2, color);
        canvas.number(target.id, x, y - 7 * dot, dot, color);
    }
    RgbaImage::from_raw(width, height, canvas.data).context("the picture has the wrong size")
}
