use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_core_ml::{
    MLComputeUnits, MLDictionaryFeatureProvider, MLFeatureProvider, MLFeatureValue, MLModel,
    MLModelConfiguration, MLMultiArray, MLMultiArrayDataType,
};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSNumber, NSString, NSURL};

use crate::capture::Shot;
use crate::draw::Canvas;
use crate::{Rect, Source, Target};

const SIDE: usize = 1280;
const SURE_ENOUGH: f32 = 0.05;
const SAME_BOX: f64 = 0.45;

/// OmniParser's detector: finds anything that looks clickable, without naming it.
pub struct Icons(Retained<MLModel>);

impl Icons {
    /// Loads the `.mlpackage`. The first time, it is compiled for this Mac and kept in `folder`.
    pub fn load(package: &Path, folder: &Path) -> Result<Self> {
        let compiled = folder.join(package.file_stem().context("no detector name")?).with_extension("mlmodelc");
        if !compiled.exists() {
            if !package.exists() {
                bail!("no icon detector at {}", package.display());
            }
            #[allow(deprecated)]
            let made = unsafe { MLModel::compileModelAtURL_error(&url(package)) }.map_err(explain)?;
            let made = made.path().context("no compiled model")?.to_string();
            std::fs::create_dir_all(folder)?;
            // Moved into place at the end, so a half-written copy is never loaded.
            let part = compiled.with_extension("part");
            let status = std::process::Command::new("cp").arg("-R").arg(format!("{made}/")).arg(&part).status()?;
            if !status.success() {
                bail!("could not save the compiled detector");
            }
            std::fs::rename(&part, &compiled)?;
        }
        let config = unsafe { MLModelConfiguration::new() };
        unsafe { config.setComputeUnits(MLComputeUnits::CPUAndGPU) };
        let model = unsafe { MLModel::modelWithContentsOfURL_configuration_error(&url(&compiled), &config) };
        Ok(Self(model.map_err(explain)?))
    }

    pub fn find(&self, shot: &Shot) -> Result<Vec<Target>> {
        autoreleasepool(|_| {
            let (width, height) = shot.image.size();
            let shrink = (SIDE as f64 / width as f64).min(SIDE as f64 / height as f64);
            let mut canvas = Canvas::new(SIDE, SIDE, [114, 114, 114])?;
            canvas.paste(&shot.image, width as f64 * shrink, height as f64 * shrink);

            let output = self.run(canvas.pixels())?;
            let to_points = 1.0 / (shrink * shot.scale);
            let mut boxes: Vec<(Rect, f32)> = output
                .chunks_exact(5)
                .filter(|b| b[4] > SURE_ENOUGH)
                .map(|b| {
                    let [x1, y1, x2, y2] = [b[0], b[1], b[2], b[3]].map(|v| v as f64 * to_points);
                    let rect = Rect::new(shot.region.x + x1, shot.region.y + y1, x2 - x1, y2 - y1);
                    (rect.clip(&shot.region), b[4])
                })
                .filter(|(rect, _)| rect.w >= 6.0 && rect.h >= 6.0)
                .collect();
            Ok(strongest(&mut boxes)
                .into_iter()
                .map(|rect| Target::new(rect, "", "icon", Source::Icon))
                .collect())
        })
    }

    /// Takes RGBA pixels and returns rows of x1, y1, x2, y2, score.
    fn run(&self, pixels: &[u8]) -> Result<Vec<f32>> {
        let shape = [1, 3, SIDE, SIDE].map(NSNumber::new_usize);
        let input = unsafe {
            MLMultiArray::initWithShape_dataType_error(
                MLMultiArray::alloc(),
                &NSArray::from_retained_slice(&shape),
                MLMultiArrayDataType::Float32,
            )
        }
        .map_err(explain)?;
        #[allow(deprecated)]
        let data = unsafe {
            std::slice::from_raw_parts_mut(input.dataPointer().as_ptr() as *mut f32, 3 * SIDE * SIDE)
        };
        for (i, pixel) in pixels.chunks_exact(4).enumerate() {
            for channel in 0..3 {
                data[channel * SIDE * SIDE + i] = pixel[channel] as f32 / 255.0;
            }
        }

        let value = unsafe { MLFeatureValue::featureValueWithMultiArray(&input) };
        let value: &AnyObject = &value;
        let features = NSDictionary::from_slices(&[&*NSString::from_str("image")], &[value]);
        let features = unsafe {
            MLDictionaryFeatureProvider::initWithDictionary_error(MLDictionaryFeatureProvider::alloc(), &features)
        }
        .map_err(explain)?;
        let result = unsafe { self.0.predictionFromFeatures_error(ProtocolObject::from_ref(&*features)) }
            .map_err(explain)?;
        let boxes = unsafe { result.featureValueForName(&NSString::from_str("boxes")) }
            .and_then(|v| unsafe { v.multiArrayValue() })
            .context("the detector returned no boxes")?;
        if unsafe { boxes.dataType() } != MLMultiArrayDataType::Float32 {
            bail!("the detector returned an unexpected number type");
        }
        let count = unsafe { boxes.count() } as usize;
        #[allow(deprecated)]
        let data = unsafe { std::slice::from_raw_parts(boxes.dataPointer().as_ptr() as *const f32, count) };
        Ok(data.to_vec())
    }
}

/// Keeps the best box wherever several cover the same thing.
fn strongest(boxes: &mut [(Rect, f32)]) -> Vec<Rect> {
    boxes.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut kept: Vec<Rect> = Vec::new();
    for (rect, _) in boxes.iter() {
        if kept.iter().all(|k| k.iou(rect) < SAME_BOX) {
            kept.push(*rect);
        }
    }
    kept
}

fn url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}

fn explain(error: Retained<NSError>) -> anyhow::Error {
    anyhow!("Core ML: {}", error.localizedDescription())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the detector: WHEREZIT_DETECTOR=path/to/icon_detect_v3.mlpackage
    #[test]
    #[ignore]
    fn detector_compiles_and_finds_a_button() {
        let package = std::env::var("WHEREZIT_DETECTOR").unwrap();
        let folder = std::env::temp_dir().join(format!("wherezit-detector-{}", std::process::id()));
        let icons = Icons::load(Path::new(&package), &folder).unwrap();
        // A dark button on a light page. Too plain to score high, but its box should be exact.
        let mut pixels = vec![235u8; SIDE * SIDE * 4];
        for y in 600..660 {
            for x in 500..700 {
                pixels[(y * SIDE + x) * 4..][..3].fill(40);
            }
        }
        let rows = icons.run(&pixels).unwrap();
        let button = Rect::new(500.0, 600.0, 200.0, 60.0);
        assert!(rows.chunks(5).any(|r| {
            let [x1, y1, x2, y2] = [r[0], r[1], r[2], r[3]].map(f64::from);
            r[4] > 0.01 && Rect::new(x1, y1, x2 - x1, y2 - y1).iou(&button) > 0.9
        }));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn overlapping_boxes_keep_the_surest() {
        let sure = Rect::new(0.0, 0.0, 10.0, 10.0);
        let apart = Rect::new(50.0, 0.0, 10.0, 10.0);
        let mut boxes = [(Rect::new(1.0, 0.0, 10.0, 10.0), 0.3), (sure, 0.9), (apart, 0.2)];
        assert_eq!(strongest(&mut boxes), vec![sure, apart]);
    }
}
