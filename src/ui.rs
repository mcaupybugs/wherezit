//! The app's own controls: the menu bar icon, the ask box and the permissions window.
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, class, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSApplication,
    NSApplicationActivationPolicy, NSApplicationDelegate, NSBackingStoreType, NSButton, NSColor,
    NSEventModifierFlags, NSFocusRingType, NSFont, NSFontWeightSemibold, NSImage, NSImageView, NSMenu,
    NSMenuItem, NSPanel, NSScreen, NSStatusBar, NSStatusItem, NSTextField,
    NSVariableStatusItemLength, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask,
    NSWorkspace,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess};
use objc2_foundation::{NSString, NSURL};

use crate::models::{self, Progress};
use crate::{ax, hotkey};

/// Above other windows, below the arrow.
const BOX_LEVEL: isize = 100;
const BOX: (f64, f64) = (620.0, 96.0);
const SETUP: (f64, f64) = (480.0, 390.0);
const CHECK: Duration = Duration::from_secs(1);

/// Something the person did in Wherezit itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Ask,
    Submit,
    Pause,
    Permissions,
    Quit,
    Allow(Permission),
    Download,
    Reopen,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Permission {
    Microphone,
    Accessibility,
    Screen,
}

const PERMISSIONS: [(Permission, &str, &str); 3] = [
    (Permission::Microphone, "Microphone", "To hear your question while you hold right ⌘."),
    (Permission::Accessibility, "Accessibility", "To find buttons and menus, and notice right ⌘."),
    (Permission::Screen, "Screen Recording", "To see the app you're asking about."),
];

/// Every button and menu item sends one of these by its position here.
const ACTIONS: [Action; 10] = [
    Action::Ask,
    Action::Submit,
    Action::Pause,
    Action::Permissions,
    Action::Quit,
    Action::Allow(Permission::Microphone),
    Action::Allow(Permission::Accessibility),
    Action::Allow(Permission::Screen),
    Action::Reopen,
    Action::Download,
];

fn tag(action: Action) -> isize {
    ACTIONS.iter().position(|a| *a == action).unwrap_or_default() as isize
}

/// What the menu bar icon says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Loading,
    Ready,
    Listening,
    Thinking,
    Paused,
    Broken,
}

impl State {
    fn look(self) -> (&'static str, &'static str) {
        match self {
            State::Loading => ("hourglass", "Getting ready…"),
            State::Ready => ("arrow.up.left", "Ready: hold right ⌘ and ask"),
            State::Listening => ("mic.fill", "Listening…"),
            State::Thinking => ("ellipsis", "Thinking…"),
            State::Paused => ("pause", "Paused"),
            State::Broken => ("exclamationmark.triangle", "Something went wrong"),
        }
    }
}

define_class!(
    /// A window without a title bar that can still be typed in.
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "WherezitPanel"]
    struct Panel;

    impl Panel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }
    }
);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WherezitHandler"]
    #[ivars = Sender<Action>]
    struct Handler;

    unsafe impl NSObjectProtocol for Handler {}

    unsafe impl NSApplicationDelegate for Handler {
        /// Opening the app again while it runs brings up the ask box.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopened(&self, _app: &NSApplication, _visible: bool) -> bool {
            let _ = self.ivars().send(Action::Ask);
            false
        }
    }

    impl Handler {
        #[unsafe(method(act:))]
        fn act(&self, sender: &AnyObject) {
            let tag: isize = unsafe { msg_send![sender, tag] };
            if let Some(action) = ACTIONS.get(tag as usize) {
                let _ = self.ivars().send(*action);
            }
        }
    }
);

pub struct Ui {
    main: MainThreadMarker,
    actions: Receiver<Action>,
    handler: Retained<Handler>,
    icon: Retained<NSStatusItem>,
    status: Retained<NSMenuItem>,
    pause: Retained<NSMenuItem>,
    ask: AskBox,
    setup: Option<Setup>,
}

impl Ui {
    pub fn new(main: MainThreadMarker) -> Result<Self> {
        let app = NSApplication::sharedApplication(main);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let (send, actions) = channel();
        let handler = Handler::alloc(main).set_ivars(send);
        let handler: Retained<Handler> = unsafe { msg_send![super(handler), init] };
        app.setDelegate(Some(ProtocolObject::from_ref(&*handler)));
        app.setMainMenu(Some(&editing_menu(main)));
        app.finishLaunching();

        let menu = NSMenu::new(main);
        menu.setAutoenablesItems(false);
        let add = |title: &str, key: &str, action: Option<Action>| {
            let item = item(main, title, key, action.map(|_| sel!(act:)));
            match action {
                Some(action) => {
                    unsafe { item.setTarget(Some(&handler)) };
                    item.setTag(tag(action));
                }
                None => item.setEnabled(false),
            }
            menu.addItem(&item);
            item
        };
        let status = add("", "", None);
        menu.addItem(&NSMenuItem::separatorItem(main));
        add("Ask…", "", Some(Action::Ask));
        let pause = add("Pause", "", Some(Action::Pause));
        add("Setup…", "", Some(Action::Permissions));
        menu.addItem(&NSMenuItem::separatorItem(main));
        add("Quit Wherezit", "q", Some(Action::Quit));

        let icon = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        icon.setMenu(Some(&menu));
        let ask = AskBox::new(main, &handler)?;
        let ui = Self { main, actions, handler, icon, status, pause, ask, setup: None };
        ui.state(State::Loading);
        Ok(ui)
    }

    /// What was clicked or typed since the last call. Also keeps the permissions window current.
    pub fn next(&mut self) -> Option<Action> {
        if let Some(setup) = &mut self.setup {
            setup.refresh();
        }
        self.ask.hide_if_left();
        self.actions.try_recv().ok()
    }

    pub fn state(&self, state: State) {
        let (symbol, text) = state.look();
        self.status.setTitle(&NSString::from_str(text));
        self.pause.setTitle(&NSString::from_str(if state == State::Paused { "Resume" } else { "Pause" }));
        if let Some(button) = self.icon.button(self.main) {
            let image = symbol_image(symbol, text);
            if let Some(image) = &image {
                image.setTemplate(true);
            }
            button.setImage(image.as_deref());
            button.setToolTip(Some(&NSString::from_str(&format!("Wherezit: {text}"))));
        }
    }

    /// Opens the ask box, ready to type in.
    pub fn open(&mut self, hint: &str) {
        self.ask.show("", hint, true);
    }

    /// Shows the box without taking the keyboard from the app in use.
    pub fn tell(&mut self, question: &str, hint: &str) {
        self.ask.show(question, hint, false);
    }

    /// Changes the line under the question. Returns false if the box is closed.
    pub fn hint(&mut self, hint: &str) -> bool {
        self.ask.hint.setStringValue(&NSString::from_str(hint));
        self.ask.panel.isVisible()
    }

    pub fn close(&mut self) {
        self.ask.hide();
    }

    /// Whether the box is open for typing.
    pub fn typing(&self) -> bool {
        self.ask.typing
    }

    /// What was typed. The box stays up, but can't be edited any more.
    pub fn submit(&mut self) -> Option<String> {
        let text = self.ask.field.stringValue().to_string().trim().to_string();
        (!text.is_empty()).then(|| {
            self.tell(&text, "Thinking…");
            text
        })
    }

    pub fn open_setup(&mut self) -> Result<()> {
        if self.setup.is_none() {
            self.setup = Some(Setup::new(self.main, &self.handler)?);
        }
        if let Some(setup) = &mut self.setup {
            setup.checked = None;
            setup.refresh();
            setup.window.makeKeyAndOrderFront(None);
            // macOS may not let an app without a Dock icon come forward by itself.
            setup.window.orderFrontRegardless();
            NSApplication::sharedApplication(self.main).activate();
        }
        Ok(())
    }
}

/// The white box a question is typed into, or shown in after it was spoken.
struct AskBox {
    panel: Retained<Panel>,
    field: Retained<NSTextField>,
    hint: Retained<NSTextField>,
    typing: bool,
    opened: Instant,
}

impl AskBox {
    fn new(main: MainThreadMarker, handler: &Handler) -> Result<Self> {
        let (w, h) = BOX;
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let panel: Retained<Panel> = unsafe {
            msg_send![
                super(Panel::alloc(main).set_ivars(())),
                initWithContentRect: rect(0.0, 0.0, w, h),
                styleMask: style,
                backing: NSBackingStoreType::Buffered,
                defer: false,
            ]
        };
        prepare(&panel);
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        panel.setLevel(BOX_LEVEL);
        panel.setHidesOnDeactivate(false);
        panel.setMovableByWindowBackground(true);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        // It's a white box, so its text has to be dark in dark mode too.
        panel.setAppearance(NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua }).as_deref());

        let view = panel.contentView().context("no view")?;
        view.setWantsLayer(true);
        let layer = view.layer().context("no layer")?;
        layer.setBackgroundColor(Some(&NSColor::whiteColor().CGColor()));
        layer.setCornerRadius(18.0);

        if let Some(image) = symbol_image("arrow.up.left", "Wherezit") {
            let mark = NSImageView::imageViewWithImage(&image, main);
            mark.setContentTintColor(Some(&accent()));
            mark.setFrame(rect(22.0, 48.0, 24.0, 28.0));
            view.addSubview(&mark);
        }
        let field = NSTextField::textFieldWithString(&NSString::new(), main);
        field.setFrame(rect(58.0, 46.0, w - 80.0, 30.0));
        field.setFont(Some(&NSFont::systemFontOfSize(21.0)));
        field.setBordered(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(NSFocusRingType::None);
        field.setTag(tag(Action::Submit));
        unsafe {
            field.setTarget(Some(handler));
            field.setAction(Some(sel!(act:)));
            // Only Return sends it, not clicking away.
            let cell: Option<Retained<AnyObject>> = msg_send![&field, cell];
            if let Some(cell) = cell {
                let _: () = msg_send![&cell, setSendsActionOnEndEditing: false];
                let _: () = msg_send![&cell, setScrollable: true];
            }
        }
        view.addSubview(&field);

        let hint = label(main, "", 13.0, rect(60.0, 18.0, w - 82.0, 18.0));
        hint.setTextColor(Some(&NSColor::secondaryLabelColor()));
        view.addSubview(&hint);
        Ok(Self { panel, field, hint, typing: false, opened: Instant::now() })
    }

    fn show(&mut self, question: &str, hint: &str, typing: bool) {
        self.typing = typing;
        self.opened = Instant::now();
        self.field.setPlaceholderString(Some(&NSString::from_str(if typing { "How do I…" } else { "" })));
        self.field.setEditable(typing);
        self.field.setSelectable(typing);
        self.field.setStringValue(&NSString::from_str(question));
        self.hint.setStringValue(&NSString::from_str(hint));
        if !self.panel.isVisible() {
            self.place();
        }
        if typing {
            self.panel.makeKeyAndOrderFront(None);
            self.panel.makeFirstResponder(Some(&self.field));
        } else if self.panel.isKeyWindow() {
            // Leaving and returning hands the keyboard back.
            self.panel.orderOut(None);
            self.panel.orderFrontRegardless();
        } else {
            self.panel.orderFrontRegardless();
        }
    }

    /// Centred, a third of the way down the screen in use.
    fn place(&self) {
        let Some(screen) = NSScreen::mainScreen(self.panel.mtm()) else { return };
        let area = screen.visibleFrame();
        self.panel.setFrameOrigin(CGPoint::new(
            area.origin.x + (area.size.width - BOX.0) / 2.0,
            area.origin.y + area.size.height * 0.68,
        ));
    }

    /// Closes the box when someone clicks away from it while typing.
    fn hide_if_left(&mut self) {
        let settled = self.opened.elapsed() > Duration::from_millis(400);
        if self.typing && settled && !self.panel.isKeyWindow() {
            self.hide();
        }
    }

    fn hide(&mut self) {
        self.typing = false;
        self.panel.orderOut(None);
    }
}

/// Lists the three permissions and what each is for.
struct Setup {
    window: Retained<NSWindow>,
    title: Retained<NSTextField>,
    rows: Vec<(Permission, Retained<NSButton>, Retained<NSTextField>)>,
    download: Retained<NSButton>,
    got: Retained<NSTextField>,
    about: Retained<NSTextField>,
    note: Retained<NSTextField>,
    reopen: Retained<NSButton>,
    checked: Option<Instant>,
}

impl Setup {
    fn new(main: MainThreadMarker, handler: &Handler) -> Result<Self> {
        let (w, h) = SETUP;
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(main),
                rect(0.0, 0.0, w, h),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        prepare(&window);
        window.setTitle(&NSString::from_str("Wherezit"));
        window.center();
        let view = window.contentView().context("no view")?;

        let title = label(main, "", 20.0, rect(28.0, h - 58.0, w - 56.0, 28.0));
        title.setFont(Some(&NSFont::systemFontOfSize_weight(20.0, unsafe { NSFontWeightSemibold })));
        view.addSubview(&title);
        let button = |text: &str, action, frame| {
            let button = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(text),
                    Some(handler),
                    Some(sel!(act:)),
                    main,
                )
            };
            button.setTag(tag(action));
            button.setFrame(frame);
            view.addSubview(&button);
            button
        };
        let row = |i: usize, name: &str, why: &str, ask: &str, action: Action, ok: &str| {
                let y = h - 118.0 - 60.0 * i as f64;
                let heading = label(main, name, 14.0, rect(28.0, y + 18.0, 320.0, 20.0));
                heading.setFont(Some(&NSFont::systemFontOfSize_weight(14.0, unsafe { NSFontWeightSemibold })));
                view.addSubview(&heading);
                let why = label(main, why, 12.0, rect(28.0, y, 320.0, 17.0));
                why.setTextColor(Some(&NSColor::secondaryLabelColor()));
                view.addSubview(&why);
                let allow = button(ask, action, rect(w - 126.0, y + 5.0, 100.0, 30.0));
                let done = label(main, ok, 13.0, rect(w - 104.0, y + 10.0, 80.0, 18.0));
                done.setTextColor(Some(&NSColor::systemGreenColor()));
                view.addSubview(&done);
                (allow, done, why)
        };
        let rows = PERMISSIONS
            .iter()
            .enumerate()
            .map(|(i, (permission, name, why))| {
                let (allow, done, _) = row(i, name, why, "Allow…", Action::Allow(*permission), "✓ Allowed");
                (*permission, allow, done)
            })
            .collect();
        let (download, got, about) = row(3, "Models", "", "Download", Action::Download, "");
        let reopen = button("Reopen Wherezit", Action::Reopen, rect(w - 176.0, 18.0, 150.0, 30.0));
        let note = label(main, "Switched one on but no tick yet?", 12.0, rect(28.0, 24.0, 260.0, 17.0));
        note.setTextColor(Some(&NSColor::secondaryLabelColor()));
        view.addSubview(&note);
        Ok(Self { window, title, rows, download, got, about, note, reopen, checked: None })
    }

    fn refresh(&mut self) {
        if !self.window.isVisible() && self.checked.is_some()
            || self.checked.is_some_and(|at| at.elapsed() < CHECK)
        {
            return;
        }
        self.checked = Some(Instant::now());
        let mut all = true;
        for (permission, allow, done) in &self.rows {
            let ok = permission.allowed();
            all &= ok;
            allow.setHidden(ok);
            done.setHidden(!ok);
        }
        self.note.setHidden(all);
        self.reopen.setHidden(all);
        let progress = models::progress();
        let (about, got) = match &progress {
            Progress::Missing => ("A 3.2 GB download, once. They run on this Mac.".into(), String::new()),
            Progress::Running(percent) => ("Downloading. You can close this window.".into(), format!("{percent}%")),
            Progress::Failed(why) => (format!("{why}. It carries on where it stopped."), String::new()),
            Progress::Installed => ("They run on this Mac, so nothing you ask leaves it.".into(), "✓ Ready".into()),
        };
        self.about.setStringValue(&NSString::from_str(&about));
        self.got.setStringValue(&NSString::from_str(&got));
        self.download.setHidden(!matches!(progress, Progress::Missing | Progress::Failed(_)));
        let title = match (all, progress) {
            (true, Progress::Installed) => "All set. Hold right ⌘ and ask.",
            (true, _) => "Almost there",
            (false, _) => "Wherezit needs a few things first",
        };
        self.title.setStringValue(&NSString::from_str(title));
    }
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVMediaTypeAudio: &'static NSString;
}

impl Permission {
    pub fn all_allowed() -> bool {
        PERMISSIONS.iter().all(|(permission, ..)| permission.allowed())
    }

    fn allowed(self) -> bool {
        match self {
            Permission::Microphone => microphone_status() == 3,
            Permission::Accessibility => ax::allowed(),
            Permission::Screen => CGPreflightScreenCaptureAccess(),
        }
    }

    /// Lets macOS ask. It only does that once, so after that this opens the right settings page.
    pub fn request(self) {
        let page = match self {
            Permission::Microphone if microphone_status() == 0 => {
                let done = RcBlock::new(|_: Bool| {});
                let _: () = unsafe {
                    msg_send![class!(AVCaptureDevice), requestAccessForMediaType: AVMediaTypeAudio, completionHandler: &*done]
                };
                return;
            }
            Permission::Microphone => "Privacy_Microphone",
            Permission::Accessibility => {
                ax::request();
                "Privacy_Accessibility"
            }
            Permission::Screen => {
                CGRequestScreenCaptureAccess();
                "Privacy_ScreenCapture"
            }
        };
        let page = format!("x-apple.systempreferences:com.apple.preference.security?{page}");
        if let Some(url) = NSURL::URLWithString(&NSString::from_str(&page)) {
            NSWorkspace::sharedWorkspace().openURL(&url);
        }
    }
}

/// 0 means macOS hasn't asked yet, 3 means allowed.
fn microphone_status() -> isize {
    unsafe { msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: AVMediaTypeAudio] }
}

/// The words in the ask box while it waits for a question.
pub fn invitation() -> String {
    format!("Return to ask, Escape to close. Or hold {} and talk.", hotkey::NAME)
}

fn prepare(window: &NSWindow) {
    unsafe { window.setReleasedWhenClosed(false) };
}

fn accent() -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.33, 0.12, 1.0)
}

fn symbol_image(symbol: &str, meaning: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(symbol),
        Some(&NSString::from_str(meaning)),
    )
}

fn label(main: MainThreadMarker, text: &str, size: f64, frame: CGRect) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&NSString::from_str(text), main);
    label.setFont(Some(&NSFont::systemFontOfSize(size)));
    label.setFrame(frame);
    label
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(w, h))
}

fn item(
    main: MainThreadMarker,
    title: &str,
    key: &str,
    action: Option<objc2::runtime::Sel>,
) -> Retained<NSMenuItem> {
    unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(main),
            &NSString::from_str(title),
            action,
            &NSString::from_str(key),
        )
    }
}

/// Never shown, but without it Command-V and friends do nothing in the ask box.
fn editing_menu(main: MainThreadMarker) -> Retained<NSMenu> {
    let edit = NSMenu::new(main);
    for (title, key, action) in [
        ("Undo", "z", sel!(undo:)),
        ("Cut", "x", sel!(cut:)),
        ("Copy", "c", sel!(copy:)),
        ("Paste", "v", sel!(paste:)),
        ("Select All", "a", sel!(selectAll:)),
    ] {
        let item = item(main, title, key, Some(action));
        item.setKeyEquivalentModifierMask(NSEventModifierFlags::Command);
        edit.addItem(&item);
    }
    let (bar, holder) = (NSMenu::new(main), NSMenuItem::new(main));
    holder.setSubmenu(Some(&edit));
    bar.addItem(&holder);
    bar
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_button_does_its_own_thing() {
        for (i, action) in ACTIONS.iter().enumerate() {
            assert_eq!(tag(*action), i as isize);
        }
        for (permission, ..) in PERMISSIONS {
            assert!(ACTIONS.contains(&Action::Allow(permission)));
        }
    }
}
