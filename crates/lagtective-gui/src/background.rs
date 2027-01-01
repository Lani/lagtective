//! Running in the background: the window is gone, and the pings go on behind an icon in the
//! tray.
//!
//! That is another process of the same program, as one that has had a window
//! keeps the graphics driver, which takes more memory than all the rest. The
//! two hand over the pings through the recording: one stops and tells the other
//! what to go on with.

use std::io::{self, BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;
use std::time::{Duration, Instant};

use crate::instance::{Instance, Wish};
use crate::keys::{Keys, State};
use crate::session::{Background, Handover};
use crate::tray::{Choice, Status, Tray};

/// Starts the tray icon.
pub const TRAY: &str = "--tray";
/// Starts the window again.
pub const RESUME: &str = "--resume";

const READY: &str = "ready";

/// Another process that is ready to take over. It ends if it is told nothing.
pub struct Successor(ChildStdin);

pub type Starting = Receiver<Result<Successor, String>>;

/// Start this program again, for one of the two above. `wake` is called when
/// there is an answer. See `Request` for the token.
pub fn launch(
    what: &'static str,
    token: Option<String>,
    wake: impl FnOnce() + Send + 'static,
) -> Starting {
    let (tx, rx) = channel();
    thread::spawn(move || {
        _ = tx.send(start(what, token));
        wake();
    });
    rx
}

fn start(what: &str, token: Option<String>) -> Result<Successor, String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = Command::new(program);
    command.arg(what);
    if let Some(token) = token {
        command.env("XDG_ACTIVATION_TOKEN", token);
    }
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    command.stderr(Stdio::null());
    // Ctrl+C in a terminal is not meant for it.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child: Child = command.spawn().map_err(|e| e.to_string())?;
    let mut answer = String::new();
    if let Some(output) = child.stdout.take() {
        _ = BufReader::new(output).read_line(&mut answer);
    }
    match (answer.trim(), child.stdin.take()) {
        (READY, Some(input)) => Ok(Successor(input)),
        (problem, input) => {
            drop(input);
            _ = child.wait();
            Err(match problem {
                "" => "it ended right away".to_owned(),
                problem => problem.to_owned(),
            })
        }
    }
}

impl Successor {
    /// Afterwards the pings are not ours any more.
    pub fn give(mut self, handover: &Handover) -> io::Result<()> {
        let text = ron::to_string(handover).map_err(io::Error::other)?;
        writeln!(self.0, "{text}")?;
        self.0.flush()
    }
}

/// Tell the process before this one that this one can take over, and wait for
/// it to do so. `None` if it does not.
pub fn take_over() -> Option<Handover> {
    answer(READY);
    let mut line = String::new();
    io::stdin().read_line(&mut line).ok()?;
    ron::from_str(&line).ok()
}

/// Nobody may be listening, so do not panic.
fn answer(text: &str) {
    let mut output = io::stdout();
    _ = writeln!(output, "{text}").and_then(|()| output.flush());
}

/// The process with the tray icon. Returns once a window took over.
pub fn run() {
    let (tx, choices) = channel();
    let wake = tx.clone();
    let tray = match Tray::start(tx) {
        Ok(tray) => tray,
        Err(problem) => return answer(&problem),
    };
    let Some(mut handover) = take_over() else {
        return;
    };
    let shortcut = handover.settings.shortcut;
    let (mut pings, mut problem) = match Background::start(&handover) {
        Ok(pings) => (Some(pings), None),
        Err(problem) => (None, Some(format!("Couldn’t record: {problem}"))),
    };
    let mut keys = pings.as_ref().map(|pings| {
        let marker = pings.marker.clone();
        Keys::listen(shortcut, move || marker.mark())
    });
    let mut opening: Option<Starting> = None;
    let mut shown = Status::default();
    let started = Instant::now();
    let mut told = false;
    // Starting the program again opens the window.
    let listen = {
        let wake = wake.clone();
        move || {
            let wake = wake.clone();
            Instance::new(None, move || _ = wake.send(Choice::Ready))
        }
    };
    let mut instance = Some(listen());
    loop {
        if pings.as_ref().is_some_and(Background::is_over) {
            keys = None;
        }
        let status = status(&handover.host, pings.as_ref(), keys.as_ref(), &mut problem);
        if status != shown {
            tray.show(status.clone());
            shown = status;
        }
        if !told {
            // The desktop may take a while, or ask the user first.
            let waited = started.elapsed() > Duration::from_secs(3);
            let keys = keys.as_ref().map_or(State::Starting, Keys::state);
            if waited || problem.is_some() || keys != State::Starting {
                let (title, text) = greeting(&handover.settings.shortcut.label(), &keys, &problem);
                tray.tell(title, &text);
                told = true;
            }
        }
        // The rest is not urgent.
        let pause = if told { 1000 } else { 100 };
        let mut open = false;
        let mut token = None;
        match choices.recv_timeout(Duration::from_millis(pause)) {
            Ok(Choice::Mark) => {
                if let Some(pings) = &pings {
                    pings.marker.mark();
                }
            }
            Ok(what @ (Choice::Open | Choice::Stop)) => {
                if what == Choice::Stop {
                    keys = None;
                    if let Some(pings) = &mut pings {
                        pings.stop();
                    }
                }
                open = true;
            }
            Ok(Choice::Ready) | Err(_) => {}
        }
        for request in instance.iter().flat_map(Instance::requests) {
            open = true;
            token = request.token;
            if request.wish != Wish::Window {
                handover.wish = request.wish;
            }
        }
        if open && opening.is_none() {
            problem = None;
            opening = Some(launch(RESUME, token, {
                let wake = wake.clone();
                move || _ = wake.send(Choice::Ready)
            }));
        }
        match opening.as_ref().map(Receiver::try_recv) {
            Some(Ok(Ok(window))) => {
                handover.live = pings.as_ref().is_some_and(|pings| !pings.is_over());
                // The keys have to be free for the window, and so has the place of
                // the one that is there.
                keys = None;
                drop(instance.take());
                if let Some(pings) = &mut pings {
                    pings.stop();
                }
                if window.give(&handover).is_ok() {
                    return;
                }
                instance = Some(listen());
                opening = None;
                problem = Some("Couldn’t open the window".to_owned());
            }
            Some(Ok(Err(why))) => {
                opening = None;
                problem = Some(format!("Couldn’t open the window: {why}"));
            }
            Some(Err(TryRecvError::Disconnected)) => opening = None,
            Some(Err(TryRecvError::Empty)) | None => {}
        }
    }
}

/// The title and the text of the notification at the start. The window is gone
/// all of a sudden, so it says where it went.
fn greeting(shortcut: &str, keys: &State, problem: &Option<String>) -> (&'static str, String) {
    if let Some(problem) = problem {
        return ("A problem in the background", problem.clone());
    }
    let back = "Click the tray icon to get the window back.";
    let menu = "Use the menu of the tray icon to mark lag, or click it to get the window back.";
    let text = match keys {
        State::Works(other) => {
            let keys = other.as_deref().unwrap_or(shortcut);
            format!("Press {keys} when it lags. {back}")
        }
        State::Partly => {
            format!("Press {shortcut} when it lags. Some programs keep it to themselves. {back}")
        }
        State::Failed(why) => format!("{why}. {menu}"),
        State::Starting => menu.to_owned(),
    };
    ("Still pinging in the background", text)
}

fn status(
    host: &str,
    pings: Option<&Background>,
    keys: Option<&Keys>,
    problem: &mut Option<String>,
) -> Status {
    let pinging = pings.is_some_and(|pings| !pings.is_over());
    let (marks, failed) = pings.map_or((0, None), Background::state);
    if let Some(failed) = failed {
        *problem = Some(failed);
    }
    let marks = match marks {
        0 => String::new(),
        1 => " · 1 mark".to_owned(),
        marks => format!(" · {marks} marks"),
    };
    let doing = if pinging {
        "Pinging"
    } else {
        "Stopped pinging"
    };
    let shortcut = keys.and_then(|keys| match keys.state() {
        State::Works(Some(other)) => Some(other),
        State::Works(None) | State::Partly => Some(keys.shortcut.label()),
        State::Starting | State::Failed(_) => None,
    });
    Status {
        text: problem
            .clone()
            .unwrap_or_else(|| format!("{doing} {host}{marks}")),
        shortcut,
        pinging,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notification_only_promises_keys_that_work() {
        let text = |keys: State| greeting("Ctrl+F8", &keys, &None).1;
        let back = "Click the tray icon to get the window back.";
        assert_eq!(
            text(State::Works(None)),
            format!("Press Ctrl+F8 when it lags. {back}")
        );
        // The desktop chose others.
        let other = State::Works(Some("Alt+L".to_owned()));
        assert!(text(other).starts_with("Press Alt+L when"));
        let taken = "Another program uses Ctrl+F8".to_owned();
        assert_eq!(
            text(State::Failed(taken)),
            "Another program uses Ctrl+F8. Use the menu of the tray icon to mark lag, \
             or click it to get the window back."
        );
        assert!(!text(State::Starting).contains("Ctrl+F8"));
        let problem = "Couldn’t record: disk full".to_owned();
        let (title, text) = greeting("Ctrl+F8", &State::Starting, &Some(problem.clone()));
        assert_eq!((title, text), ("A problem in the background", problem));
    }
}
