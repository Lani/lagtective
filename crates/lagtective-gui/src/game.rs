//! Game mode: the window is gone, and the pings go on behind an icon in the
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
use std::time::Duration;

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
/// there is an answer.
pub fn launch(what: &'static str, wake: impl FnOnce() + Send + 'static) -> Starting {
    let (tx, rx) = channel();
    thread::spawn(move || {
        _ = tx.send(start(what));
        wake();
    });
    rx
}

fn start(what: &str) -> Result<Successor, String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = Command::new(program);
    command.arg(what);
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
    loop {
        if pings.as_ref().is_some_and(Background::is_over) {
            keys = None;
        }
        let status = status(&handover.host, pings.as_ref(), keys.as_ref(), &mut problem);
        if status != shown {
            tray.show(status.clone());
            shown = status;
        }
        // The rest is not urgent.
        match choices.recv_timeout(Duration::from_secs(1)) {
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
                if opening.is_none() {
                    problem = None;
                    opening = Some(launch(RESUME, {
                        let wake = wake.clone();
                        move || _ = wake.send(Choice::Ready)
                    }));
                }
            }
            Ok(Choice::Ready) | Err(_) => {}
        }
        match opening.as_ref().map(Receiver::try_recv) {
            Some(Ok(Ok(window))) => {
                handover.live = pings.as_ref().is_some_and(|pings| !pings.is_over());
                // The keys have to be free for the window.
                keys = None;
                if let Some(pings) = &mut pings {
                    pings.stop();
                }
                if window.give(&handover).is_ok() {
                    return;
                }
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
