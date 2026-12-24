//! Windows backend: the ICMP helper API in `iphlpapi.dll`.
//!
//! Windows builds the ICMP header and matches replies to requests itself, so
//! the sequence number is not used here.

use std::io;
use std::mem::{size_of, zeroed};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{GetLastError, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    ICMP_ECHO_REPLY, ICMPV6_ECHO_REPLY_LH, IP_OPTION_INFORMATION, Icmp6CreateFile, Icmp6SendEcho2,
    IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho2,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET6, SOCKADDR_IN6};

use crate::Outcome;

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

pub struct Backend {
    handle: HANDLE,
    target: SocketAddr,
    ttl: u8,
}

// SAFETY: the handle is not tied to the thread that created it.
unsafe impl Send for Backend {}

impl Drop for Backend {
    fn drop(&mut self) {
        // SAFETY: `handle` is valid and closed only here.
        unsafe { IcmpCloseHandle(self.handle) };
    }
}

impl Backend {
    pub fn new(target: SocketAddr, ttl: u8) -> io::Result<Self> {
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
        Ok(Self {
            handle,
            target,
            ttl,
        })
    }

    pub fn ping(&mut self, _seq: u16, payload: &[u8], timeout: Duration) -> io::Result<Outcome> {
        let timeout = timeout.as_millis().clamp(1, u32::MAX as u128) as u32;
        match self.target {
            SocketAddr::V4(a) => self.ping_v4(*a.ip(), payload, timeout),
            SocketAddr::V6(a) => self.ping_v6(a, payload, timeout),
        }
    }

    fn options(&self) -> IP_OPTION_INFORMATION {
        // SAFETY: all-zero is a valid value (no flags, no option data).
        let mut options: IP_OPTION_INFORMATION = unsafe { zeroed() };
        options.Ttl = self.ttl;
        options
    }

    fn ping_v4(&self, target: Ipv4Addr, payload: &[u8], timeout: u32) -> io::Result<Outcome> {
        let options = self.options();
        let mut reply = reply_buffer(size_of::<ICMP_ECHO_REPLY>() + payload.len());
        let started = Instant::now();
        // SAFETY: every pointer refers to a live buffer of the size given.
        // Without an event or callback the call blocks until it completes.
        let replies = unsafe {
            IcmpSendEcho2(
                self.handle,
                null_mut(),
                None,
                null(),
                u32::from_ne_bytes(target.octets()),
                payload.as_ptr().cast(),
                payload.len() as u16,
                &options,
                reply.as_mut_ptr().cast(),
                size_of_val(&reply[..]) as u32,
                timeout,
            )
        };
        let rtt = started.elapsed();
        if replies == 0 {
            // SAFETY: reads thread-local state set by the call above.
            return failure(unsafe { GetLastError() }, None);
        }
        // SAFETY: the call reported at least one reply, which is stored at the
        // start of the buffer; the buffer is aligned for it.
        let reply = unsafe { &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>() };
        let from = Ipv4Addr::from(reply.Address.to_ne_bytes()).into();
        if reply.Status != IP_SUCCESS {
            return failure(reply.Status, Some(from));
        }
        Ok(Outcome::Reply {
            from,
            rtt,
            ttl: Some(reply.Options.Ttl),
            bytes: reply.DataSize as usize,
        })
    }

    fn ping_v6(&self, target: SocketAddrV6, payload: &[u8], timeout: u32) -> io::Result<Outcome> {
        let options = self.options();
        let source = sockaddr_v6(Ipv6Addr::UNSPECIFIED, 0);
        let destination = sockaddr_v6(*target.ip(), target.scope_id());
        let mut reply = reply_buffer(size_of::<ICMPV6_ECHO_REPLY_LH>() + payload.len());
        let started = Instant::now();
        // SAFETY: as in `ping_v4`.
        let replies = unsafe {
            Icmp6SendEcho2(
                self.handle,
                null_mut(),
                None,
                null(),
                &source,
                &destination,
                payload.as_ptr().cast(),
                payload.len() as u16,
                &options,
                reply.as_mut_ptr().cast(),
                size_of_val(&reply[..]) as u32,
                timeout,
            )
        };
        let rtt = started.elapsed();
        if replies == 0 {
            // SAFETY: reads thread-local state set by the call above.
            return failure(unsafe { GetLastError() }, None);
        }
        // SAFETY: as in `ping_v4`.
        let reply = unsafe { &*reply.as_ptr().cast::<ICMPV6_ECHO_REPLY_LH>() };
        // The address words are in network byte order. Copy the array out
        // because the struct is packed.
        let words = { reply.Address.sin6_addr };
        let from: IpAddr = Ipv6Addr::from(words.map(u16::from_be)).into();
        if reply.Status != IP_SUCCESS {
            return failure(reply.Status, Some(from));
        }
        Ok(Outcome::Reply {
            from,
            rtt,
            ttl: None,
            // This API does not report the reply size; echo replies mirror
            // the request.
            bytes: payload.len(),
        })
    }
}

/// u64 elements give the buffer the alignment the reply structs need.
fn reply_buffer(len: usize) -> Vec<u64> {
    vec![0; (len + REPLY_OVERHEAD).div_ceil(8)]
}

fn sockaddr_v6(ip: Ipv6Addr, scope_id: u32) -> SOCKADDR_IN6 {
    // SAFETY: all-zero is a valid SOCKADDR_IN6.
    let mut sa: SOCKADDR_IN6 = unsafe { zeroed() };
    sa.sin6_family = AF_INET6;
    sa.sin6_addr.u.Byte = ip.octets();
    sa.Anonymous.sin6_scope_id = scope_id;
    sa
}

/// Translate a status or last-error code into an outcome.
fn failure(code: u32, from: Option<IpAddr>) -> io::Result<Outcome> {
    let reason = match code {
        IP_REQ_TIMED_OUT => return Ok(Outcome::TimedOut),
        IP_TTL_EXPIRED_TRANSIT | IP_TTL_EXPIRED_REASSEM | IP_TIME_EXCEEDED => {
            return Ok(Outcome::TtlExpired { from });
        }
        IP_DEST_NET_UNREACHABLE => "Network is unreachable",
        IP_DEST_HOST_UNREACHABLE => "Host is unreachable",
        IP_DEST_PROT_UNREACHABLE => "Protocol is unreachable or prohibited",
        IP_DEST_PORT_UNREACHABLE => "Port is unreachable",
        IP_DEST_UNREACHABLE => "Destination is unreachable",
        IP_PACKET_TOO_BIG => "Packet is too big",
        IP_GENERAL_FAILURE => return Err(io::Error::other("general failure (no route?)")),
        _ => return Err(io::Error::from_raw_os_error(code as i32)),
    };
    Ok(Outcome::Unreachable {
        from,
        reason: reason.to_owned(),
    })
}
