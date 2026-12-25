//! Watches for the right Command key being held on its own, and for Escape.
use std::cell::Cell;
use std::ffi::c_void;

use anyhow::{Result, anyhow};
use core_foundation::base::TCFType;
use core_foundation::runloop::{CFRunLoop, kCFRunLoopCommonModes};
use core_graphics::event::{
    CGEventFlags, CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement,
    CGEventType, CallbackResult, EventField,
};

pub const NAME: &str = "right ⌘";

const RIGHT_COMMAND: i64 = 54;
const ESCAPE: i64 = 53;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Pressed,
    Released,
    /// It turned out to be a shortcut such as Command-C.
    Cancelled,
    Escape,
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn CGEventTapEnable(tap: *mut c_void, enable: bool);
}

/// Blocks the calling thread. Needs Accessibility permission.
pub fn watch(on_key: impl Fn(Key) + Send + 'static) -> Result<()> {
    thread_local!(static TAP: Cell<*mut c_void> = const { Cell::new(std::ptr::null_mut()) });
    let held = Cell::new(false);
    let tap = CGEventTap::new(
        CGEventTapLocation::Session,
        CGEventTapPlacement::HeadInsertEventTap,
        CGEventTapOptions::Default,
        vec![CGEventType::FlagsChanged, CGEventType::KeyDown],
        move |_, kind, event| {
            let code = event.get_integer_value_field(EventField::KEYBOARD_EVENT_KEYCODE);
            let (now, key) = match kind {
                CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput => {
                    TAP.with(|tap| unsafe { CGEventTapEnable(tap.get(), true) });
                    interrupted(held.get())
                }
                CGEventType::FlagsChanged => modifier(held.get(), code, event.get_flags()),
                CGEventType::KeyDown if code == ESCAPE => (false, Some(Key::Escape)),
                _ => interrupted(held.get()),
            };
            held.set(now);
            if let Some(key) = key {
                on_key(key);
            }
            CallbackResult::Keep
        },
    )
    .map_err(|_| anyhow!("macOS refused access to the keyboard (is Accessibility allowed?)"))?;

    TAP.with(|cell| cell.set(tap.mach_port().as_concrete_TypeRef() as *mut c_void));
    let source = tap
        .mach_port()
        .create_runloop_source(0)
        .map_err(|_| anyhow!("could not listen for the hotkey"))?;
    CFRunLoop::get_current().add_source(&source, unsafe { kCFRunLoopCommonModes });
    tap.enable();
    CFRunLoop::run_current();
    Ok(())
}

/// Whether the key is held after a modifier changed, and what that means.
fn modifier(held: bool, code: i64, flags: CGEventFlags) -> (bool, Option<Key>) {
    let others = CGEventFlags::CGEventFlagAlternate
        | CGEventFlags::CGEventFlagControl
        | CGEventFlags::CGEventFlagShift;
    match held {
        true if code == RIGHT_COMMAND => (false, Some(Key::Released)),
        true => interrupted(true),
        false => {
            let alone = flags.contains(CGEventFlags::CGEventFlagCommand) && !flags.intersects(others);
            let pressed = code == RIGHT_COMMAND && alone;
            (pressed, pressed.then_some(Key::Pressed))
        }
    }
}

fn interrupted(held: bool) -> (bool, Option<Key>) {
    (false, held.then_some(Key::Cancelled))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_right_command_on_its_own_counts() {
        let command = CGEventFlags::CGEventFlagCommand;
        let shift = CGEventFlags::CGEventFlagShift;
        assert_eq!(modifier(false, RIGHT_COMMAND, command), (true, Some(Key::Pressed)));
        assert_eq!(modifier(true, RIGHT_COMMAND, CGEventFlags::empty()), (false, Some(Key::Released)));
        assert_eq!(modifier(false, 55, command), (false, None));
        assert_eq!(modifier(false, RIGHT_COMMAND, command | shift), (false, None));
        assert_eq!(modifier(true, 56, command | shift), (false, Some(Key::Cancelled)));
        assert_eq!(interrupted(true), (false, Some(Key::Cancelled)));
        assert_eq!(interrupted(false), (false, None));
    }
}
