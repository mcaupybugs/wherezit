use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSColor, NSEventMask, NSFont,
    NSFontAttributeName, NSFontWeightSemibold, NSForegroundColorAttributeName, NSScreen,
    NSStringDrawing, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_foundation::{CFRetained, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGColor, CGEvent, CGEventSource, CGEventSourceStateID, CGEventType, CGMutablePath, CGPath,
};
use objc2_foundation::{NSAttributedString, NSDate, NSDictionary, NSNumber, NSString, NSDefaultRunLoopMode};
use objc2_quartz_core::{
    CABasicAnimation, CACurrentMediaTime, CALayer, CAMediaTiming, CAShapeLayer, CATextLayer,
    kCAFillModeBackwards, kCALineCapRound, kCALineJoinRound, kCATruncationEnd,
};

use crate::Rect;
use crate::place::{Plan, plan};

/// Above menus, which sit at 101.
const LEVEL: isize = 102;
const WIDEST_CAPTION: f64 = 360.0;
const HEAD: f64 = 17.0;
const FROM_BOTTOM: f64 = 120.0;

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Clicked,
    TimedOut,
}

/// A see-through window over one screen. Clicks pass through to the app below.
pub struct Overlay(Retained<NSWindow>);

impl Overlay {
    /// Points an arrow at the target. Call it on the main thread.
    pub fn arrow(target: &Rect, caption: &str) -> Result<Self> {
        Self::draw(Some(target), caption)
    }

    /// Shows a short message near the bottom of the main screen.
    pub fn message(text: &str) -> Result<Self> {
        Self::draw(None, text)
    }

    fn draw(target: Option<&Rect>, caption: &str) -> Result<Self> {
        let main = MainThreadMarker::new().context("the arrow must be drawn on the main thread")?;
        let app = NSApplication::sharedApplication(main);
        // No Dock icon, and the app being used keeps the keyboard.
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

        let screens = NSScreen::screens(main);
        let height = screens.firstObject().context("no display")?.frame().size.height;
        // AppKit measures up from the bottom of the main screen; targets measure down from its top.
        let flip = |f: CGRect| {
            Rect::new(f.origin.x, height - f.origin.y - f.size.height, f.size.width, f.size.height)
        };
        let screen = screens
            .iter()
            .find(|s| target.is_none_or(|t| flip(s.frame()).contains(t.center())))
            .context("the target is not on any screen")?;
        let area = flip(screen.frame());

        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(main),
                screen.frame(),
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(false);
        window.setIgnoresMouseEvents(true);
        window.setLevel(LEVEL);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );

        let view = window.contentView().context("no view")?;
        view.setWantsLayer(true);
        // AppKit resets the flip on a view's own layer, so the drawing gets one of its own.
        let stage = CALayer::new();
        stage.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), screen.frame().size));
        stage.setGeometryFlipped(true);
        view.layer().context("no layer")?.addSublayer(&stage);

        let text = Caption::new(caption);
        let scale = screen.backingScaleFactor();
        let spot = match target {
            Some(target) => {
                let local = Rect::new(target.x - area.x, target.y - area.y, target.w, target.h);
                let place = plan(&local, &Rect::new(0.0, 0.0, area.w, area.h), text.size);
                draw_arrow(&stage, &local, &place, scale);
                place.caption
            }
            None => {
                let (w, h) = text.size;
                Rect::new((area.w - w) / 2.0, area.h - h - FROM_BOTTOM, w, h)
            }
        };
        draw_caption(&stage, &spot, &text, if target.is_some() { 0.2 } else { 0.0 }, scale);
        window.orderFrontRegardless();
        Ok(Self(window))
    }

    /// Keeps the arrow up until the target is clicked or time runs out.
    pub fn wait(&self, target: &Rect, limit: Duration) -> Outcome {
        let start = Instant::now();
        let mut clicks = Clicks::new();
        while start.elapsed() < limit {
            tick();
            if clicks.next().is_some_and(|at| target.contains(at)) {
                return Outcome::Clicked;
            }
        }
        Outcome::TimedOut
    }
}

/// Lets macOS draw and deliver events for a moment.
pub fn tick() {
    let Some(main) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(main);
    let until = NSDate::dateWithTimeIntervalSinceNow(0.03);
    let next = || unsafe {
        app.nextEventMatchingMask_untilDate_inMode_dequeue(
            NSEventMask::Any,
            Some(&until),
            NSDefaultRunLoopMode,
            true,
        )
    };
    while let Some(event) = next() {
        app.sendEvent(&event);
    }
}

/// Notices left clicks anywhere, without getting in their way.
pub struct Clicks(u32);

impl Clicks {
    pub fn new() -> Self {
        Self(Self::count())
    }

    /// Where the mouse was clicked since the last call, if it was.
    pub fn next(&mut self) -> Option<(f64, f64)> {
        let now = Self::count();
        (std::mem::replace(&mut self.0, now) != now).then(|| {
            let mouse = CGEvent::location(CGEvent::new(None).as_deref());
            (mouse.x, mouse.y)
        })
    }

    fn count() -> u32 {
        let state = CGEventSourceStateID::CombinedSessionState;
        CGEventSource::counter_for_event_type(state, CGEventType::LeftMouseDown)
    }
}

impl Default for Clicks {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.0.close();
    }
}

struct Caption {
    text: Retained<NSAttributedString>,
    size: (f64, f64),
    line: f64,
}

impl Caption {
    fn new(text: &str) -> Self {
        let font = NSFont::systemFontOfSize_weight(16.0, unsafe { NSFontWeightSemibold });
        let color = NSColor::colorWithSRGBRed_green_blue_alpha(0.1, 0.1, 0.12, 1.0);
        let (font, color): (&AnyObject, &AnyObject) = (&font, &color);
        let style = unsafe {
            NSDictionary::from_slices(&[NSFontAttributeName, NSForegroundColorAttributeName], &[font, color])
        };
        let text = NSString::from_str(text);
        let size = unsafe { text.sizeWithAttributes(Some(&style)) };
        let text = unsafe { NSAttributedString::new_with_attributes(&text, &style) };
        let width = (size.width.ceil() + 30.0).min(WIDEST_CAPTION);
        Self { text, size: (width, size.height.ceil() + 16.0), line: size.height.ceil() }
    }
}

fn draw_arrow(stage: &CALayer, target: &Rect, place: &Plan, scale: CGFloat) {
    let accent = CGColor::new_srgb(1.0, 0.33, 0.12, 1.0);
    let white = CGColor::new_srgb(1.0, 1.0, 1.0, 1.0);
    let clear = CGColor::new_srgb(0.0, 0.0, 0.0, 0.0);

    // White under colour, so it stands out on light and dark apps alike.
    let grown = Rect::new(target.x - 4.0, target.y - 4.0, target.w + 8.0, target.h + 8.0);
    let ring = rounded(&grown, 7.0);
    let arrow = arrow(place);
    let (ring, arrow): (&CGPath, &CGPath) = (&ring, &arrow);
    for (path, color, width) in [
        (ring, &white, 5.0),
        (ring, &accent, 2.5),
        (arrow, &white, 11.0),
        (arrow, &accent, 6.0),
    ] {
        let layer = CAShapeLayer::new();
        layer.setPath(Some(path));
        layer.setFillColor(Some(&clear));
        layer.setStrokeColor(Some(color));
        layer.setLineWidth(width);
        layer.setLineCap(unsafe { kCALineCapRound });
        layer.setLineJoin(unsafe { kCALineJoinRound });
        layer.setContentsScale(scale);
        animate(&layer, "strokeEnd", 0.45, 0.0);
        stage.addSublayer(&layer);
    }
}

fn draw_caption(stage: &CALayer, c: &Rect, caption: &Caption, delay: f64, scale: CGFloat) {
    if caption.text.length() == 0 {
        return;
    }
    let pill = CAShapeLayer::new();
    pill.setPath(Some(&rounded(c, 10.0)));
    pill.setFillColor(Some(&CGColor::new_srgb(1.0, 1.0, 1.0, 1.0)));
    pill.setShadowColor(Some(&CGColor::new_srgb(0.0, 0.0, 0.0, 1.0)));
    pill.setShadowOpacity(0.3);
    pill.setShadowRadius(9.0);
    pill.setShadowOffset(CGSize::new(0.0, 3.0));
    animate(&pill, "opacity", 0.25, delay);
    stage.addSublayer(&pill);

    let text = CATextLayer::new();
    unsafe { text.setString(Some(&caption.text)) };
    text.setTruncationMode(unsafe { kCATruncationEnd });
    text.setContentsScale(scale);
    text.setFrame(CGRect::new(
        CGPoint::new(c.x + 15.0, c.y + (c.h - caption.line) / 2.0),
        CGSize::new(c.w - 28.0, caption.line),
    ));
    animate(&text, "opacity", 0.25, delay);
    stage.addSublayer(&text);
}

fn rounded(r: &Rect, corner: f64) -> CFRetained<CGPath> {
    let corner = corner.min(r.w / 2.0).min(r.h / 2.0);
    let rect = CGRect::new(CGPoint::new(r.x, r.y), CGSize::new(r.w, r.h));
    unsafe { CGPath::with_rounded_rect(rect, corner, corner, std::ptr::null()) }
}

/// The curve, then the two sides of the head, in the order a hand would draw them.
fn arrow(p: &Plan) -> CFRetained<CGMutablePath> {
    let path = CGMutablePath::new();
    let on = Some(&*path);
    let none = std::ptr::null();
    // The curve arrives at the tip from the bend, so the head follows that direction.
    let back = (p.bend.1 - p.tip.1).atan2(p.bend.0 - p.tip.0);
    let side = |turn: f64| (p.tip.0 + HEAD * (back + turn).cos(), p.tip.1 + HEAD * (back + turn).sin());
    let (left, right) = (side(0.6), side(-0.6));
    unsafe {
        CGMutablePath::move_to_point(on, none, p.tail.0, p.tail.1);
        CGMutablePath::add_quad_curve_to_point(on, none, p.bend.0, p.bend.1, p.tip.0, p.tip.1);
        CGMutablePath::move_to_point(on, none, left.0, left.1);
        CGMutablePath::add_line_to_point(on, none, p.tip.0, p.tip.1);
        CGMutablePath::add_line_to_point(on, none, right.0, right.1);
    }
    path
}

/// Animates a property from zero to its normal value.
fn animate(layer: &CALayer, property: &str, seconds: f64, delay: f64) {
    let animation = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str(property)));
    unsafe { animation.setFromValue(Some(&NSNumber::new_f64(0.0))) };
    animation.setDuration(seconds);
    animation.setBeginTime(CACurrentMediaTime() + delay);
    animation.setFillMode(unsafe { kCAFillModeBackwards });
    layer.addAnimation_forKey(&animation, None);
}
