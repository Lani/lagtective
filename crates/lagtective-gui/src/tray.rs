//! The icon in the tray, which is all there is to see in game mode.

use std::sync::mpsc::Sender;

#[cfg(target_os = "linux")]
#[path = "tray/linux.rs"]
mod backend;
#[cfg(windows)]
#[path = "tray/windows.rs"]
mod backend;

pub use backend::Tray;

/// What was chosen in the menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    Open,
    Mark,
    Stop,
    /// Not in the menu: the window that was asked for is ready.
    Ready,
}

/// What the icon tells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// For the tooltip.
    pub text: String,
    /// The shortcut, to show it in the menu.
    pub shortcut: Option<String>,
    /// Whether there is something to mark or to stop.
    pub pinging: bool,
}

/// The entries of the menu, and whether they can be chosen.
fn menu(status: &Status) -> [(Choice, &'static str, bool); 3] {
    [
        (Choice::Open, "Open", true),
        (Choice::Mark, "Mark lag", status.pinging),
        (Choice::Stop, "Stop", status.pinging),
    ]
}

type Choices = Sender<Choice>;
