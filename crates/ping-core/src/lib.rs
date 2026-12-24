//! Cross-platform ICMP echo without elevated privileges and without running
//! the system `ping` tool. Front ends (CLI, GUI) share everything in here.
//!
//! * Linux: ICMP datagram sockets (`SOCK_DGRAM` + `IPPROTO_ICMP`)
//! * Windows: the ICMP helper API in `iphlpapi.dll`

use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

mod stats;
pub use stats::Stats;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod backend;
#[cfg(windows)]
#[path = "windows.rs"]
mod backend;
#[cfg(not(any(target_os = "linux", windows)))]
compile_error!("ping-core only supports Linux and Windows");

/// Largest payload both platforms accept over IPv4.
pub const MAX_PAYLOAD: usize = 65_500;

#[derive(Debug, Clone)]
pub struct Config {
    /// Number of probes to send, or `None` to run until stopped.
    pub count: Option<u64>,
    /// Time between the start of consecutive probes.
    pub interval: Duration,
    /// How long to wait for each reply.
    pub timeout: Duration,
    /// Payload bytes, excluding the 8-byte ICMP header.
    pub payload_size: usize,
    /// Outgoing TTL / hop limit.
    pub ttl: u8,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            count: None,
            interval: Duration::from_secs(1),
            timeout: Duration::from_secs(1),
            payload_size: 56,
            ttl: 64,
        }
    }
}

/// What happened to a single probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Reply {
        from: IpAddr,
        rtt: Duration,
        /// `None` when the OS does not report it (IPv6 on Windows).
        ttl: Option<u8>,
        bytes: usize,
    },
    TimedOut,
    /// A router or host reported that the probe could not be delivered.
    Unreachable {
        from: Option<IpAddr>,
        reason: String,
    },
    TtlExpired {
        from: Option<IpAddr>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Any,
    V4,
    V6,
}

/// Resolve a host name or IP literal to the first address of `family`.
pub fn resolve(host: &str, family: Family) -> io::Result<SocketAddr> {
    (host, 0)
        .to_socket_addrs()?
        .find(|a| match family {
            Family::Any => true,
            Family::V4 => a.is_ipv4(),
            Family::V6 => a.is_ipv6(),
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "no address of the requested IP version",
            )
        })
}

/// Sends probes to one target. Calls block, so a GUI should use a worker thread.
pub struct Pinger {
    backend: backend::Backend,
    payload: Vec<u8>,
    timeout: Duration,
}

impl Pinger {
    pub fn new(target: SocketAddr, config: &Config) -> io::Result<Self> {
        if config.payload_size > MAX_PAYLOAD {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("payload is limited to {MAX_PAYLOAD} bytes"),
            ));
        }
        Ok(Self {
            backend: backend::Backend::new(target, config.ttl)?,
            payload: (0..config.payload_size).map(|i| i as u8).collect(),
            timeout: config.timeout,
        })
    }

    /// Send one probe and wait for its outcome.
    pub fn ping(&mut self, seq: u16) -> io::Result<Outcome> {
        self.backend.ping(seq, &self.payload, self.timeout)
    }
}

/// Progress reported by [`run`]. `seq` counts from 1 and does not wrap.
#[derive(Debug)]
pub enum Event<'a> {
    /// A probe is about to be sent.
    Sent { seq: u64 },
    /// The probe was answered, or given up on.
    Done {
        seq: u64,
        result: &'a io::Result<Outcome>,
    },
}

/// Ping `target` until `config.count` is reached or `stop` becomes true,
/// reporting progress through `on_event`. Returns the final statistics.
pub fn run(
    target: SocketAddr,
    config: &Config,
    stop: &AtomicBool,
    mut on_event: impl FnMut(Event),
) -> io::Result<Stats> {
    let mut pinger = Pinger::new(target, config)?;
    let mut stats = Stats::default();
    let mut n = 0u64;

    while config.count.is_none_or(|c| n < c) && !stop.load(Ordering::Relaxed) {
        let started = Instant::now();
        n += 1;
        on_event(Event::Sent { seq: n });
        // The ICMP sequence field is 16 bits wide, so it wraps.
        let result = pinger.ping(n as u16);
        stats.record(&result);
        on_event(Event::Done {
            seq: n,
            result: &result,
        });

        if config.count != Some(n) {
            sleep_until(started + config.interval, stop);
        }
    }
    Ok(stats)
}

/// Sleep in short slices so that `stop` takes effect promptly.
fn sleep_until(deadline: Instant, stop: &AtomicBool) {
    while !stop.load(Ordering::Relaxed) {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        thread::sleep(left.min(Duration::from_millis(50)));
    }
}
