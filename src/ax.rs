use std::ffi::c_void;
use std::time::{Duration, Instant};

use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::display::CGDisplay;
use core_graphics::geometry::{CGPoint, CGSize};
use objc2_app_kit::NSWorkspace;

use crate::{Menu, Rect, Source, Target};

type Element = CFTypeRef;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: CFStringRef;
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> Element;
    fn AXUIElementSetMessagingTimeout(element: Element, seconds: f32) -> i32;
    fn AXUIElementSetAttributeValue(element: Element, name: CFStringRef, value: CFTypeRef) -> i32;
    fn AXUIElementCopyAttributeValue(element: Element, name: CFStringRef, value: *mut CFTypeRef) -> i32;
    fn AXUIElementCopyMultipleAttributeValues(
        element: Element,
        names: CFArrayRef,
        options: u32,
        values: *mut CFArrayRef,
    ) -> i32;
    fn AXValueGetValue(value: CFTypeRef, kind: u32, out: *mut c_void) -> bool;
}

/// Roles for things outside the app's own window and menus.
pub const DOCK: &str = "dockitem";
pub const MENU_ICON: &str = "menuextra";

const POINT: u32 = 1;
const SIZE: u32 = 2;
const LIMIT: Duration = Duration::from_millis(1500);
const MOST_ELEMENTS: usize = 6000;
/// Longer menus are mostly history or bookmarks.
const MOST_ITEMS: usize = 40;

const CLICKABLE: &[&str] = &[
    "AXButton", "AXCheckBox", "AXColorWell", "AXComboBox", "AXDisclosureTriangle", "AXIncrementor",
    "AXLink", "AXMenuBarItem", "AXMenuButton", "AXMenuItem", "AXPopUpButton", "AXRadioButton",
    "AXSearchField", "AXSlider", "AXSwitch", "AXTab", "AXTextArea", "AXTextField",
];

const ATTRIBUTES: &[&str] = &[
    "AXRole", "AXPosition", "AXSize", "AXTitle", "AXDescription", "AXHelp", "AXChildren", "AXSubrole",
];

pub fn allowed() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// Has macOS ask the person to allow it.
pub fn request() {
    unsafe {
        let ask = CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt);
        let options = CFDictionary::from_CFType_pairs(&[(ask, CFBoolean::true_value())]);
        AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef());
    }
}

/// Asks the app for its controls. Returns nothing if macOS or the app refuses.
pub fn find(pid: i32, region: &Rect) -> Vec<Target> {
    if !allowed() {
        return Vec::new();
    }
    let app = app(pid);
    unsafe {
        // Electron apps only publish their controls when asked to.
        AXUIElementSetAttributeValue(
            app.as_CFTypeRef(),
            CFString::from_static_string("AXManualAccessibility").as_concrete_TypeRef(),
            CFBoolean::true_value().as_CFTypeRef(),
        );
    }

    let names: Vec<CFString> = ATTRIBUTES.iter().map(|n| CFString::from_static_string(n)).collect();
    let mut walk = Walk {
        names: CFArray::from_CFTypes(&names),
        until: Instant::now() + LIMIT,
        seen: 0,
        found: Vec::new(),
    };
    if let Some(bar) = attribute(&app, "AXMenuBar") {
        walk.visit(&bar, None, 0);
    }
    let window = attribute(&app, "AXFocusedWindow").or_else(|| attribute(&app, "AXMainWindow"));
    if let Some(window) = window {
        walk.visit(&window, Some(region), 0);
    }
    walk.found
}

/// What the app's menus hold, open or closed. The Apple menu is the same everywhere, but useful too.
pub fn menus(pid: i32) -> Vec<Menu> {
    if !allowed() {
        return Vec::new();
    }
    bar_items(pid)
        .iter()
        .map(|menu| {
            let mut items: Vec<String> = Vec::new();
            for item in menu_items(menu).iter().take(MOST_ITEMS) {
                let name = text(item, "AXTitle");
                if !name.is_empty() && !items.contains(&name) {
                    items.push(name);
                }
            }
            Menu { name: text(menu, "AXTitle"), items }
        })
        .filter(|menu| !menu.name.is_empty() && !menu.items.is_empty())
        .collect()
}

/// The Dock's apps and the icons at the right of the menu bar, which are there whatever app is in front.
pub fn outside() -> Vec<Target> {
    if !allowed() {
        return Vec::new();
    }
    let apps = NSWorkspace::sharedWorkspace().runningApplications();
    let apps: Vec<(i32, String, bool)> = apps
        .iter()
        .map(|app| {
            let is_dock = app.bundleIdentifier().is_some_and(|id| id.to_string() == "com.apple.dock");
            let name = app.localizedName().map(|n| n.to_string()).unwrap_or_default();
            (app.processIdentifier(), name, is_dock)
        })
        .collect();
    let mut found: Vec<Target> = Vec::new();
    // Most apps have no icon, but each still has to be asked.
    std::thread::scope(|scope| {
        let asked: Vec<_> = apps
            .iter()
            .map(|(pid, name, is_dock)| scope.spawn(|| if *is_dock { dock(*pid) } else { extras(*pid, name) }))
            .collect();
        for target in asked.into_iter().filter_map(|a| a.join().ok()).flatten() {
            // A hidden Dock sits off the edge of the screen.
            let (x, y) = target.rect.center();
            let on_screen = CGDisplay::active_displays().is_ok_and(|all| {
                all.iter().any(|id| CGDisplay::new(*id).bounds().contains(&CGPoint::new(x, y)))
            });
            let known = found.iter().any(|t| t.name == target.name && t.role == target.role);
            if on_screen && !known && !target.name.is_empty() {
                found.push(target);
            }
        }
    });
    found
}

fn dock(pid: i32) -> Vec<Target> {
    let items = children(&app(pid)).iter().flat_map(children).collect::<Vec<_>>();
    let target = |item| Some(Target::new(place(item)?, text(item, "AXTitle"), DOCK, Source::Accessibility));
    items.iter().filter_map(target).collect()
}

fn extras(pid: i32, owner: &str) -> Vec<Target> {
    let Some(bar) = attribute(&app(pid), "AXExtrasMenuBar") else { return Vec::new() };
    children(&bar)
        .iter()
        .filter_map(|item| {
            // macOS wraps its own icons in an unnamed group.
            let inner = children(item).into_iter().next();
            let name = [Some(item), inner.as_ref()]
                .into_iter()
                .flatten()
                .map(|e| text(e, "AXDescription"))
                .find(|n| !n.is_empty())
                .unwrap_or_else(|| owner.to_string());
            // "Wi-Fi, connected, 3 bars" changes all the time, but "Wi-Fi" doesn't.
            let name = name.split(',').next().unwrap_or_default();
            Some(Target::new(place(item)?, name, MENU_ICON, Source::Accessibility))
        })
        .collect()
}

/// Where an item sits, if its menu is open right now.
pub fn open_item(pid: i32, menu: &str, item: &str) -> Option<Rect> {
    let menu = bar_items(pid).into_iter().find(|m| text(m, "AXTitle") == menu)?;
    let item = menu_items(&menu).into_iter().find(|i| text(i, "AXTitle") == item)?;
    // Items in closed menus have no size.
    place(&item)
}

fn app(pid: i32) -> CFType {
    let app = unsafe { CFType::wrap_under_create_rule(AXUIElementCreateApplication(pid)) };
    unsafe { AXUIElementSetMessagingTimeout(app.as_CFTypeRef(), 0.5) };
    app
}

fn place(element: &CFType) -> Option<Rect> {
    let (at, size) = (attribute(element, "AXPosition")?, attribute(element, "AXSize")?);
    to_rect(&at, &size).filter(|r| r.w >= 4.0 && r.h >= 4.0)
}

fn bar_items(pid: i32) -> Vec<CFType> {
    attribute(&app(pid), "AXMenuBar").map(|bar| children(&bar)).unwrap_or_default()
}

fn menu_items(bar_item: &CFType) -> Vec<CFType> {
    children(bar_item).iter().flat_map(children).collect()
}

fn children(element: &CFType) -> Vec<CFType> {
    match attribute(element, "AXChildren") {
        Some(list) if list.instance_of::<CFArray>() => {
            let list: CFArray<CFType> =
                unsafe { CFArray::wrap_under_get_rule(list.as_CFTypeRef() as CFArrayRef) };
            list.iter().map(|child| child.clone()).collect()
        }
        _ => Vec::new(),
    }
}

fn text(element: &CFType, name: &'static str) -> String {
    let text = attribute(element, name).and_then(|v| v.downcast::<CFString>());
    text.map(|t| t.to_string().trim().to_string()).unwrap_or_default()
}

fn is_true(element: &CFType, name: &'static str) -> bool {
    attribute(element, name).and_then(|v| v.downcast::<CFBoolean>()).is_some_and(bool::from)
}

struct Walk {
    names: CFArray<CFString>,
    until: Instant,
    seen: usize,
    found: Vec<Target>,
}

impl Walk {
    /// `inside` limits results to the captured area. The menu bar sits outside it.
    fn visit(&mut self, element: &CFType, inside: Option<&Rect>, depth: usize) {
        self.seen += 1;
        if depth > 60 || self.seen > MOST_ELEMENTS || Instant::now() > self.until {
            return;
        }
        let mut values: CFArrayRef = std::ptr::null();
        let status = unsafe {
            AXUIElementCopyMultipleAttributeValues(
                element.as_CFTypeRef(),
                self.names.as_concrete_TypeRef(),
                0,
                &mut values,
            )
        };
        if status != 0 || values.is_null() {
            return;
        }
        let values: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(values) };
        let text = |i| values.get(i).and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string());

        let role = text(0).unwrap_or_default();
        let rect = rect(&values);
        if let Some(rect) = rect {
            let visible = inside.is_none_or(|area| area.contains(rect.center()));
            if visible && rect.w >= 4.0 && rect.h >= 4.0 && CLICKABLE.contains(&role.as_str()) {
                let window_button = match text(7).as_deref() {
                    Some("AXCloseButton") => Some("Close window".to_string()),
                    Some("AXMinimizeButton") => Some("Minimize window".to_string()),
                    Some("AXZoomButton" | "AXFullScreenButton") => Some("Zoom window".to_string()),
                    _ => None,
                };
                let name = window_button
                    .or_else(|| [3, 4, 5].into_iter().filter_map(text).find(|s| !s.trim().is_empty()));
                let role = role.trim_start_matches("AX").to_lowercase();
                self.found.push(Target::new(rect, name.unwrap_or_default(), role, Source::Accessibility));
            }
        }
        // Closed menus still list their items, with no useful position.
        if role == "AXMenuBarItem" && inside.is_none() && !is_true(element, "AXSelected") {
            return;
        }
        let Some(children) = values.get(6) else { return };
        if !children.instance_of::<CFArray>() {
            return;
        }
        let children: CFArray<CFType> =
            unsafe { CFArray::wrap_under_get_rule(children.as_CFTypeRef() as CFArrayRef) };
        for child in children.iter() {
            self.visit(&child, inside, depth + 1);
        }
    }
}

fn rect(values: &CFArray<CFType>) -> Option<Rect> {
    to_rect(&*values.get(1)?, &*values.get(2)?)
}

fn to_rect(position: &CFType, extent: &CFType) -> Option<Rect> {
    let (mut at, mut size) = (CGPoint::new(0.0, 0.0), CGSize::new(0.0, 0.0));
    let ok = unsafe {
        AXValueGetValue(position.as_CFTypeRef(), POINT, &mut at as *mut _ as *mut c_void)
            && AXValueGetValue(extent.as_CFTypeRef(), SIZE, &mut size as *mut _ as *mut c_void)
    };
    ok.then(|| Rect::new(at.x, at.y, size.width, size.height))
}

fn attribute(element: &CFType, name: &'static str) -> Option<CFType> {
    let mut value: CFTypeRef = std::ptr::null();
    let name = CFString::from_static_string(name);
    let status = unsafe {
        AXUIElementCopyAttributeValue(element.as_CFTypeRef(), name.as_concrete_TypeRef(), &mut value)
    };
    (status == 0 && !value.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(value) })
}
