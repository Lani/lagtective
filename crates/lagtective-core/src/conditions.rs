//! What else can explain lag: how this computer is connected, and how much it
//! sends and receives itself. Read from the system, without any rights.

use std::fmt;
use std::net::IpAddr;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use jiff::Timestamp;

#[cfg(target_os = "linux")]
#[path = "conditions/linux.rs"]
mod system;
#[cfg(windows)]
#[path = "conditions/windows.rs"]
mod system;

/// Report at least this often, even without a change.
const REPORT: Duration = Duration::from_secs(60);

/// How the network card is connected that the pings leave by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Wifi {
        /// From 0 to 100.
        signal: Option<u8>,
    },
    Cable,
    /// Something in between, such as a VPN or a virtual computer. What is
    /// behind it is not known.
    Other,
}

impl fmt::Display for Link {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Wifi { signal: Some(n) } => write!(f, "Wi-Fi, {n} %"),
            Self::Wifi { signal: None } => f.write_str("Wi-Fi"),
            Self::Cable => f.write_str("Cable"),
            Self::Other => f.write_str("Virtual"),
        }
    }
}

/// The state of the connection of this computer. What is not known is `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Conditions {
    pub link: Option<Link>,
    /// The router that pings are handed to first.
    pub gateway: Option<IpAddr>,
    /// All traffic of the network card, in kbit/s.
    pub received: Option<u64>,
    pub sent: Option<u64>,
}

/// As in the log: `name=value` separated by "; ".
impl fmt::Display for Conditions {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut parts = Vec::new();
        match self.link {
            Some(Link::Wifi { signal }) => {
                parts.push("link=wifi".to_owned());
                parts.extend(signal.map(|n| format!("signal={n}")));
            }
            Some(Link::Cable) => parts.push("link=cable".to_owned()),
            Some(Link::Other) => parts.push("link=other".to_owned()),
            None => {}
        }
        parts.extend(self.gateway.map(|ip| format!("gateway={ip}")));
        parts.extend(self.received.map(|n| format!("received_kbps={n}")));
        parts.extend(self.sent.map(|n| format!("sent_kbps={n}")));
        f.write_str(&parts.join("; "))
    }
}

impl Conditions {
    /// What a log says, given the value of a name.
    pub(crate) fn read<'a>(value: impl Fn(&str) -> Option<&'a str>) -> Self {
        let number = |name| value(name)?.parse().ok();
        Self {
            link: match value("link") {
                Some("wifi") => Some(Link::Wifi {
                    signal: value("signal").and_then(|n| n.parse().ok()),
                }),
                Some("cable") => Some(Link::Cable),
                Some("other") => Some(Link::Other),
                _ => None,
            },
            gateway: value("gateway").and_then(|ip| ip.parse().ok()),
            received: number("received_kbps"),
            sent: number("sent_kbps"),
        }
    }

    /// Whether this is worth another line after `last`.
    fn differs(&self, last: &Self) -> bool {
        let signal = |c: &Self| match c.link {
            Some(Link::Wifi { signal }) => signal,
            _ => None,
        };
        let kind = |c: &Self| c.link.map(|link| std::mem::discriminant(&link));
        let traffic = |now: Option<u64>, then: Option<u64>| match (now, then) {
            (Some(now), Some(then)) => now.abs_diff(then) > (now.max(then) / 3).max(300),
            (now, then) => now.is_some() != then.is_some(),
        };
        kind(self) != kind(last)
            || self.gateway != last.gateway
            || match (signal(self), signal(last)) {
                (Some(now), Some(then)) => now.abs_diff(then) >= 5,
                (now, then) => now.is_some() != then.is_some(),
            }
            || traffic(self.received, last.received)
            || traffic(self.sent, last.sent)
    }
}

/// What the system says about the network card.
#[derive(Debug, Default)]
struct Card {
    /// Tells cards apart.
    id: u64,
    link: Option<Link>,
    gateway: Option<IpAddr>,
    /// Bytes received and sent since it was started.
    bytes: Option<(u64, u64)>,
}

/// Follows the state of the connection towards a host.
struct Watch {
    target: IpAddr,
    system: system::System,
    counted: Option<(Timestamp, Instant, u64, (u64, u64))>,
    reported: Option<(Instant, Conditions)>,
}

impl Watch {
    /// How often to look.
    const EVERY: Duration = Duration::from_secs(1);

    fn new(target: IpAddr) -> Self {
        Self {
            target,
            system: system::System::new(),
            counted: None,
            reported: None,
        }
    }

    /// To be called once per [`Self::EVERY`]. Returns what is new, and since when.
    fn look(&mut self) -> Option<(Timestamp, Conditions)> {
        let (time, now) = (Timestamp::now(), Instant::now());
        let card = self.system.look(self.target)?;
        let mut since = time;
        let mut conditions = Conditions {
            link: card.link,
            gateway: card.gateway,
            ..Conditions::default()
        };
        let before = self.counted.take();
        if let Some(bytes) = card.bytes {
            self.counted = Some((time, now, card.id, bytes));
            if let Some((start, then, id, before)) = before
                && id == card.id
                && let seconds = now.duration_since(then).as_secs_f64()
                && seconds > 0.1
                // It starts from 0 if the card was turned off.
                && let Some(received) = bytes.0.checked_sub(before.0)
                && let Some(sent) = bytes.1.checked_sub(before.1)
            {
                let rate = |bytes: u64| (bytes as f64 * 8.0 / 1000.0 / seconds).round() as u64;
                (conditions.received, conditions.sent) = (Some(rate(received)), Some(rate(sent)));
                since = start;
            }
        }
        let known = self.reported.as_ref().is_some_and(|(at, last)| {
            now.duration_since(*at) < REPORT && !conditions.differs(last)
        });
        if known {
            return None;
        }
        self.reported = Some((now, conditions.clone()));
        // As exact as in the file.
        let since = Timestamp::from_millisecond(since.as_millisecond()).unwrap_or(since);
        Some((since, conditions))
    }
}

/// Follow the connection towards `target` for as long as `work` takes, and hand
/// what is new to `report`.
pub fn watch_during<T>(
    target: IpAddr,
    report: impl Fn(Timestamp, Conditions) + Sync,
    work: impl FnOnce() -> T,
) -> T {
    let (over, wait) = mpsc::channel::<()>();
    let report = &report;
    thread::scope(|scope| {
        scope.spawn(move || {
            let mut watch = Watch::new(target);
            loop {
                if let Some((time, conditions)) = watch.look() {
                    report(time, conditions);
                }
                // Ends at once when the other half is gone.
                if wait.recv_timeout(Watch::EVERY) != Err(RecvTimeoutError::Timeout) {
                    break;
                }
            }
        });
        let result = work();
        drop(over);
        result
    })
}

/// Windows counts this way, and people know it from there.
fn signal_from_dbm(dbm: i32) -> Option<u8> {
    (-120..0)
        .contains(&dbm)
        .then(|| (2 * (dbm + 100)).clamp(0, 100) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_are_reported() {
        let state = |signal, received| Conditions {
            link: Some(Link::Wifi {
                signal: Some(signal),
            }),
            received: Some(received),
            sent: Some(10),
            ..Conditions::default()
        };
        let last = state(70, 10_000);
        assert!(!state(67, 12_000).differs(&last));
        assert!(state(60, 10_000).differs(&last));
        assert!(state(70, 20_000).differs(&last));
        assert!(state(70, 100).differs(&last));
        // A little more of next to nothing is still nothing.
        assert!(!state(70, 250).differs(&state(70, 10)));
        let cable = Conditions {
            link: Some(Link::Cable),
            ..last.clone()
        };
        assert!(cable.differs(&last));
    }

    #[test]
    fn signals_are_percentages() {
        let all = [-100, -65, -50, -30].map(|dbm| signal_from_dbm(dbm).unwrap());
        assert_eq!(all, [0, 70, 100, 100]);
        // Cards that do not know say 0, or something odd.
        assert_eq!(signal_from_dbm(0), None);
        assert_eq!(signal_from_dbm(-256), None);
    }

    /// Every computer that runs this has a card with a way to itself.
    #[test]
    fn the_system_can_be_read() {
        for address in ["127.0.0.1", "1.1.1.1", "2606:4700:4700::1111"] {
            let mut watch = Watch::new(address.parse().unwrap());
            let first = watch.look();
            // To see what it says, run it with --nocapture.
            println!("{address}: {first:?}");
            if let Some((_, conditions)) = first {
                assert_eq!(conditions.received, None);
                std::thread::sleep(Duration::from_millis(150));
                let second = watch.look();
                println!("{address}: {second:?}");
                assert!(second.is_none_or(|(_, c)| c.received.is_some()));
            }
        }
    }
}
