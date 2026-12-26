//! Windows backend: the ICMP helper API in `iphlpapi.dll`.
//!
//! Windows builds the ICMP header and matches replies to requests itself. Each
//! request is asynchronous: when it completes, Windows calls `completed` on
//! this thread, but only while the thread is in `SleepEx`.

use std::ffi::c_void;
use std::io;
use std::mem::{size_of, take, zeroed};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::ptr::null_mut;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_IO_PENDING, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    ICMP_ECHO_REPLY, ICMPV6_ECHO_REPLY_LH, IP_OPTION_INFORMATION, Icmp6CreateFile,
    Icmp6ParseReplies, Icmp6SendEcho2, IcmpCloseHandle, IcmpCreateFile, IcmpParseReplies,
    IcmpSendEcho2,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET6, SOCKADDR_IN6};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
use windows_sys::Win32::System::Threading::SleepEx;

use crate::engine::{Answer, Arrival, Transport};
use crate::{Config, Outcome};

// Status codes from ipexport.h.
const IP_SUCCESS: u32 = 0;
const IP_DEST_NET_UNREACHABLE: u32 = 11002;
const IP_DEST_HOST_UNREACHABLE: u32 = 11003;
const IP_DEST_PROT_UNREACHABLE: u32 = 11004;
const IP_DEST_PORT_UNREACHABLE: u32 = 11005;
const IP_PACKET_TOO_BIG: u32 = 11009;
const IP_REQ_TIMED_OUT: u32 = 11010;
const IP_TTL_EXPIRED_TRANSIT: u32 = 11013;
const IP_TTL_EXPIRED_REASSEM: u32 = 11014;
const IP_DEST_UNREACHABLE: u32 = 11040;
const IP_TIME_EXCEEDED: u32 = 11041;
const IP_GENERAL_FAILURE: u32 = 11050;

/// Space the API needs after the reply and payload: an ICMP error message
/// (8 bytes) and an IO_STATUS_BLOCK (16 bytes on 64-bit Windows).
const REPLY_OVERHEAD: usize = 8 + 16;

/// A request that Windows is working on. Windows writes to it until it has
/// called `completed`, so it is only used through raw pointers and must not be
/// freed before that.
struct Request {
    seq: u16,
    completed: Option<Instant>,
    /// u64 elements give the buffer the alignment the reply structs need.
    reply: Vec<u64>,
    /// Kept alive for as long as the request.
    payload: Rc<[u8]>,
}

/// Not `Send`: Windows reports back to the thread that sent the request.
pub struct Backend {
    handle: HANDLE,
    target: SocketAddr,
    ttl: u8,
    payload: Rc<[u8]>,
    /// How long Windows should look out for a reply, in ms. It is not precise
    /// about this, so the timeout itself is up to the engine.
    patience: u32,
    /// Made by `Box::into_raw`.
    requests: Vec<*mut Request>,
}

impl Drop for Backend {
    fn drop(&mut self) {
        // Requests that are still open are leaked on purpose: Windows may yet
        // write to them. They are few and small, and only left after a stop.
        // SAFETY: `handle` is valid and closed only here.
        unsafe { IcmpCloseHandle(self.handle) };
    }
}

impl Backend {
    pub fn new(target: SocketAddr, config: &Config) -> io::Result<Self> {
        // SAFETY: no arguments; the result is checked.
        let handle = unsafe {
            match target {
                SocketAddr::V4(_) => IcmpCreateFile(),
                SocketAddr::V6(_) => Icmp6CreateFile(),
            }
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // A little longer than needed, so that it never gives up first.
        let patience = config.timeout + config.late_window + Duration::from_secs(1);
        Ok(Self {
            handle,
            target,
            ttl: config.ttl,
            payload: crate::payload(config).collect(),
            patience: patience.as_millis().try_into().unwrap_or(u32::MAX),
            requests: Vec::new(),
        })
    }

    /// Hand a request to Windows. Returns whether it was accepted.
    ///
    /// # Safety
    /// `request` must stay valid until `completed` was called for it, or until
    /// this returned an error.
    unsafe fn start(&self, request: *mut Request) -> Result<(), u32> {
        // SAFETY: the caller keeps `request` and its buffers valid. The other
        // arguments are copied during the call.
        let result = unsafe {
            let mut options: IP_OPTION_INFORMATION = zeroed();
            options.Ttl = self.ttl;
            let buffer = &mut (*request).reply;
            let (reply, reply_size) = (buffer.as_mut_ptr().cast(), buffer.len() as u32 * 8);
            // The same bytes that the request keeps alive.
            let payload = self.payload.as_ptr().cast();
            let payload_size = self.payload.len() as u16;
            match self.target {
                SocketAddr::V4(target) => IcmpSendEcho2(
                    self.handle,
                    null_mut(),
                    Some(completed),
                    request.cast(),
                    u32::from_ne_bytes(target.ip().octets()),
                    payload,
                    payload_size,
                    &options,
                    reply,
                    reply_size,
                    self.patience,
                ),
                SocketAddr::V6(target) => Icmp6SendEcho2(
                    self.handle,
                    null_mut(),
                    Some(completed),
                    request.cast(),
                    &sockaddr_v6(Ipv6Addr::UNSPECIFIED, 0),
                    &sockaddr_v6(*target.ip(), target.scope_id()),
                    payload,
                    payload_size,
                    &options,
                    reply,
                    reply_size,
                    self.patience,
                ),
            }
        };
        // SAFETY: reads thread-local state set by the call above.
        let error = unsafe { GetLastError() };
        if result == ERROR_IO_PENDING || error == ERROR_IO_PENDING {
            Ok(())
        } else {
            Err(error)
        }
    }

    /// Read the outcome of a completed request. `None` if there was no reply.
    fn read(&self, request: &mut Request) -> Option<Answer> {
        let buffer: *mut c_void = request.reply.as_mut_ptr().cast();
        let size = (request.reply.len() * 8) as u32;
        // SAFETY: the buffer is as large as stated and aligned for the reply
        // structs. A reply is only read if the call says that there is one.
        let (status, reply) = unsafe {
            match self.target {
                SocketAddr::V4(_) => {
                    if IcmpParseReplies(buffer, size) == 0 {
                        return failure(GetLastError(), None);
                    }
                    let reply = &*buffer.cast::<ICMP_ECHO_REPLY>();
                    let from = Ipv4Addr::from(reply.Address.to_ne_bytes()).into();
                    let (ttl, bytes) = (Some(reply.Options.Ttl), reply.DataSize.into());
                    (reply.Status, (from, ttl, bytes))
                }
                SocketAddr::V6(_) => {
                    if Icmp6ParseReplies(buffer, size) == 0 {
                        return failure(GetLastError(), None);
                    }
                    let reply = &*buffer.cast::<ICMPV6_ECHO_REPLY_LH>();
                    // The address words are in network byte order. Copy the
                    // array out because the struct is packed.
                    let words = { reply.Address.sin6_addr };
                    let from = Ipv6Addr::from(words.map(u16::from_be)).into();
                    // This API does not report the TTL or the reply size; echo
                    // replies mirror the request.
                    (reply.Status, (from, None, request.payload.len()))
                }
            }
        };
        let (from, ttl, bytes): (IpAddr, _, _) = reply;
        if status == IP_SUCCESS {
            Some(Answer::Reply { from, ttl, bytes })
        } else {
            failure(status, Some(from))
        }
    }
}

impl Transport for Backend {
    fn send(&mut self, seq: u16) -> io::Result<()> {
        let reply_size = match self.target {
            SocketAddr::V4(_) => size_of::<ICMP_ECHO_REPLY>(),
            SocketAddr::V6(_) => size_of::<ICMPV6_ECHO_REPLY_LH>(),
        };
        let size = reply_size + self.payload.len() + REPLY_OVERHEAD;
        let request = Box::into_raw(Box::new(Request {
            seq,
            completed: None,
            reply: vec![0; size.div_ceil(8)],
            payload: self.payload.clone(),
        }));
        // SAFETY: `request` is only freed below if Windows did not accept it,
        // and otherwise in `wait` once it is completed.
        match unsafe { self.start(request) } {
            Ok(()) => {
                self.requests.push(request);
                Ok(())
            }
            Err(code) => {
                // SAFETY: made by `Box::into_raw` above and not in use.
                drop(unsafe { Box::from_raw(request) });
                Err(error(code))
            }
        }
    }

    fn wait(&mut self, until: Instant) -> io::Result<(Instant, Vec<Arrival>)> {
        let left = until.saturating_duration_since(Instant::now());
        // Round up so a sub-millisecond remainder does not become a busy loop.
        let ms = left.as_micros().div_ceil(1000).min(u32::MAX.into()) as u32;
        // SAFETY: runs `completed` for requests that finished, which are valid.
        unsafe { SleepEx(ms, 1) };
        let at = Instant::now();
        // SAFETY: as above. Takes in what finished up to `at`.
        unsafe { SleepEx(0, 1) };

        let mut arrivals = Vec::new();
        for request in take(&mut self.requests) {
            // SAFETY: valid until freed here. `completed` only runs in
            // `SleepEx`, so nothing else accesses it now.
            let Some(completed) = (unsafe { (*request).completed }) else {
                self.requests.push(request);
                continue;
            };
            // SAFETY: made by `Box::into_raw`, and Windows is done with it.
            let mut request = unsafe { Box::from_raw(request) };
            if let Some(answer) = self.read(&mut request) {
                arrivals.push(Arrival {
                    seq: request.seq,
                    at: completed,
                    answer,
                });
            }
        }
        Ok((at, arrivals))
    }
}

/// Called by Windows when a request is finished, whatever the outcome.
unsafe extern "system" fn completed(context: *mut c_void, _: *mut IO_STATUS_BLOCK, _: u32) {
    // SAFETY: `context` is the request given to `start`, which is not freed
    // before this ran.
    unsafe { (*context.cast::<Request>()).completed = Some(Instant::now()) };
}

fn sockaddr_v6(ip: Ipv6Addr, scope_id: u32) -> SOCKADDR_IN6 {
    // SAFETY: all-zero is a valid SOCKADDR_IN6.
    let mut sa: SOCKADDR_IN6 = unsafe { zeroed() };
    sa.sin6_family = AF_INET6;
    sa.sin6_addr.u.Byte = ip.octets();
    sa.Anonymous.sin6_scope_id = scope_id;
    sa
}

/// Translate the status of a request without a proper reply. `None` if Windows
/// just gave up waiting.
fn failure(code: u32, from: Option<IpAddr>) -> Option<Answer> {
    match code {
        IP_REQ_TIMED_OUT => None,
        IP_TTL_EXPIRED_TRANSIT | IP_TTL_EXPIRED_REASSEM | IP_TIME_EXCEEDED => {
            Some(Answer::Rejected(Outcome::TtlExpired { from }))
        }
        _ => Some(match unreachable_reason(code) {
            Some(reason) => Answer::Rejected(Outcome::Unreachable {
                from,
                reason: reason.to_owned(),
            }),
            None => Answer::NotSent(error(code)),
        }),
    }
}

fn unreachable_reason(code: u32) -> Option<&'static str> {
    Some(match code {
        IP_DEST_NET_UNREACHABLE => "Network is unreachable",
        IP_DEST_HOST_UNREACHABLE => "Host is unreachable",
        IP_DEST_PROT_UNREACHABLE => "Protocol is unreachable or prohibited",
        IP_DEST_PORT_UNREACHABLE => "Port is unreachable",
        IP_DEST_UNREACHABLE => "Destination is unreachable",
        IP_PACKET_TOO_BIG => "Packet is too big",
        _ => return None,
    })
}

/// Describe why a request could not be sent.
fn error(code: u32) -> io::Error {
    match (unreachable_reason(code), code) {
        // The system has unrelated messages for these numbers.
        (Some(reason), _) => io::Error::other(reason),
        (None, IP_GENERAL_FAILURE) => io::Error::other("general failure (no route?)"),
        (None, _) => io::Error::from_raw_os_error(code as i32),
    }
}
