//! Linux backend: unprivileged ICMP datagram sockets.
//!
//! The kernel fills in the ICMP identifier and checksum, and only delivers
//! replies that belong to this socket. ICMP errors (TTL expired, unreachable)
//! arrive on the socket's error queue.

use std::io;
use std::mem::{size_of, size_of_val, zeroed};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

use libc::{c_int, c_void};

use crate::Outcome;

const HEADER_LEN: usize = 8;

pub struct Backend {
    socket: OwnedFd,
    target: SocketAddr,
    buf: Vec<u8>,
}

struct Received {
    len: usize,
    from: Option<IpAddr>,
    ttl: Option<u8>,
    error: Option<(libc::sock_extended_err, Option<IpAddr>)>,
}

impl Backend {
    pub fn new(target: SocketAddr, ttl: u8) -> io::Result<Self> {
        let (domain, protocol) = match target {
            SocketAddr::V4(_) => (libc::AF_INET, libc::IPPROTO_ICMP),
            SocketAddr::V6(_) => (libc::AF_INET6, libc::IPPROTO_ICMPV6),
        };
        let kind = libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
        // SAFETY: plain syscall; the result is checked before use.
        let fd = unsafe { libc::socket(domain, kind, protocol) };
        if fd < 0 {
            let err = io::Error::last_os_error();
            if matches!(err.raw_os_error(), Some(libc::EACCES | libc::EPERM)) {
                return Err(io::Error::new(
                    err.kind(),
                    "not allowed to open an ICMP socket; check that your group is \
                     in the range set by sysctl net.ipv4.ping_group_range",
                ));
            }
            return Err(err);
        }
        // SAFETY: `fd` is a valid descriptor that nothing else owns.
        let socket = unsafe { OwnedFd::from_raw_fd(fd) };

        let options = match target {
            SocketAddr::V4(_) => [
                (libc::IPPROTO_IP, libc::IP_TTL, ttl as c_int),
                (libc::IPPROTO_IP, libc::IP_RECVTTL, 1),
                (libc::IPPROTO_IP, libc::IP_RECVERR, 1),
            ],
            SocketAddr::V6(_) => [
                (libc::IPPROTO_IPV6, libc::IPV6_UNICAST_HOPS, ttl as c_int),
                (libc::IPPROTO_IPV6, libc::IPV6_RECVHOPLIMIT, 1),
                (libc::IPPROTO_IPV6, libc::IPV6_RECVERR, 1),
            ],
        };
        for (level, name, value) in options {
            // SAFETY: `value` outlives the call and its size is passed along.
            check(unsafe {
                libc::setsockopt(
                    socket.as_raw_fd(),
                    level,
                    name,
                    (&value as *const c_int).cast(),
                    size_of::<c_int>() as u32,
                ) as isize
            })?;
        }

        Ok(Self {
            socket,
            target,
            buf: vec![0; 65_536],
        })
    }

    pub fn ping(&mut self, seq: u16, payload: &[u8], timeout: Duration) -> io::Result<Outcome> {
        // Late ICMP errors from earlier probes would otherwise fail this send.
        while self.receive(libc::MSG_ERRQUEUE)?.is_some() {}

        let packet = echo_request(self.target.is_ipv6(), seq, payload);
        let started = Instant::now();
        self.send(&packet)?;
        let deadline = started + timeout;

        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(Outcome::TimedOut);
            }
            let revents = self.poll(left)?;
            let rtt = started.elapsed();

            if revents & libc::POLLERR != 0 {
                if let Some(r) = self.receive(libc::MSG_ERRQUEUE)? {
                    if let Some((err, offender)) = r.error {
                        // The queue returns the original request.
                        if parse_seq(&self.buf[..r.len]) == Some(seq) {
                            return self.error_outcome(err, offender);
                        }
                    }
                }
            }
            if revents & libc::POLLIN != 0 {
                if let Some(r) = self.receive(0)? {
                    if self.is_reply(&self.buf[..r.len], seq) {
                        return Ok(Outcome::Reply {
                            from: r.from.unwrap_or(self.target.ip()),
                            rtt,
                            ttl: r.ttl,
                            bytes: r.len - HEADER_LEN,
                        });
                    }
                }
            }
        }
    }

    fn send(&self, packet: &[u8]) -> io::Result<()> {
        // SAFETY: sockaddr_storage is valid when zeroed and large and aligned
        // enough for either address type; both buffers outlive the call.
        check(unsafe {
            let mut storage: libc::sockaddr_storage = zeroed();
            let len = match self.target {
                SocketAddr::V4(a) => {
                    let sa = &mut *(&mut storage as *mut _ as *mut libc::sockaddr_in);
                    sa.sin_family = libc::AF_INET as u16;
                    sa.sin_addr.s_addr = u32::from_ne_bytes(a.ip().octets());
                    size_of_val(sa)
                }
                SocketAddr::V6(a) => {
                    let sa = &mut *(&mut storage as *mut _ as *mut libc::sockaddr_in6);
                    sa.sin6_family = libc::AF_INET6 as u16;
                    sa.sin6_addr.s6_addr = a.ip().octets();
                    sa.sin6_scope_id = a.scope_id();
                    size_of_val(sa)
                }
            };
            libc::sendto(
                self.socket.as_raw_fd(),
                packet.as_ptr().cast(),
                packet.len(),
                0,
                (&storage as *const libc::sockaddr_storage).cast(),
                len as u32,
            )
        })
        .map(drop)
    }

    /// Wait for the socket; returns 0 on timeout or signal so the caller loops.
    fn poll(&self, timeout: Duration) -> io::Result<i16> {
        let mut fd = libc::pollfd {
            fd: self.socket.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // Round up so a sub-millisecond remainder does not become a busy loop.
        let ms = timeout.as_micros().div_ceil(1000).min(c_int::MAX as u128) as c_int;
        // SAFETY: `fd` is one valid pollfd.
        match check(unsafe { libc::poll(&mut fd, 1, ms) } as isize) {
            Ok(_) => Ok(fd.revents),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok(0),
            Err(e) => Err(e),
        }
    }

    /// Read one message into `self.buf`; `None` if nothing is queued.
    fn receive(&mut self, flags: c_int) -> io::Result<Option<Received>> {
        // u64 elements give the control buffer the alignment cmsghdr needs.
        let mut control = [0u64; 64];
        // SAFETY: all pointers in `msg` refer to live buffers with matching
        // lengths, and control messages are walked with the CMSG macros.
        unsafe {
            let mut from: libc::sockaddr_storage = zeroed();
            let mut iov = libc::iovec {
                iov_base: self.buf.as_mut_ptr().cast(),
                iov_len: self.buf.len(),
            };
            let mut msg: libc::msghdr = zeroed();
            msg.msg_name = (&mut from as *mut libc::sockaddr_storage).cast();
            msg.msg_namelen = size_of_val(&from) as _;
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            msg.msg_control = control.as_mut_ptr().cast();
            msg.msg_controllen = size_of_val(&control) as _;

            let len = match check(libc::recvmsg(self.socket.as_raw_fd(), &mut msg, flags)) {
                Ok(n) => n as usize,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) => return Err(e),
            };

            let mut received = Received {
                len,
                from: ip_from_sockaddr((&from as *const libc::sockaddr_storage).cast()),
                ttl: None,
                error: None,
            };
            let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
            while !cmsg.is_null() {
                let data: *const c_void = libc::CMSG_DATA(cmsg).cast();
                match ((*cmsg).cmsg_level, (*cmsg).cmsg_type) {
                    (libc::IPPROTO_IP, libc::IP_TTL)
                    | (libc::IPPROTO_IPV6, libc::IPV6_HOPLIMIT) => {
                        received.ttl = u8::try_from(data.cast::<c_int>().read_unaligned()).ok();
                    }
                    (libc::IPPROTO_IP, libc::IP_RECVERR)
                    | (libc::IPPROTO_IPV6, libc::IPV6_RECVERR) => {
                        let err = data.cast::<libc::sock_extended_err>();
                        // The offender's sockaddr directly follows the error.
                        let offender = ip_from_sockaddr(err.add(1).cast());
                        received.error = Some((err.read_unaligned(), offender));
                    }
                    _ => {}
                }
                cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
            }
            Ok(Some(received))
        }
    }

    fn is_reply(&self, packet: &[u8], seq: u16) -> bool {
        let reply_type = if self.target.is_ipv6() { 129 } else { 0 };
        packet.first() == Some(&reply_type) && parse_seq(packet) == Some(seq)
    }

    fn error_outcome(
        &self,
        err: libc::sock_extended_err,
        from: Option<IpAddr>,
    ) -> io::Result<Outcome> {
        let os_error = io::Error::from_raw_os_error(err.ee_errno as i32);
        let expired_type = match err.ee_origin {
            libc::SO_EE_ORIGIN_ICMP => 11,
            libc::SO_EE_ORIGIN_ICMP6 => 3,
            // Generated locally, for example when the packet exceeds the MTU.
            _ => return Err(os_error),
        };
        Ok(if err.ee_type == expired_type {
            Outcome::TtlExpired { from }
        } else {
            Outcome::Unreachable {
                from,
                reason: strip_os_code(&os_error),
            }
        })
    }
}

fn echo_request(v6: bool, seq: u16, payload: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(HEADER_LEN + payload.len());
    // Type, code, then checksum and identifier, which the kernel fills in.
    packet.extend([if v6 { 128 } else { 8 }, 0, 0, 0, 0, 0]);
    packet.extend(seq.to_be_bytes());
    packet.extend(payload);
    packet
}

fn parse_seq(packet: &[u8]) -> Option<u16> {
    let header = packet.get(..HEADER_LEN)?;
    Some(u16::from_be_bytes([header[6], header[7]]))
}

/// "No route to host (os error 113)" -> "No route to host"
fn strip_os_code(err: &io::Error) -> String {
    let text = err.to_string();
    match text.find(" (os error") {
        Some(end) => text[..end].to_owned(),
        None => text,
    }
}

/// # Safety
/// `sa` must point to a sockaddr whose family field matches its real type.
unsafe fn ip_from_sockaddr(sa: *const libc::sockaddr) -> Option<IpAddr> {
    let family = std::ptr::addr_of!((*sa).sa_family).read_unaligned();
    match family as c_int {
        libc::AF_INET => {
            let sa = sa.cast::<libc::sockaddr_in>().read_unaligned();
            Some(Ipv4Addr::from(sa.sin_addr.s_addr.to_ne_bytes()).into())
        }
        libc::AF_INET6 => {
            let sa = sa.cast::<libc::sockaddr_in6>().read_unaligned();
            Some(Ipv6Addr::from(sa.sin6_addr.s6_addr).into())
        }
        _ => None,
    }
}

fn check(result: isize) -> io::Result<isize> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echo_request_layout() {
        let p = echo_request(false, 0x1234, &[9, 8]);
        assert_eq!(p, [8, 0, 0, 0, 0, 0, 0x12, 0x34, 9, 8]);
        assert_eq!(echo_request(true, 1, &[])[0], 128);
        assert_eq!(parse_seq(&p), Some(0x1234));
        assert_eq!(parse_seq(&p[..7]), None);
    }
}
