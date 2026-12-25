use anyhow::{Result, anyhow};
use objc2::AnyThread;
use objc2::rc::autoreleasepool;
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSArray, NSDictionary, NSRange};
use objc2_vision::{
    VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
};

use crate::capture::Shot;
use crate::Rect;

pub struct Word {
    pub text: String,
    pub rect: Rect,
}

/// Reads the text on screen with Apple Vision, as lines of words.
pub fn find(shot: &Shot) -> Result<Vec<Vec<Word>>> {
    autoreleasepool(|_| {
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        // Correction turns short labels such as "LUTs" into ordinary words.
        request.setUsesLanguageCorrection(false);

        let handler = unsafe {
            VNImageRequestHandler::initWithCGImage_options(
                VNImageRequestHandler::alloc(),
                &shot.image.0,
                &NSDictionary::new(),
            )
        };
        let requests: &VNRequest = &request;
        handler
            .performRequests_error(&NSArray::from_slice(&[requests]))
            .map_err(|e| anyhow!("text recognition failed: {}", e.localizedDescription()))?;

        let region = shot.region;
        let mut found = Vec::new();
        for line in request.results().iter().flat_map(|r| r.iter()) {
            let Some(best) = line.topCandidates(1).firstObject() else { continue };
            let line_box = place(unsafe { line.boundingBox() }, &region);
            let text = best.string().to_string();
            let mut words = Vec::new();
            let mut at = 0;
            for word in text.split(' ') {
                let length = word.encode_utf16().count();
                let range = NSRange::new(at, length);
                at += length + 1;
                if length == 0 {
                    continue;
                }
                let rect = match unsafe { best.boundingBoxForRange_error(range) } {
                    Ok(word_box) => place(unsafe { word_box.boundingBox() }, &region),
                    Err(_) => line_box,
                };
                words.push(Word { text: word.to_string(), rect });
            }
            found.push(words);
        }
        Ok(found)
    })
}

/// Vision measures from the bottom left, as fractions of the image.
fn place(b: CGRect, region: &Rect) -> Rect {
    Rect::new(
        region.x + b.origin.x * region.w,
        region.y + (1.0 - b.origin.y - b.size.height) * region.h,
        b.size.width * region.w,
        b.size.height * region.h,
    )
}
