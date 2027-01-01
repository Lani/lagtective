//! Only one Lagtective at a time. Starting it again tells the one that is there,
//! in a window or behind the icon in the tray, what was asked for.
//!
//! The one that is there listens on a socket or a named pipe, which only it can
//! have. Each data folder has its own, so a copy with `LAGTECTIVE_DATA` is apart.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryIter, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::recordings;

#[cfg(unix)]
#[path = "instance/unix.rs"]
mod backend;
#[cfg(windows)]
#[path = "instance/windows.rs"]
mod backend;

pub use backend::Listener;

/// The one that is there may still be starting, or just be closing.
const PATIENCE: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_millis(30);
/// More than any request, so that nobody can fill the memory.
const MAX_LENGTH: u64 = 64 * 1024;
const DONE: &str = "done";

/// What someone who starts the program wants to see.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Wish {
    /// The window, as it is.
    #[default]
    Window,
    Log(PathBuf),
    Hosts(String),
}

impl Wish {
    /// From the command line.
    pub fn new(argument: Option<String>) -> Self {
        let Some(argument) = argument else {
            return Self::Window;
        };
        let path = Path::new(&argument);
        if path.is_file() {
            // The other process is in another folder.
            Self::Log(std::path::absolute(path).unwrap_or(path.to_owned()))
        } else {
            Self::Hosts(argument)
        }
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub wish: Wish,
    /// With this, Wayland lets a new window come to the front.
    pub token: Option<String>,
}

/// What became of starting the program.
pub enum Start {
    /// This one is the first. Without a listener if that could not be settled, as
    /// a second window is better than none.
    First(Option<Listener>),
    /// Another one does it.
    Told,
}

/// Find out if there is another one, and tell it what is wanted.
pub fn start(wish: Wish) -> Start {
    let Some(place) = place() else {
        return Start::First(None);
    };
    let token = std::env::var("XDG_ACTIVATION_TOKEN").ok();
    start_at(place, Request { wish, token }, PATIENCE)
}

fn start_at(place: PathBuf, request: Request, patience: Duration) -> Start {
    let (tx, rx) = channel();
    // On its own thread, as another one that hangs never answers.
    thread::spawn(move || {
        let began = Instant::now();
        while began.elapsed() < patience {
            if let Ok(Some(listener)) = Listener::claim(&place) {
                _ = tx.send(Start::First(Some(listener)));
                return;
            }
            if tell(&place, &request).is_ok() {
                _ = tx.send(Start::Told);
                return;
            }
            thread::sleep(PAUSE);
        }
    });
    rx.recv_timeout(patience).unwrap_or(Start::First(None))
}

fn tell(place: &Path, request: &Request) -> io::Result<()> {
    let text = ron::to_string(request).map_err(io::Error::other)?;
    let mut stream = backend::connect(place)?;
    writeln!(stream, "{text}")?;
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer)?;
    if answer.trim() == DONE {
        Ok(())
    } else {
        // It is closing.
        Err(io::ErrorKind::ConnectionAborted.into())
    }
}

/// Where the one of this user listens.
fn place() -> Option<PathBuf> {
    let data = recordings::data_dir()?;
    let data = data.canonicalize().unwrap_or(data);
    // FNV-1a. Unlike the hash of the standard library, it stays the same in
    // other versions of the program.
    let hash = data
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        });
    Some(backend::place(&data, &format!("lagtective-{hash:016x}")))
}

/// Being the one that is there, until this is dropped.
pub struct Instance {
    requests: Receiver<Request>,
    over: Arc<AtomicBool>,
    place: Option<PathBuf>,
    thread: Option<JoinHandle<()>>,
}

impl Instance {
    /// Without a listener it gets one as soon as the process before this one has
    /// let go. `wake` is called when there is a request.
    pub fn new(listener: Option<Listener>, wake: impl Fn() + Send + 'static) -> Self {
        Self::at(place(), listener, wake)
    }

    fn at(
        place: Option<PathBuf>,
        mut listener: Option<Listener>,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (tx, requests) = channel();
        let over = Arc::<AtomicBool>::default();
        let thread = place.clone().map(|place| {
            let over = over.clone();
            thread::spawn(move || {
                while !over.load(Ordering::SeqCst) {
                    let Some(there) = &mut listener else {
                        listener = Listener::claim(&place).ok().flatten();
                        if listener.is_none() {
                            thread::sleep(PAUSE);
                        }
                        continue;
                    };
                    let heard = there.serve(|stream| hear(stream, &tx, &over));
                    match heard {
                        Ok(true) => wake(),
                        Ok(false) => {}
                        // Nothing that can go on failing may keep a core busy.
                        Err(_) => thread::sleep(PAUSE),
                    }
                }
            })
        });
        Self {
            requests,
            over,
            place,
            thread,
        }
    }

    pub fn requests(&self) -> TryIter<'_, Request> {
        self.requests.try_iter()
    }
}

/// Whether there was a request.
fn hear(
    stream: &mut dyn backend::Stream,
    requests: &Sender<Request>,
    over: &AtomicBool,
) -> io::Result<bool> {
    let mut line = String::new();
    BufReader::new((&mut *stream).take(MAX_LENGTH)).read_line(&mut line)?;
    let Ok(request) = ron::from_str(&line) else {
        return Ok(false);
    };
    // Whoever asks tries again, and then finds the next one.
    if over.load(Ordering::SeqCst) || requests.send(request).is_err() {
        return Ok(false);
    }
    // It was heard, even if the other one did not wait for the answer.
    _ = writeln!(stream, "{DONE}");
    Ok(true)
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.over.store(true, Ordering::SeqCst);
        let (Some(thread), Some(place)) = (self.thread.take(), &self.place) else {
            return;
        };
        // It may be waiting for someone to connect.
        while !thread.is_finished() {
            drop(backend::connect(place));
            thread::sleep(Duration::from_millis(2));
        }
        _ = thread.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Leaves nothing behind.
    struct TestPlace(PathBuf);

    impl Drop for TestPlace {
        fn drop(&mut self) {
            _ = std::fs::remove_file(&self.0);
            _ = std::fs::remove_file(self.0.with_extension("lock"));
        }
    }

    fn test_place(name: &str) -> (TestPlace, PathBuf) {
        let name = format!("lagtective-test-{}-{name}", std::process::id());
        let place = backend::place(&std::env::temp_dir(), &name);
        (TestPlace(place.clone()), place)
    }

    fn hosts(hosts: &str) -> Request {
        Request {
            wish: Wish::Hosts(hosts.to_owned()),
            token: None,
        }
    }

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn the_second_one_tells_the_first() {
        let (_clean, place) = test_place("second");
        let Start::First(Some(listener)) = start_at(place.clone(), hosts("a"), SECOND) else {
            panic!("there was another one");
        };
        // The first is still starting, and nobody listens yet.
        let early = thread::spawn({
            let place = place.clone();
            move || start_at(place, hosts("b"), 5 * SECOND)
        });
        thread::sleep(Duration::from_millis(100));
        let (tx, woken) = channel();
        let first = Instance::at(Some(place.clone()), Some(listener), move || {
            _ = tx.send(());
        });
        assert!(matches!(early.join().unwrap(), Start::Told));
        woken.recv_timeout(SECOND).unwrap();
        for i in 0..20 {
            let more = hosts(&i.to_string());
            assert!(matches!(start_at(place.clone(), more, SECOND), Start::Told));
        }
        let heard: Vec<_> = first.requests().collect();
        assert_eq!(heard.len(), 21);
        assert_eq!((&heard[0], &heard[20]), (&hosts("b"), &hosts("19")));
        // Once it is gone, the next one is the first.
        drop(first);
        let next = start_at(place, hosts("c"), SECOND);
        assert!(matches!(next, Start::First(Some(_))));
    }

    #[test]
    fn another_process_can_take_over() {
        let (_clean, place) = test_place("over");
        let listener = Listener::claim(&place).unwrap();
        let old = Instance::at(Some(place.clone()), listener, || {});
        assert!(matches!(
            start_at(place.clone(), hosts("a"), SECOND),
            Start::Told
        ));
        let new = Instance::at(Some(place.clone()), None, || {});
        thread::sleep(Duration::from_millis(100));
        assert_eq!(new.requests().count(), 0);
        drop(old);
        thread::sleep(Duration::from_millis(200));
        assert!(matches!(start_at(place, hosts("b"), SECOND), Start::Told));
        assert_eq!(new.requests().collect::<Vec<_>>(), [hosts("b")]);
    }

    #[test]
    fn one_that_hangs_does_not_keep_others_from_starting() {
        let (_clean, place) = test_place("hangs");
        let _hangs = Listener::claim(&place).unwrap().unwrap();
        let began = Instant::now();
        let start = start_at(place, hosts("a"), SECOND / 2);
        assert!(matches!(start, Start::First(None)));
        assert!(began.elapsed() < 2 * SECOND);
    }

    #[test]
    fn a_log_is_found_from_another_folder() {
        // Tests run in the folder of the crate.
        let Wish::Log(path) = Wish::new(Some("Cargo.toml".to_owned())) else {
            panic!("not a log");
        };
        assert!(path.is_absolute() && path.is_file());
        assert_eq!(Wish::new(None), Wish::Window);
        let host = "example.com".to_owned();
        assert_eq!(Wish::new(Some(host.clone())), Wish::Hosts(host));
    }
}
