//! The notification area. Its messages go to a window that is never shown, on
//! a thread of its own.

use std::cell::RefCell;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(test)]
use windows_sys::Win32::UI::Shell::NIN_BALLOONSHOW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_NOSOUND, NIIF_RESPECT_QUIET_TIME, NIIF_USER,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetSystemMetrics, HICON, LR_DEFAULTCOLOR, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON,
    SM_CYSMICON, SetForegroundWindow, SetMenuDefaultItem, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONUP,
    WM_NULL, WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPED,
};

use super::{Choice, Choices, Status, menu};

const ON_ICON: u32 = WM_APP + 1;
/// The status changed.
const SHOW: u32 = WM_APP + 2;
/// There is something to tell.
const TELL: u32 = WM_APP + 3;

/// What belongs to the thread of the icon.
struct Own {
    choices: Choices,
    status: Arc<Mutex<Status>>,
    message: Arc<Mutex<Message>>,
    icon: HICON,
    /// Sent when the taskbar starts anew, and all icons are gone.
    taskbar: u32,
}

impl Own {
    fn status(&self) -> Status {
        let status = self.status.lock();
        status.unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// The title and the text of a notification.
type Message = (String, String);

thread_local!(static OWN: RefCell<Option<Own>> = const { RefCell::new(None) });

pub struct Tray {
    /// A window, as a number because pointers stay on their thread.
    window: isize,
    status: Arc<Mutex<Status>>,
    message: Arc<Mutex<Message>>,
    thread: Option<JoinHandle<()>>,
}

impl Tray {
    /// Why there is no icon is for people to read.
    pub fn start(choices: Choices) -> Result<Self, String> {
        let (tx, rx) = channel();
        let status = Arc::<Mutex<Status>>::default();
        let message = Arc::<Mutex<Message>>::default();
        let shared = (status.clone(), message.clone());
        let thread = thread::spawn(move || {
            let window = create(choices, shared);
            let there = window.filter(|w| notify(*w, NIM_ADD));
            _ = tx.send(there.map(|w| w as isize));
            if there.is_none() {
                return;
            }
            let mut message = MSG::default();
            // SAFETY: `message` lives longer than the calls that use it.
            unsafe {
                while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                    DispatchMessageW(&message);
                }
            }
        });
        match rx.recv() {
            Ok(Some(window)) => Ok(Self {
                window,
                status,
                message,
                thread: Some(thread),
            }),
            _ => Err("Windows did not show an icon in the taskbar".to_owned()),
        }
    }

    pub fn show(&self, status: Status) {
        *self.status.lock().unwrap_or_else(PoisonError::into_inner) = status;
        // SAFETY: takes no pointers. Fails if the window is gone.
        unsafe { PostMessageW(self.window as HWND, SHOW, 0, 0) };
    }

    /// Show a notification for some seconds. Windows leaves it out if the user
    /// does not want to be disturbed.
    pub fn tell(&self, title: &str, text: &str) {
        *self.message.lock().unwrap_or_else(PoisonError::into_inner) =
            (title.to_owned(), text.to_owned());
        // SAFETY: takes no pointers. Fails if the window is gone.
        unsafe { PostMessageW(self.window as HWND, TELL, 0, 0) };
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // SAFETY: takes no pointers. Fails if the window is gone.
        unsafe { PostMessageW(self.window as HWND, WM_CLOSE, 0, 0) };
        // The icon would otherwise stay until the pointer gets there.
        if let Some(thread) = self.thread.take() {
            _ = thread.join();
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// As much as there is room for. The last one stays zero.
fn fill(to: &mut [u16], text: &str) {
    let room = to.len() - 1;
    for (to, from) in to[..room].iter_mut().zip(text.encode_utf16()) {
        *to = from;
    }
}

fn create(
    choices: Choices,
    (status, message): (Arc<Mutex<Status>>, Arc<Mutex<Message>>),
) -> Option<HWND> {
    let name = wide("Lagtective tray");
    // SAFETY: the names outlive the calls, and `on_message` has the signature
    // that Windows expects.
    unsafe {
        let own = Own {
            choices,
            status,
            message,
            icon: load_icon(),
            taskbar: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
        };
        OWN.set(Some(own));
        let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: GetModuleHandleW(std::ptr::null()),
            lpszClassName: name.as_ptr(),
            ..Default::default()
        };
        RegisterClassW(&class);
        let nothing = std::ptr::null_mut();
        // A normal window, as others are not told about a new taskbar.
        let window = CreateWindowExW(
            0,
            name.as_ptr(),
            name.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            nothing,
            nothing,
            class.hInstance,
            nothing,
        );
        (!window.is_null()).then_some(window)
    }
}

/// The drawing for small sizes, in the size of the taskbar.
fn load_icon() -> HICON {
    let file = include_bytes!("../../assets/icon/lagtective.ico");
    // SAFETY: `file` is a whole icon file. An offset beyond it gives no icon.
    unsafe {
        let (width, height) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        let read = |at: usize| {
            let bytes = file.get(at..at + 4)?;
            Some(u32::from_le_bytes(bytes.try_into().ok()?) as usize)
        };
        // In a file each entry ends with its size and offset. Take the first
        // that is large enough, or the largest.
        let count = usize::from(file[4]);
        let entry = |i: usize| 6 + 16 * i;
        let size = |i: &usize| match file[entry(*i)] {
            0 => 256,
            size => i32::from(size),
        };
        let mut entries: Vec<_> = (0..count).collect();
        entries.sort_by_key(size);
        let best = entries.iter().find(|i| size(i) >= width).or(entries.last());
        let image = best.and_then(|i| {
            let (length, offset) = (read(entry(*i) + 8)?, read(entry(*i) + 12)?);
            file.get(offset..offset + length)
        });
        image.map_or(std::ptr::null_mut(), |image| {
            let length = image.len() as u32;
            let version = 0x0003_0000;
            CreateIconFromResourceEx(
                image.as_ptr(),
                length,
                1,
                version,
                width,
                height,
                LR_DEFAULTCOLOR,
            )
        })
    }
}

/// Add, change or remove the icon.
fn notify(window: HWND, what: u32) -> bool {
    send(window, what, None)
}

fn send(window: HWND, what: u32, message: Option<&Message>) -> bool {
    OWN.with_borrow(|own| {
        let Some(own) = own else { return false };
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: ON_ICON,
            hIcon: own.icon,
            ..Default::default()
        };
        let text = format!("Lagtective\n{}", own.status().tooltip());
        fill(&mut data.szTip, text.trim_end());
        if let Some((title, text)) = message {
            data.uFlags |= NIF_INFO;
            data.dwInfoFlags = NIIF_USER | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME;
            fill(&mut data.szInfoTitle, title);
            fill(&mut data.szInfo, text);
        }
        // SAFETY: `data` is filled in and says how large it is.
        unsafe { Shell_NotifyIconW(what, &data) != 0 }
    })
}

/// Show the menu, and wait until something is chosen.
fn choose(window: HWND) -> Option<Choice> {
    // Not borrowed while it is open, as other messages come in meanwhile.
    let status = OWN.with_borrow(|own| own.as_ref().map(Own::status))?;
    let entries = menu(&status);
    // SAFETY: the texts are copied by Windows, and `place` outlives the call.
    unsafe {
        let popup = CreatePopupMenu();
        let text = wide(&status.text.replace('&', "&&"));
        AppendMenuW(popup, MF_STRING | MF_GRAYED, 0, text.as_ptr());
        AppendMenuW(popup, MF_SEPARATOR, 0, std::ptr::null());
        for (i, (choice, name, enabled)) in entries.iter().enumerate() {
            let shortcut = status.shortcut.as_ref().filter(|_| *choice == Choice::Mark);
            let text = shortcut.map_or(name.to_string(), |keys| format!("{name}\t{keys}"));
            let flags = if *enabled {
                MF_STRING
            } else {
                MF_STRING | MF_GRAYED
            };
            AppendMenuW(popup, flags, i + 1, wide(&text).as_ptr());
        }
        // What a click on the icon does.
        SetMenuDefaultItem(popup, 1, 0);
        let mut place = POINT::default();
        GetCursorPos(&mut place);
        // Without this it stays open when another window is clicked.
        SetForegroundWindow(window);
        let flags = TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY;
        let nothing = std::ptr::null();
        let chosen = TrackPopupMenu(popup, flags, place.x, place.y, 0, window, nothing);
        PostMessageW(window, WM_NULL, 0, 0);
        DestroyMenu(popup);
        let chosen = usize::try_from(chosen).ok()?.checked_sub(1)?;
        entries.get(chosen).map(|entry| entry.0)
    }
}

extern "system" fn on_message(window: HWND, kind: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let choose_this = |choice| {
        OWN.with_borrow(|own| {
            if let Some(own) = own {
                _ = own.choices.send(choice);
            }
        });
    };
    match kind {
        ON_ICON => match l as u32 {
            WM_LBUTTONUP | NIN_BALLOONUSERCLICK => choose_this(Choice::Open),
            #[cfg(test)]
            NIN_BALLOONSHOW => TOLD.store(true, std::sync::atomic::Ordering::Relaxed),
            WM_RBUTTONUP | WM_CONTEXTMENU => {
                if let Some(choice) = choose(window) {
                    choose_this(choice);
                }
            }
            _ => {}
        },
        SHOW => {
            notify(window, NIM_MODIFY);
        }
        TELL => {
            let message = OWN.with_borrow(|own| {
                let message = own.as_ref()?.message.lock();
                Some(message.unwrap_or_else(PoisonError::into_inner).clone())
            });
            send(window, NIM_MODIFY, message.as_ref());
        }
        WM_CLOSE => {
            notify(window, NIM_DELETE);
            // SAFETY: called on the thread that made the window.
            unsafe { DestroyWindow(window) };
        }
        WM_DESTROY => {
            let icon = OWN.take().map(|own| own.icon);
            // SAFETY: nobody uses the icon any more.
            unsafe {
                DestroyIcon(icon.unwrap_or(std::ptr::null_mut()));
                PostQuitMessage(0);
            }
        }
        _ => {
            let taskbar = OWN.with_borrow(|own| own.as_ref().map(|own| own.taskbar));
            if taskbar == Some(kind) && kind != 0 {
                notify(window, NIM_ADD);
            }
            // SAFETY: passes on what Windows sent.
            return unsafe { DefWindowProcW(window, kind, w, l) };
        }
    }
    0
}

#[cfg(test)]
static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
pub fn try_notification(title: &str, text: &str) {
    let (tx, _choices) = channel();
    let tray = Tray::start(tx).unwrap();
    tray.tell(title, text);
    std::thread::sleep(std::time::Duration::from_secs(8));
    let told = TOLD.load(std::sync::atomic::Ordering::Relaxed);
    assert!(told, "Windows did not show it. Is “Do not disturb” on?");
}
