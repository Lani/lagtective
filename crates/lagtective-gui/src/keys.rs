//! The shortcut that marks lag, whatever program is in front.

use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui::{Event, InputState, Key, Modifiers};
use serde::{Deserialize, Serialize};

#[cfg(target_os = "linux")]
#[path = "keys/linux.rs"]
mod backend;
#[cfg(windows)]
#[path = "keys/windows.rs"]
mod backend;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: Key,
}

impl Default for Shortcut {
    /// With Ctrl, as the key is taken from all other programs while pinging.
    fn default() -> Self {
        Self {
            ctrl: true,
            alt: false,
            shift: false,
            key: Key::F8,
        }
    }
}

impl Shortcut {
    fn new(modifiers: Modifiers, key: Key) -> Self {
        Self {
            ctrl: modifiers.ctrl,
            alt: modifiers.alt,
            shift: modifiers.shift,
            key,
        }
    }

    /// The first one that is pressed now, usable or not.
    pub fn pressed(input: &InputState) -> Option<Self> {
        input.events.iter().find_map(|event| match event {
            Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } => Some(Self::new(*modifiers, *key)),
            _ => None,
        })
    }

    /// Whether it is pressed now. Nothing else gets it then.
    pub fn consume(&self, input: &mut InputState) -> bool {
        let pressed = Self::pressed(input) == Some(*self);
        if pressed {
            let is_it = |event: &Event| matches!(event, Event::Key { key, .. } if *key == self.key);
            input.events.retain(|event| !is_it(event));
        }
        pressed
    }

    /// "Ctrl+Shift+F8"
    pub fn label(&self) -> String {
        let mut label = String::new();
        for (on, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
        ] {
            label += if on { name } else { "" };
        }
        label + self.key.name()
    }

    /// Why it cannot be used, if so.
    pub fn problem(&self) -> Option<&'static str> {
        if name_on_keyboard(self.key).is_none() {
            return Some("This key can’t be used. Try another");
        }
        // It would no longer be possible to type it anywhere.
        let types = matches!(name_on_keyboard(self.key), Some(OnKeyboard::Character(_)));
        if types && !self.ctrl && !self.alt {
            return Some("Letters and digits need Ctrl or Alt");
        }
        None
    }
}

/// What a key is called by the systems, which have their own codes for them.
#[derive(Clone, Copy, Debug, PartialEq)]
enum OnKeyboard {
    /// A capital letter or a digit.
    Character(u8),
    Function(u8),
    /// Name in X11, its code there, and the one of Windows.
    Named(&'static str, u32, u16),
}

fn name_on_keyboard(key: Key) -> Option<OnKeyboard> {
    use OnKeyboard::{Character, Function, Named};
    let name = key.name();
    Some(match (key, name.as_bytes()) {
        (_, [c]) if c.is_ascii_uppercase() || c.is_ascii_digit() => Character(*c),
        (_, [b'F', rest @ ..]) if rest.iter().all(u8::is_ascii_digit) => {
            // Windows knows no more.
            Function(name[1..].parse().ok().filter(|n| *n <= 24)?)
        }
        (Key::Insert, _) => Named("Insert", 0xff63, 0x2d),
        (Key::Delete, _) => Named("Delete", 0xffff, 0x2e),
        (Key::Home, _) => Named("Home", 0xff50, 0x24),
        (Key::End, _) => Named("End", 0xff57, 0x23),
        (Key::PageUp, _) => Named("Page_Up", 0xff55, 0x21),
        (Key::PageDown, _) => Named("Page_Down", 0xff56, 0x22),
        (Key::Pause, _) => Named("Pause", 0xff13, 0x13),
        (Key::ScrollLock, _) => Named("Scroll_Lock", 0xff14, 0x91),
        _ => return None,
    })
}

/// How listening goes.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Starting,
    /// The desktop may have given it other keys, which it describes.
    Works(Option<String>),
    /// Only some programs pass it on.
    #[cfg_attr(windows, expect(dead_code))]
    Partly,
    Failed(String),
}

type Shared = Arc<Mutex<State>>;

fn report(state: &Shared, new: State) {
    *state.lock().unwrap_or_else(PoisonError::into_inner) = new;
}

/// Listens until it is dropped. Afterwards the keys are free again.
pub struct Keys {
    pub shortcut: Shortcut,
    state: Shared,
    _listener: backend::Listener,
}

impl Keys {
    pub fn listen(shortcut: Shortcut, press: impl Fn() + Send + 'static) -> Self {
        let state = Shared::default();
        Self {
            shortcut,
            _listener: backend::Listener::start(shortcut, Box::new(press), state.clone()),
            state,
        }
    }

    pub fn state(&self) -> State {
        let state = self.state.lock();
        state.unwrap_or_else(PoisonError::into_inner).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shortcut(modifiers: Modifiers, key: Key) -> Shortcut {
        Shortcut::new(modifiers, key)
    }

    #[test]
    fn shortcuts_have_names() {
        assert_eq!(Shortcut::default().label(), "Ctrl+F8");
        let all = Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT;
        assert_eq!(shortcut(all, Key::Num1).label(), "Ctrl+Alt+Shift+1");
    }

    #[test]
    fn typing_is_not_taken_away() {
        let none = Modifiers::NONE;
        for (modifiers, key, usable) in [
            (Modifiers::CTRL, Key::F8, true),
            (none, Key::F24, true),
            (none, Key::Pause, true),
            (none, Key::L, false),
            (Modifiers::SHIFT, Key::L, false),
            (Modifiers::ALT, Key::Num5, true),
            (Modifiers::CTRL, Key::Escape, false),
            (Modifiers::CTRL, Key::Comma, false),
            (none, Key::F25, false),
        ] {
            let shortcut = shortcut(modifiers, key);
            assert_eq!(shortcut.problem().is_none(), usable, "{shortcut:?}");
        }
    }
}
