//! The icon in the tray, which is all there is to see while it runs in the background.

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

impl Status {
    /// What shows when the pointer is on the icon.
    fn tooltip(&self) -> String {
        match &self.shortcut {
            Some(keys) if self.pinging => format!("{}\n{keys} marks lag", self.text),
            _ => self.text.clone(),
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tooltip_has_the_keys_while_they_work() {
        let mut status = Status {
            text: "Pinging 1.1.1.1".to_owned(),
            shortcut: Some("Ctrl+F8".to_owned()),
            pinging: true,
        };
        assert_eq!(status.tooltip(), "Pinging 1.1.1.1\nCtrl+F8 marks lag");
        status.pinging = false;
        assert_eq!(status.tooltip(), "Pinging 1.1.1.1");
    }

    /// Shows a notification on this desktop, so only when asked.
    #[test]
    #[ignore = "shows something on the screen"]
    fn a_notification_shows() {
        backend::try_notification("Still pinging in the background", "This is only a test.");
    }
}
