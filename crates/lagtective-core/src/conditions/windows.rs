//! Windows: the IP helper API, and the WLAN API for the signal.

use std::ffi::c_void;
use std::mem::zeroed;
use std::net::IpAddr;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{FreeLibrary, HANDLE, HMODULE};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetBestRoute2, GetIfEntry2, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, MIB_IF_ROW2,
    MIB_IPFORWARD_ROW2,
};
use windows_sys::Win32::NetworkManagement::WiFi::{
    WLAN_INTF_OPCODE, WLAN_OPCODE_VALUE_TYPE, wlan_intf_opcode_rssi,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, SOCKADDR_INET};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::core::{GUID, w};

use super::{Card, Link, signal_from_dbm};

/// The first flag of a card: it is real, not made by software.
const HARDWARE: u8 = 1;

pub struct System {
    /// `None` until it is needed, and then whether there is one.
    wifi: Option<Option<Wifi>>,
}

impl System {
    pub fn new() -> Self {
        Self { wifi: None }
    }

    pub fn look(&mut self, target: IpAddr) -> Option<Card> {
        // SAFETY: plain structs, for which zeros are valid.
        let (mut to, mut from): (SOCKADDR_INET, SOCKADDR_INET) = unsafe { zeroed() };
        let mut way: MIB_IPFORWARD_ROW2 = unsafe { zeroed() };
        match target {
            IpAddr::V4(ip) => {
                to.Ipv4.sin_family = AF_INET;
                to.Ipv4.sin_addr.S_un.S_addr = u32::from_ne_bytes(ip.octets());
            }
            IpAddr::V6(ip) => {
                to.Ipv6.sin6_family = AF_INET6;
                to.Ipv6.sin6_addr.u.Byte = ip.octets();
            }
        }
        // SAFETY: all pointers are to structs that live until it returns.
        let error = unsafe { GetBestRoute2(null(), 0, null(), &to, 0, &mut way, &mut from) };
        if error != 0 {
            return None;
        }
        // SAFETY: as above. It is found by the number that was filled in.
        let mut card: MIB_IF_ROW2 = unsafe { zeroed() };
        card.InterfaceLuid = way.InterfaceLuid;
        if unsafe { GetIfEntry2(&mut card) } != 0 {
            return None;
        }
        // SAFETY: every variant is made of plain numbers, and the family, which
        // is at the same place in all, tells which one it is.
        let gateway = unsafe {
            match way.NextHop.si_family {
                AF_INET => Some(IpAddr::from(
                    way.NextHop.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes(),
                )),
                AF_INET6 => Some(IpAddr::from(way.NextHop.Ipv6.sin6_addr.u.Byte)),
                _ => None,
            }
        };
        let real = card.InterfaceAndOperStatusFlags._bitfield & HARDWARE != 0;
        let link = match card.Type {
            IF_TYPE_IEEE80211 => {
                let wifi = self.wifi.get_or_insert_with(Wifi::open);
                let signal = wifi.as_ref().and_then(|w| w.signal(&card.InterfaceGuid));
                Link::Wifi { signal }
            }
            IF_TYPE_ETHERNET_CSMACD if real => Link::Cable,
            _ => Link::Other,
        };
        Some(Card {
            // SAFETY: the same number in another form.
            id: unsafe { card.InterfaceLuid.Value },
            link: Some(link),
            gateway: gateway.filter(|ip| !ip.is_unspecified()),
            bytes: Some((card.InOctets, card.OutOctets)),
        })
    }
}

type Open = unsafe extern "system" fn(u32, *const c_void, *mut u32, *mut HANDLE) -> u32;
type Close = unsafe extern "system" fn(HANDLE, *const c_void) -> u32;
/// Any function, as it is found.
type Found = unsafe extern "system" fn() -> isize;
type Free = unsafe extern "system" fn(*const c_void);
type Query = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    WLAN_INTF_OPCODE,
    *const c_void,
    *mut u32,
    *mut *mut c_void,
    *mut WLAN_OPCODE_VALUE_TYPE,
) -> u32;

/// The WLAN API. Some editions of Windows do not have it, and the program must
/// start there too, so it is only loaded when there is a card for it.
struct Wifi {
    library: HMODULE,
    handle: HANDLE,
    query: Query,
    free: Free,
    close: Close,
}

impl Wifi {
    fn open() -> Option<Self> {
        // SAFETY: the name is a valid string, and only the folder of Windows is
        // searched. The functions have had these types since Windows Vista.
        unsafe {
            let library =
                LoadLibraryExW(w!("wlanapi.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if library.is_null() {
                return None;
            }
            let find = |name: &std::ffi::CStr| GetProcAddress(library, name.as_ptr().cast());
            let functions = (
                find(c"WlanOpenHandle"),
                find(c"WlanQueryInterface"),
                find(c"WlanFreeMemory"),
                find(c"WlanCloseHandle"),
            );
            if let (Some(open), Some(query), Some(free), Some(close)) = functions {
                let open = std::mem::transmute::<Found, Open>(open);
                let (mut version, mut handle) = (0, null_mut());
                if open(2, null(), &mut version, &mut handle) == 0 {
                    return Some(Self {
                        library,
                        handle,
                        query: std::mem::transmute::<Found, Query>(query),
                        free: std::mem::transmute::<Found, Free>(free),
                        close: std::mem::transmute::<Found, Close>(close),
                    });
                }
            }
            FreeLibrary(library);
            None
        }
    }

    /// Asks for the strength only. To ask for the whole connection, which has
    /// the name of the network, Windows wants access to the location.
    fn signal(&self, card: &GUID) -> Option<u8> {
        let (mut size, mut data) = (0, null_mut());
        // SAFETY: the handle is open, and the pointers are valid until it
        // returns. What it allocates is an `i32`, and is freed once.
        unsafe {
            let code = wlan_intf_opcode_rssi;
            let (size_at, data_at) = (&mut size, &mut data);
            let error = (self.query)(
                self.handle,
                card,
                code,
                null(),
                size_at,
                data_at,
                null_mut(),
            );
            if error != 0 || data.is_null() {
                return None;
            }
            let strength = (size as usize >= size_of::<i32>()).then(|| *data.cast::<i32>());
            (self.free)(data);
            signal_from_dbm(strength?)
        }
    }
}

impl Drop for Wifi {
    fn drop(&mut self) {
        // SAFETY: both are open, and nothing uses them any more.
        unsafe {
            (self.close)(self.handle, null());
            FreeLibrary(self.library);
        }
    }
}
