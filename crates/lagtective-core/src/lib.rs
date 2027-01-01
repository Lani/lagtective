//! Cross-platform ICMP echo without elevated privileges and without running
//! the system `ping` tool. Front ends (CLI, GUI) share everything in here.
//!
//! * Linux: ICMP datagram sockets (`SOCK_DGRAM` + `IPPROTO_ICMP`)
//! * Windows: the ICMP helper API in `iphlpapi.dll`

use std::fmt;
use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

mod analysis;
mod conditions;
mod engine;
mod input;
mod logfile;
mod path;
mod record;
mod stats;
mod verdict;
pub use analysis::{Comparison, Group, Log, Outage, Run, SharedOutage, format_span, is_gap};
pub use conditions::{Conditions, Link, watch_during};
pub use input::{common_hosts, parse_count, parse_seconds, parse_size, parse_ttl};
pub use logfile::{LogFile, read_entries, read_log};
pub use path::find_path;
pub use record::{Entry, Probe, ProbeResult, Recorder, Start};
pub use stats::Stats;
pub use verdict::{
    Conclusion, Finding, Judge, Kind, NOTICEABLE, Steadiness, Stretch, Sure, Verdict,
};

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod backend;
#[cfg(windows)]
#[path = "windows.rs"]
mod backend;
#[cfg(not(any(target_os = "linux", windows)))]
compile_error!("lagtective-core only supports Linux and Windows");

/// Largest payload both platforms accept over IPv4.
pub const MAX_PAYLOAD: usize = 65_500;

#[derive(Debug, Clone)]
pub struct Config {
    /// Number of probes to send, or `None` to run until stopped.
    pub count: Option<u64>,
    /// Time between the start of consecutive probes.
    pub interval: Duration,
    /// How long a reply may take to count as received.
    pub timeout: Duration,
    /// How long after the timeout a reply is still recognised as late. Without
    /// one by then, the probe is lost.
    pub late_window: Duration,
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
            late_window: Duration::from_secs(4),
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
    /// No reply within the timeout. [`Event::Late`] follows if one still comes.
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

/// What is pinged: a host, or a router on the way to one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// As the user gave it, or "hop 2" for a router. No host name has a space.
    pub host: String,
    pub address: IpAddr,
}

impl Target {
    pub fn new(host: &str, address: IpAddr) -> Self {
        let host = host.to_owned();
        Self { host, address }
    }

    /// The router that is `number` steps away.
    pub fn hop(number: u8, address: IpAddr) -> Self {
        Self::new(&format!("hop {number}"), address)
    }

    /// How many steps away it is, or `None` if it is not a router.
    pub fn hop_number(&self) -> Option<u8> {
        self.host.strip_prefix("hop ")?.parse().ok()
    }
}

/// "example.com (93.184.215.14)", or only the address if that was given.
impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.host.parse() == Ok(self.address) {
            write!(f, "{}", self.address)
        } else {
            write!(f, "{} ({})", self.host, self.address)
        }
    }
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

/// Progress reported by [`run`]. `seq` counts from 1 and does not wrap.
///
/// Every `Sent` is followed by one `Done`, unless the run is stopped first. A
/// `Done` with [`Outcome::TimedOut`] is followed by `Late` or `GaveUp`.
/// Probes overlap, so events of different probes can be interleaved.
#[derive(Debug)]
pub enum Event<'a> {
    /// A probe is about to be sent.
    Sent {
        seq: u64,
        at: Instant,
        time: SystemTime,
    },
    /// Sending fell behind, for example because the computer slept, and this
    /// many probes were left out before the next one.
    Skipped { probes: u64, time: SystemTime },
    /// The probe was answered, or not within the timeout. An error means that
    /// it could not be sent, so it says nothing about the network.
    Done {
        seq: u64,
        sent: SystemTime,
        result: &'a io::Result<Outcome>,
    },
    /// A reply to a probe that was reported as [`Outcome::TimedOut`] before.
    /// It was slow, not lost.
    Late {
        seq: u64,
        sent: SystemTime,
        from: IpAddr,
        ttl: Option<u8>,
        rtt: Duration,
    },
    /// No late reply came either: the probe is lost for good.
    GaveUp { seq: u64 },
}

/// Ping `target` until `config.count` is reached or `stop` becomes true,
/// reporting progress through `on_event`. Returns the final statistics.
///
/// Probes leave every `config.interval`, whether or not earlier ones were
/// answered. After the last one this waits for replies that are still due;
/// when stopped it returns at once, and probes without a result are left out
/// of the statistics. It blocks, so a GUI should use a worker thread.
pub fn run(
    target: SocketAddr,
    config: &Config,
    stop: &AtomicBool,
    on_event: impl FnMut(Event),
) -> io::Result<Stats> {
    if config.payload_size > MAX_PAYLOAD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("payload is limited to {MAX_PAYLOAD} bytes"),
        ));
    }
    let mut backend = backend::Backend::new(target, config)?;
    engine::run(&mut backend, config, stop, on_event)
}

/// Progress of one target, reported by [`run_many`].
#[derive(Debug)]
pub enum Step<'a> {
    Event(Event<'a>),
    /// The last step of the target. After an error the others carry on.
    Ended(io::Result<Stats>),
}

/// Ping several targets at the same moments, so that they can be compared.
/// Otherwise like [`run`]. `on_step` is told which target it is about, by
/// its position. It is never called twice at once, but holds up the others.
pub fn run_many(
    targets: &[SocketAddr],
    config: &Config,
    stop: &AtomicBool,
    on_step: impl FnMut(usize, Step) + Send,
) {
    let on_step = Mutex::new(on_step);
    let report = &|i: usize, step: Step| {
        on_step.lock().unwrap_or_else(PoisonError::into_inner)(i, step);
    };
    thread::scope(|scope| {
        for (i, &target) in targets.iter().enumerate() {
            scope.spawn(move || {
                let result = run(target, config, stop, |event| report(i, Step::Event(event)));
                report(i, Step::Ended(result));
            });
        }
    });
}

/// Payload to send: 0, 1, 2 and so on.
fn payload(config: &Config) -> impl Iterator<Item = u8> {
    (0..config.payload_size).map(|i| i as u8)
}

/// "No route to host (os error 113)" -> "No route to host"
fn strip_os_code(err: &io::Error) -> String {
    let text = err.to_string();
    match text.find(" (os error") {
        Some(end) => text[..end].to_owned(),
        None => text,
    }
}
