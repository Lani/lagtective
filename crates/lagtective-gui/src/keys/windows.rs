//! `RegisterHotKey`: the normal way to do this. Nothing is put into other
//! programs, and Windows only tells about this one key.

use std::sync::mpsc::channel;
use std::thread::{self, JoinHandle};

use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_HOTKEY, WM_QUIT, WM_USER,
};

use super::{OnKeyboard, Shared, Shortcut, State, name_on_keyboard, report};

const ID: i32 = 1;

pub struct Listener {
    /// Of Windows, to send it a message.
    id: Option<u32>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    pub fn start(shortcut: Shortcut, press: Box<dyn Fn() + Send>, state: Shared) -> Self {
        let (tx, rx) = channel();
        let thread = thread::spawn(move || {
            let mut message = MSG::default();
            let nobody = std::ptr::null_mut();
            // SAFETY: `message` lives longer than the calls that fill it. The
            // first call only makes sure that the thread can get messages.
            unsafe {
                PeekMessageW(&mut message, nobody, WM_USER, WM_USER, PM_NOREMOVE);
                _ = tx.send(GetCurrentThreadId());
                if RegisterHotKey(nobody, ID, modifiers(&shortcut), code(&shortcut)) == 0 {
                    let text = format!("Another program uses {}", shortcut.label());
                    return report(&state, State::Failed(text));
                }
                report(&state, State::Works(None));
                while GetMessageW(&mut message, nobody, 0, 0) > 0 {
                    if message.message == WM_HOTKEY {
                        press();
                    }
                }
                UnregisterHotKey(nobody, ID);
            }
        });
        Self {
            id: rx.recv().ok(),
            thread: Some(thread),
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            // SAFETY: takes no pointers. If the thread has ended, it fails.
            unsafe { PostThreadMessageW(id, WM_QUIT, 0, 0) };
        }
        // Until then nobody else can have the keys.
        if let Some(thread) = self.thread.take() {
            _ = thread.join();
        }
    }
}

fn modifiers(shortcut: &Shortcut) -> u32 {
    let on = |on: bool, flag: u32| if on { flag } else { 0 };
    MOD_NOREPEAT
        | on(shortcut.ctrl, MOD_CONTROL)
        | on(shortcut.alt, MOD_ALT)
        | on(shortcut.shift, MOD_SHIFT)
}

/// The virtual-key code.
fn code(shortcut: &Shortcut) -> u32 {
    match name_on_keyboard(shortcut.key) {
        Some(OnKeyboard::Character(c)) => c.into(),
        Some(OnKeyboard::Function(n)) => 0x6f + u32::from(n),
        Some(OnKeyboard::Named(_, _, code)) => code.into(),
        // Not a key, so registering it fails.
        None => 0,
    }
}
