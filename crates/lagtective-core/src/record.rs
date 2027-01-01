//! What goes into a log: one entry per probe with its final result, and
//! entries for whatever explains the rest, such as gaps.

use std::collections::BTreeMap;
use std::io;
use std::net::IpAddr;
use std::time::{Duration, Instant, SystemTime};

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::conditions::Conditions;
use crate::{Config, Event, Outcome, Stats, Target};

/// How much the clock may differ from the time that passed. Clocks are
/// corrected in small steps all the time.
const CLOCK_TOLERANCE: f64 = 1.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    Start(Start),
    Probe(Probe),
    /// This many probes were left out, for example because the computer slept.
    Skipped {
        time: Timestamp,
        probes: u64,
    },
    /// The clock moved by this many seconds more than the time that passed:
    /// it was set, or the computer slept.
    ClockChange {
        time: Timestamp,
        seconds: f64,
    },
    /// The user felt lag at this moment.
    Mark {
        time: Timestamp,
    },
    /// What the connection of this computer was like from this moment on.
    Conditions {
        time: Timestamp,
        conditions: Conditions,
    },
    Stop {
        time: Timestamp,
        summary: String,
    },
}

impl Entry {
    pub fn time(&self) -> Timestamp {
        match self {
            Self::Start(start) => start.time,
            Self::Probe(probe) => probe.time,
            Self::Skipped { time, .. }
            | Self::ClockChange { time, .. }
            | Self::Mark { time }
            | Self::Conditions { time, .. }
            | Self::Stop { time, .. } => *time,
        }
    }
}

/// The beginning of a run, and how it was set up.
#[derive(Debug, Clone, PartialEq)]
pub struct Start {
    pub time: Timestamp,
    pub target: Target,
    pub interval: Duration,
    pub timeout: Duration,
    /// All settings, as `name=value` separated by "; ".
    pub settings: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Probe {
    pub seq: u64,
    /// When it was sent.
    pub time: Timestamp,
    pub result: ProbeResult,
}

/// The final result of a probe.
#[derive(Debug, Clone, PartialEq)]
pub enum ProbeResult {
    Reply {
        from: IpAddr,
        rtt: Duration,
        ttl: Option<u8>,
        /// It came after the timeout.
        late: bool,
    },
    Lost {
        /// False if the run ended while a late reply could still come.
        certain: bool,
    },
    Unreachable {
        from: Option<IpAddr>,
        reason: String,
    },
    TtlExpired {
        from: Option<IpAddr>,
    },
    NotSent {
        reason: String,
    },
    /// The run ended before the timeout.
    Unfinished,
}

impl ProbeResult {
    /// Whether the network lost the probe.
    pub fn is_lost(&self) -> bool {
        matches!(
            self,
            Self::Lost { .. } | Self::Unreachable { .. } | Self::TtlExpired { .. }
        )
    }

    pub fn rtt(&self) -> Option<Duration> {
        match self {
            Self::Reply { rtt, .. } => Some(*rtt),
            _ => None,
        }
    }
}

impl From<&io::Result<Outcome>> for ProbeResult {
    fn from(result: &io::Result<Outcome>) -> Self {
        match result {
            Ok(Outcome::Reply { from, rtt, ttl, .. }) => Self::Reply {
                from: *from,
                rtt: *rtt,
                ttl: *ttl,
                late: false,
            },
            Ok(Outcome::TimedOut) => Self::Lost { certain: false },
            Ok(Outcome::Unreachable { from, reason }) => Self::Unreachable {
                from: *from,
                reason: reason.clone(),
            },
            Ok(Outcome::TtlExpired { from }) => Self::TtlExpired { from: *from },
            Err(e) => Self::NotSent {
                reason: crate::strip_os_code(e),
            },
        }
    }
}

/// Turns the events of one run into log entries.
///
/// Entries come out in the order the probes were sent, and only once their
/// result is final. Behind a lost probe they are held back until its late
/// window is over.
pub struct Recorder {
    /// By the number of the probe they are about or come before, and then in
    /// the order of [`Place`]. The flag tells if the entry is final.
    held: BTreeMap<(u64, Place), (Entry, bool)>,
    last_seq: u64,
    clock: Option<(Instant, SystemTime)>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Skipped,
    ClockChange,
    Probe,
}

impl Recorder {
    /// Call this right before [`crate::run`]. The entry is the first of the log.
    pub fn start(target: &Target, config: &Config) -> (Self, Entry) {
        let time = Timestamp::now();
        let zone = TimeZone::system();
        let settings = [
            (
                "tool",
                concat!("lagtective ", env!("CARGO_PKG_VERSION")).into(),
            ),
            ("os", std::env::consts::OS.into()),
            ("interval_ms", millis(config.interval)),
            ("timeout_ms", millis(config.timeout)),
            ("late_window_ms", millis(config.late_window)),
            ("size", config.payload_size.to_string()),
            ("ttl", config.ttl.to_string()),
            ("time_zone", zone.iana_name().unwrap_or("unknown").into()),
            (
                "utc_offset",
                time.to_zoned_datetime(zone.clone())
                    .strftime("%:z")
                    .to_string(),
            ),
        ];
        let start = Start {
            time,
            target: target.clone(),
            interval: config.interval,
            timeout: config.timeout,
            settings: join(&settings),
        };
        let recorder = Self {
            held: BTreeMap::new(),
            last_seq: 0,
            clock: None,
        };
        (recorder, Entry::Start(start))
    }

    /// Take in an event. Returns the entries that became final.
    pub fn event(&mut self, event: &Event) -> Vec<Entry> {
        match event {
            Event::Sent { seq, at, time } => {
                self.last_seq = *seq;
                if let Some(seconds) = self.clock_change(*at, *time) {
                    let time = timestamp(*time);
                    let entry = Entry::ClockChange { time, seconds };
                    self.held.insert((*seq, Place::ClockChange), (entry, true));
                }
                let probe = Probe {
                    seq: *seq,
                    time: timestamp(*time),
                    result: ProbeResult::Unfinished,
                };
                self.held
                    .insert((*seq, Place::Probe), (Entry::Probe(probe), false));
            }
            Event::Skipped { probes, time } => {
                let entry = Entry::Skipped {
                    time: timestamp(*time),
                    probes: *probes,
                };
                let key = (self.last_seq + 1, Place::Skipped);
                self.held.insert(key, (entry, true));
            }
            Event::Done { seq, result, .. } => {
                let result = ProbeResult::from(*result);
                let is_final = !matches!(result, ProbeResult::Lost { .. });
                self.set(*seq, result, is_final);
            }
            Event::Late {
                seq,
                from,
                ttl,
                rtt,
                ..
            } => {
                let reply = ProbeResult::Reply {
                    from: *from,
                    rtt: *rtt,
                    ttl: *ttl,
                    late: true,
                };
                self.set(*seq, reply, true);
            }
            Event::GaveUp { seq } => self.set(*seq, ProbeResult::Lost { certain: true }, true),
        }
        let mut entries = Vec::new();
        while let Some(first) = self.held.first_entry()
            && first.get().1
        {
            entries.push(first.remove().0);
        }
        entries
    }

    /// The remaining entries, after the run has ended.
    pub fn finish(self, stats: &Stats, reason: &str) -> Vec<Entry> {
        let summary = [
            ("reason", reason.to_owned()),
            ("sent", stats.sent.to_string()),
            ("received", stats.received.to_string()),
            ("late", stats.late.to_string()),
            ("lost", stats.lost().to_string()),
            ("loss_percent", format!("{:.2}", stats.loss_percent())),
            ("not_sent", stats.not_sent.to_string()),
        ];
        let stop = Entry::Stop {
            time: Timestamp::now(),
            summary: join(&summary),
        };
        let held = self.held.into_values().map(|(entry, _)| entry);
        held.chain([stop]).collect()
    }

    fn set(&mut self, seq: u64, result: ProbeResult, is_final: bool) {
        if let Some((Entry::Probe(probe), done)) = self.held.get_mut(&(seq, Place::Probe)) {
            probe.result = result;
            *done = is_final;
        }
    }

    /// Compare the clock with the time that passed since the last probe.
    fn clock_change(&mut self, at: Instant, time: SystemTime) -> Option<f64> {
        let (last_at, last_time) = self.clock.replace((at, time))?;
        let passed = at.saturating_duration_since(last_at).as_secs_f64();
        let shown = match time.duration_since(last_time) {
            Ok(d) => d.as_secs_f64(),
            Err(e) => -e.duration().as_secs_f64(),
        };
        let change = shown - passed;
        (change.abs() > CLOCK_TOLERANCE).then_some(change)
    }
}

fn millis(d: Duration) -> String {
    (d.as_secs_f64() * 1000.0).to_string()
}

fn join(pairs: &[(&str, String)]) -> String {
    let pairs: Vec<_> = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect();
    pairs.join("; ")
}

/// To whole milliseconds, which is what a log holds.
fn timestamp(time: SystemTime) -> Timestamp {
    Timestamp::try_from(time)
        .and_then(|t| Timestamp::from_millisecond(t.as_millisecond()))
        .unwrap_or(Timestamp::UNIX_EPOCH)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

    struct Run {
        recorder: Recorder,
        start: Instant,
    }

    impl Run {
        fn new() -> Self {
            Self {
                recorder: Recorder::start(&Target::new("example.com", HOST), &Config::default()).0,
                start: Instant::now(),
            }
        }

        /// Send a probe, with the time passed and the time on the clock.
        fn sent(&mut self, seq: u64, passed: u64, clock: u64) -> Vec<Entry> {
            self.recorder.event(&Event::Sent {
                seq,
                at: self.start + Duration::from_secs(passed),
                time: time(clock),
            })
        }

        fn done(&mut self, seq: u64, outcome: Outcome) -> Vec<Entry> {
            self.recorder.event(&Event::Done {
                seq,
                sent: time(0),
                result: &Ok(outcome),
            })
        }
    }

    fn time(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn reply() -> Outcome {
        Outcome::Reply {
            from: HOST,
            rtt: Duration::from_millis(8),
            ttl: Some(60),
            bytes: 56,
        }
    }

    fn numbers(entries: &[Entry]) -> Vec<u64> {
        let number = |e: &Entry| match e {
            Entry::Probe(p) => p.seq,
            _ => 0,
        };
        entries.iter().map(number).collect()
    }

    #[test]
    fn entries_wait_for_late_replies_and_stay_in_order() {
        let mut run = Run::new();
        for seq in 1..=3 {
            assert_eq!(run.sent(seq, seq, seq), []);
        }
        assert_eq!(run.done(1, Outcome::TimedOut), []);
        assert_eq!(run.done(2, reply()), []);
        let late = Event::Late {
            seq: 1,
            sent: time(1),
            from: HOST,
            ttl: Some(60),
            rtt: Duration::from_millis(1200),
        };
        let entries = run.recorder.event(&late);
        assert_eq!(numbers(&entries), [1, 2]);
        let Entry::Probe(first) = &entries[0] else {
            panic!()
        };
        assert!(matches!(
            first.result,
            ProbeResult::Reply { late: true, .. }
        ));

        assert_eq!(run.done(3, Outcome::TimedOut), []);
        let entries = run.recorder.event(&Event::GaveUp { seq: 3 });
        assert_eq!(numbers(&entries), [3]);
    }

    #[test]
    fn a_stop_leaves_nothing_out() {
        let mut run = Run::new();
        run.sent(1, 0, 0);
        run.done(1, Outcome::TimedOut);
        run.sent(2, 1, 1);
        let entries = run.recorder.finish(&Stats::default(), "stopped");
        let results: Vec<_> = entries
            .iter()
            .filter_map(|e| match e {
                Entry::Probe(p) => Some(&p.result),
                _ => None,
            })
            .collect();
        let lost = ProbeResult::Lost { certain: false };
        assert_eq!(results, [&lost, &ProbeResult::Unfinished]);
        assert!(matches!(entries.last(), Some(Entry::Stop { .. })));
    }

    #[test]
    fn sleep_and_clock_changes_are_marked() {
        let mut run = Run::new();
        run.sent(1, 0, 100);
        run.done(1, reply());
        // Linux: the time asleep only shows on the clock.
        let entries = run.sent(2, 1, 3701);
        assert_eq!(
            entries[0],
            Entry::ClockChange {
                time: timestamp(time(3701)),
                seconds: 3600.0
            }
        );
        assert_eq!(numbers(&run.done(2, reply())), [2]);
        // Windows: it counts as time that passed, so probes are skipped.
        let entries = run.recorder.event(&Event::Skipped {
            probes: 59,
            time: time(3761),
        });
        assert!(matches!(entries[0], Entry::Skipped { probes: 59, .. }));
        assert_eq!(run.sent(3, 61, 3761), []);
    }
}
