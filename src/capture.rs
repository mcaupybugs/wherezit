use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use block2::RcBlock;
use core_foundation::base::{CFType, TCFType};
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use core_graphics::geometry::CGRect as OldRect;
use core_graphics::window as cgw;
use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSWorkspace};
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGDisplayBounds, CGImage, CGMainDisplayID};
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{
    SCContentFilter, SCScreenshotManager, SCShareableContent, SCStreamConfiguration,
};

use crate::Rect;

/// A picture of one app's windows, and where it sits on screen.
pub struct Shot {
    pub image: Image,
    pub region: Rect,
    pub app: String,
    pub pid: i32,
    /// Open menus. While there are any, nothing else in the window can be clicked.
    pub menus: Vec<Rect>,
    /// Pixels per point: 2 on Retina screens.
    pub scale: f64,
}

pub struct Image(pub CFRetained<CGImage>);
// CGImage never changes after it is created, so threads can share it.
unsafe impl Send for Image {}
unsafe impl Sync for Image {}

impl Image {
    pub fn size(&self) -> (usize, usize) {
        (CGImage::width(Some(&self.0)), CGImage::height(Some(&self.0)))
    }
}

/// Window layers of the menu bar and the icons on its right.
const MENU_BAR: std::ops::RangeInclusive<i64> = 24..=25;
const OPEN_MENU: i64 = 101;

struct Handoff<T>(T);
unsafe impl<T> Send for Handoff<T> {}

struct Window {
    pid: i32,
    app: String,
    layer: i64,
    rect: Rect,
}

/// Opens the connection to the window server that everything here needs.
pub fn connect() -> Result<MainThreadMarker> {
    let main = MainThreadMarker::new().context("this must run on the main thread")?;
    let _ = NSApplication::sharedApplication(main);
    Ok(main)
}

/// Captures the named app, or whichever app is in front. Call `connect` first.
pub fn capture(app: Option<&str>) -> Result<Shot> {
    let windows = windows();
    let (pid, name) = match app {
        Some(name) => {
            let name = name.to_lowercase();
            windows
                .iter()
                .find(|w| w.layer == 0 && w.app.to_lowercase().contains(&name))
                .map(|w| (w.pid, w.app.clone()))
                .ok_or_else(|| anyhow!("no window on screen for {name:?}"))?
        }
        None => {
            let front = NSWorkspace::sharedWorkspace().frontmostApplication().context("no app is in front")?;
            let me = std::process::id() as i32;
            if front.processIdentifier() == me {
                // Our own ask box is in front, so they mean the window behind it.
                let behind = windows.iter().find(|w| w.layer == 0 && w.pid != me);
                let behind = behind.context("Click the app you're asking about first")?;
                (behind.pid, behind.app.clone())
            } else {
                (front.processIdentifier(), front.localizedName().map(|n| n.to_string()).unwrap_or_default())
            }
        }
    };
    let mine: Vec<&Window> = windows.iter().filter(|w| w.pid == pid).collect();
    let front = mine
        .iter()
        .find(|w| w.layer == 0 && w.rect.w > 60.0 && w.rect.h > 60.0)
        .map(|w| w.rect);
    let has_window = front.is_some();
    // An app without windows still has its menu bar.
    let front = front.unwrap_or_else(menu_bar);
    // Open menus and popups are separate windows, above the normal layer.
    let wanted = mine
        .iter()
        .filter(|w| w.layer > 0 && !MENU_BAR.contains(&w.layer) && w.rect.w > 20.0 && w.rect.h > 20.0)
        .fold(front, |all, w| all.union(&w.rect));

    let menus = mine.iter().filter(|w| w.layer == OPEN_MENU).map(|w| w.rect).collect();

    let content = shareable(has_window)?;
    let displays = unsafe { content.displays() };
    let display = displays
        .iter()
        .max_by(|a, b| {
            let shared = |d: &objc2_screen_capture_kit::SCDisplay| from_cg(unsafe { d.frame() }).overlap(&wanted);
            shared(a).total_cmp(&shared(b))
        })
        .context("no display")?;
    let screen = from_cg(unsafe { display.frame() });
    let region = wanted.clip(&screen);
    if region.area() <= 0.0 {
        bail!("the window is off screen");
    }

    let apps = unsafe { content.applications() };
    let owner = apps
        .iter()
        .find(|a| unsafe { a.processID() } == pid)
        .context("macOS did not list the app for capture")?;
    let filter = unsafe {
        SCContentFilter::initWithDisplay_includingApplications_exceptingWindows(
            SCContentFilter::alloc(),
            &display,
            &NSArray::from_retained_slice(&[owner]),
            &NSArray::new(),
        )
    };
    let scale = unsafe { filter.pointPixelScale() } as f64;
    let config = unsafe { SCStreamConfiguration::new() };
    unsafe {
        config.setSourceRect(CGRect::new(
            CGPoint::new(region.x - screen.x, region.y - screen.y),
            CGSize::new(region.w, region.h),
        ));
        config.setWidth((region.w * scale).round() as usize);
        config.setHeight((region.h * scale).round() as usize);
        config.setShowsCursor(false);
    }
    let image = screenshot(&filter, &config)?;
    Ok(Shot { image: Image(image), region, app: name, pid, menus, scale })
}

fn menu_bar() -> Rect {
    let screen = CGDisplayBounds(CGMainDisplayID());
    Rect::new(screen.origin.x, screen.origin.y, screen.size.width, 24.0)
}

fn from_cg(r: CGRect) -> Rect {
    Rect::new(r.origin.x, r.origin.y, r.size.width, r.size.height)
}

/// Whether any app has a menu open, or still fading away.
pub fn menu_open() -> bool {
    windows().iter().any(|w| w.layer == OPEN_MENU)
}

/// Every window on screen, front to back.
fn windows() -> Vec<Window> {
    let options = cgw::kCGWindowListOptionOnScreenOnly | cgw::kCGWindowListExcludeDesktopElements;
    let Some(list) = cgw::copy_window_info(options, cgw::kCGNullWindowID) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|item| {
            let info: CFDictionary<CFString, CFType> =
                unsafe { CFDictionary::wrap_under_get_rule(*item as CFDictionaryRef) };
            let get = |key: &'static str| info.find(CFString::from_static_string(key)).map(|v| v.clone());
            let number = |key| get(key)?.downcast::<CFNumber>()?.to_i64();
            let bounds = get("kCGWindowBounds")?;
            let bounds = unsafe { CFDictionary::wrap_under_get_rule(bounds.as_CFTypeRef() as CFDictionaryRef) };
            let r = OldRect::from_dict_representation(&bounds)?;
            Some(Window {
                pid: number("kCGWindowOwnerPID")? as i32,
                app: get("kCGWindowOwnerName")?.downcast::<CFString>()?.to_string(),
                layer: number("kCGWindowLayer")?,
                rect: Rect::new(r.origin.x, r.origin.y, r.size.width, r.size.height),
            })
        })
        .collect()
}

/// Apps with nothing on screen are only listed when `visible_only` is off.
fn shareable(visible_only: bool) -> Result<Retained<SCShareableContent>> {
    let (send, receive) = mpsc::channel();
    let done = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
        let result = unsafe { Retained::retain(content) }.ok_or_else(|| describe(error));
        let _ = send.send(Handoff(result));
    });
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            visible_only, visible_only, &done,
        )
    };
    let Handoff(result) = receive.recv_timeout(Duration::from_secs(5)).context("macOS didn't list the windows. Close any other copy of Wherezit and start it again")?;
    result.map_err(|e| anyhow!("could not list windows (is Screen Recording allowed?): {e}"))
}

fn screenshot(filter: &SCContentFilter, config: &SCStreamConfiguration) -> Result<CFRetained<CGImage>> {
    let (send, receive) = mpsc::channel();
    let done = RcBlock::new(move |image: *mut CGImage, error: *mut NSError| {
        let result = std::ptr::NonNull::new(image)
            .map(|image| unsafe { CFRetained::retain(image) })
            .ok_or_else(|| describe(error));
        let _ = send.send(Handoff(result));
    });
    unsafe {
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(filter, config, Some(&done))
    };
    let Handoff(result) = receive.recv_timeout(Duration::from_secs(5)).context("macOS sent no screenshot. Close any other copy of Wherezit and start it again")?;
    result.map_err(|e| anyhow!("the screenshot failed: {e}"))
}

fn describe(error: *mut NSError) -> String {
    match unsafe { error.as_ref() } {
        Some(error) => error.localizedDescription().to_string(),
        None => "unknown error".into(),
    }
}
