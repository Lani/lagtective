//! Through the desktop portal, which is the only way on Wayland. Without one,
//! from the X server. Under Wayland that only knows about X11 programs, which
//! many games are.

use std::convert::Infallible;
use std::env;
use std::thread::{self, JoinHandle};

use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use ashpd::zbus::Connection;
use futures_channel::oneshot;
use futures_lite::{StreamExt, future};
use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    ClientMessageEvent, ConnectionExt, CreateWindowAux, EventMask, GrabMode, ModMask, Window,
    WindowClass,
};
use x11rb::rust_connection::RustConnection;

use super::{OnKeyboard, Shared, Shortcut, State, name_on_keyboard, report};
use crate::APP_ID;

pub struct Listener {
    stop: Option<oneshot::Sender<()>>,
    x11: Option<(std::sync::Arc<X11>, JoinHandle<()>)>,
}

impl Listener {
    pub fn start(shortcut: Shortcut, press: Box<dyn Fn() + Send>, state: Shared) -> Self {
        let wayland = env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty());
        if !wayland {
            // The X server has always been able to do this.
            return Self {
                stop: None,
                x11: X11::listen(shortcut, press, state, State::Works(None)),
            };
        }
        let (stop, stopped) = oneshot::channel();
        thread::spawn(move || {
            let mut stopped = stopped;
            let ended = future::block_on(future::or(
                async { portal(&shortcut, &press, &state).await.err() },
                async {
                    // Also if the listener is gone without a word.
                    _ = (&mut stopped).await;
                    None
                },
            ));
            if ended.is_none() {
                return;
            }
            let x11 = X11::listen(shortcut, press, state, State::Partly);
            _ = future::block_on(stopped);
            X11::end(x11);
        });
        Self {
            stop: Some(stop),
            x11: None,
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            _ = stop.send(());
        }
        X11::end(self.x11.take());
    }
}

/// Listen until the portal goes away or refuses.
async fn portal(
    shortcut: &Shortcut,
    press: &dyn Fn(),
    state: &Shared,
) -> ashpd::Result<Infallible> {
    const NAME: &str = "mark-lag";
    // Ends the session with it. A shared one would keep the keys.
    let connection = Connection::session().await?;
    // The portal wants to know who asks. It cannot tell by itself unless the
    // desktop started the program. Older ones do not have this.
    if let Ok(id) = APP_ID.try_into() {
        _ = ashpd::register_host_app_with_connection(connection.clone(), id).await;
    }
    let portal = GlobalShortcuts::with_connection(connection).await?;
    let session = portal.create_session(Default::default()).await?;
    let mut pressed = portal.receive_activated().await?;
    let trigger = trigger(shortcut);
    let new = NewShortcut::new(NAME, "Mark lag").preferred_trigger(trigger.as_str());
    let bound = portal
        .bind_shortcuts(&session, &[new], None, Default::default())
        .await?
        .response()?;
    let Some(bound) = bound.shortcuts().first() else {
        return Err(ashpd::Error::NoResponse);
    };
    let name = bound.trigger_description().to_owned();
    report(state, State::Works(Some(name).filter(|n| !n.is_empty())));
    while let Some(event) = pressed.next().await {
        if event.shortcut_id() == NAME {
            press();
        }
    }
    Err(ashpd::Error::NoResponse)
}

/// As the portals want it, for example "CTRL+F8".
fn trigger(shortcut: &Shortcut) -> String {
    let mut text = String::new();
    for (on, name) in [
        (shortcut.ctrl, "CTRL+"),
        (shortcut.alt, "ALT+"),
        (shortcut.shift, "SHIFT+"),
    ] {
        text += if on { name } else { "" };
    }
    match name_on_keyboard(shortcut.key) {
        Some(OnKeyboard::Character(c)) => text.push(c.to_ascii_lowercase().into()),
        Some(OnKeyboard::Function(n)) => text += &format!("F{n}"),
        Some(OnKeyboard::Named(name, ..)) => text += name,
        None => {}
    }
    text
}

fn keysym(shortcut: &Shortcut) -> u32 {
    match name_on_keyboard(shortcut.key) {
        Some(OnKeyboard::Character(c)) => c.to_ascii_lowercase().into(),
        Some(OnKeyboard::Function(n)) => 0xffbd + u32::from(n),
        Some(OnKeyboard::Named(_, code, _)) => code,
        None => 0,
    }
}

struct X11 {
    connection: RustConnection,
    /// Only there to send it a message that ends the waiting.
    window: Window,
}

impl X11 {
    fn listen(
        shortcut: Shortcut,
        press: Box<dyn Fn() + Send>,
        state: Shared,
        works: State,
    ) -> Option<(std::sync::Arc<Self>, JoinHandle<()>)> {
        let x11 = match Self::grab(&shortcut) {
            Ok(Some(x11)) => std::sync::Arc::new(x11),
            Ok(None) => {
                let text = format!("Another program uses {}", shortcut.label());
                report(&state, State::Failed(text));
                return None;
            }
            Err(_) => {
                let text = "This desktop has no shortcuts for all programs".to_owned();
                report(&state, State::Failed(text));
                return None;
            }
        };
        report(&state, works);
        let own = x11.clone();
        let thread = thread::spawn(move || {
            while let Ok(event) = own.connection.wait_for_event() {
                match event {
                    Event::KeyPress(_) => press(),
                    Event::ClientMessage(_) => break,
                    _ => {}
                }
            }
        });
        Some((x11, thread))
    }

    /// `None` if someone else has the keys.
    fn grab(shortcut: &Shortcut) -> Result<Option<Self>, Box<dyn std::error::Error>> {
        let (connection, screen) = x11rb::connect(None)?;
        let setup = connection.setup();
        let root = setup.roots[screen].root;
        let window = connection.generate_id()?;
        let (first, count) = (setup.min_keycode, setup.max_keycode - setup.min_keycode + 1);
        let input_only = WindowClass::INPUT_ONLY;
        let options = CreateWindowAux::new();
        connection.create_window(0, window, root, 0, 0, 1, 1, 0, input_only, 0, &options)?;

        let map = connection.get_keyboard_mapping(first, count)?.reply()?;
        let per_key = usize::from(map.keysyms_per_keycode).max(1);
        let wanted = keysym(shortcut);
        let key = map
            .keysyms
            .chunks(per_key)
            .position(|k| k.contains(&wanted));
        let key = first + u8::try_from(key.ok_or("not on this keyboard")?)?;

        let mut modifiers = ModMask::from(0u16);
        for (on, mask) in [
            (shortcut.ctrl, ModMask::CONTROL),
            (shortcut.alt, ModMask::M1),
            (shortcut.shift, ModMask::SHIFT),
        ] {
            modifiers |= if on { mask } else { ModMask::from(0u16) };
        }
        // Caps Lock and Num Lock count as modifiers, but should not matter.
        let none = ModMask::from(0u16);
        for locks in [
            none,
            ModMask::LOCK,
            ModMask::M2,
            ModMask::LOCK | ModMask::M2,
        ] {
            let modifiers = modifiers | locks;
            let mode = GrabMode::ASYNC;
            let grab = connection.grab_key(false, root, modifiers, key, mode, mode)?;
            if grab.check().is_err() {
                return Ok(None);
            }
        }
        connection.flush()?;
        Ok(Some(Self { connection, window }))
    }

    fn end(listening: Option<(std::sync::Arc<Self>, JoinHandle<()>)>) {
        let Some((x11, thread)) = listening else {
            return;
        };
        let event = ClientMessageEvent::new(32, x11.window, 1u32, [0; 5]);
        let sent = x11
            .connection
            .send_event(false, x11.window, EventMask::NO_EVENT, event);
        if sent.is_ok() && x11.connection.flush().is_ok() {
            _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Key;

    #[test]
    fn keys_are_named_as_the_desktop_wants() {
        let mut shortcut = Shortcut::default();
        assert_eq!(
            (&*trigger(&shortcut), keysym(&shortcut)),
            ("CTRL+F8", 0xffc5)
        );
        shortcut.key = Key::M;
        shortcut.shift = true;
        assert_eq!(
            (&*trigger(&shortcut), keysym(&shortcut)),
            ("CTRL+SHIFT+m", 0x6d)
        );
    }
}
