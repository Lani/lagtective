//! A socket in the folder of the user. The lock on the file next to it tells
//! whether someone is there, as a socket stays behind after a crash.

use std::fs::{self, File, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

pub trait Stream: Read + Write {}
impl Stream for UnixStream {}

pub struct Listener {
    socket: UnixListener,
    /// Free again once it is closed.
    _lock: File,
}

/// Nobody else can get into either folder. The first one is emptied at the end of
/// the session, and its name is short enough for a socket.
pub fn place(data: &Path, name: &str) -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let runtime = runtime.filter(|dir| dir.is_dir());
    runtime.unwrap_or(data.to_owned()).join(name)
}

impl Listener {
    /// `None` if someone else is there.
    pub fn claim(place: &Path) -> io::Result<Option<Self>> {
        let lock = File::create(place.with_extension("lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(problem)) => return Err(problem),
        }
        // Left by one that crashed.
        _ = fs::remove_file(place);
        let socket = UnixListener::bind(place)?;
        Ok(Some(Self {
            socket,
            _lock: lock,
        }))
    }

    /// Wait for someone to connect.
    pub fn serve<T>(
        &mut self,
        answer: impl FnOnce(&mut dyn Stream) -> io::Result<T>,
    ) -> io::Result<T> {
        let (mut stream, _) = self.socket.accept()?;
        answer(&mut stream)
    }
}

pub fn connect(place: &Path) -> io::Result<UnixStream> {
    UnixStream::connect(place)
}
