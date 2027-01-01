//! A named pipe. Windows lets only one process have it, and removes it when that
//! one ends, in whatever way.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_REJECT_REMOTE_CLIENTS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

pub trait Stream: Read + Write {}
impl Stream for File {}

pub struct Listener(File);

pub fn place(_data: &Path, name: &str) -> PathBuf {
    PathBuf::from(format!(r"\\.\pipe\{name}"))
}

impl Listener {
    /// `None` if someone else is there.
    pub fn claim(place: &Path) -> io::Result<Option<Self>> {
        let name: Vec<u16> = place.to_string_lossy().encode_utf16().chain([0]).collect();
        // SAFETY: `name` ends with a zero and outlives the call. Without other
        // rules, only this user and administrators can write to it.
        let pipe = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                // Plain bytes, and calls that wait.
                PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                0,
                std::ptr::null(),
            )
        };
        if pipe == INVALID_HANDLE_VALUE {
            let problem = io::Error::last_os_error();
            return match problem.raw_os_error().map(|code| code as u32) {
                Some(ERROR_ACCESS_DENIED | ERROR_PIPE_BUSY) => Ok(None),
                _ => Err(problem),
            };
        }
        // SAFETY: nobody else has this handle.
        Ok(Some(Self(unsafe { File::from_raw_handle(pipe) })))
    }

    /// Wait for someone to connect.
    pub fn serve<T>(
        &mut self,
        answer: impl FnOnce(&mut dyn Stream) -> io::Result<T>,
    ) -> io::Result<T> {
        let pipe = self.0.as_raw_handle();
        // SAFETY: the handle is open as long as `self` is there.
        let connected = unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) } != 0;
        let problem = io::Error::last_os_error();
        // It can also have connected before.
        let result = if connected || problem.raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32) {
            answer(&mut self.0)
        } else {
            Err(problem)
        };
        // Otherwise the end of the connection can take the answer with it. This
        // waits until it was read, or the other one is gone.
        _ = self.0.sync_all();
        // SAFETY: as above.
        unsafe { DisconnectNamedPipe(pipe) };
        result
    }
}

pub fn connect(place: &Path) -> io::Result<File> {
    let pipe = File::options().read(true).write(true).open(place)?;
    // Only the program that the user just started may come to the front. It
    // passes that on, also to a window that the one in the tray has to start.
    // SAFETY: takes no pointers. If it fails, the taskbar blinks instead.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    Ok(pipe)
}
