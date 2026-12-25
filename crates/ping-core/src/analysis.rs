//! What a log says about the connection.

use std::net::IpAddr;
use std::time::Duration;

use jiff::Timestamp;

use crate::record::{Entry, Probe, ProbeResult, Start};
use crate::{Config, Outcome, Stats};

/// The contents of a log file.
#[derive(Debug, Default)]
pub struct Log {
    pub runs: Vec<Run>,
    /// Lines that could not be read.
    pub unreadable: usize,
}

/// One run of pings against one host.
#[derive(Debug)]
pub struct Run {
    pub start: Start,
    /// In the order they were sent.
    pub probes: Vec<Probe>,
    /// Probes left out because the computer slept or was too busy.
    pub skipped: u64,
    pub clock_changes: usize,
    /// `None` if the log just breaks off, after a crash for example.
    pub ended: Option<Timestamp>,
}

/// Two or more probes in a row that were lost.
#[derive(Debug, PartialEq)]
pub struct Outage {
    /// When the first lost probe was sent.
    pub start: Timestamp,
    /// Until the next reply was asked for, or the last lost probe if there is
    /// none right after.
    pub duration: Duration,
    pub lost: usize,
}

impl Log {
    pub(crate) fn add(&mut self, entry: Entry, host: &str, address: IpAddr) {
        let entry = match entry {
            Entry::Start(start) => {
                self.runs.push(Run::new(start));
                return;
            }
            entry => entry,
        };
        let same = |run: &Run| run.start.host == host && run.start.address == address;
        if !self.runs.last().is_some_and(same) {
            // The beginning is missing, so assume the usual settings.
            let (Entry::Probe(Probe { time, .. })
            | Entry::Skipped { time, .. }
            | Entry::ClockChange { time, .. }
            | Entry::Stop { time, .. }) = entry
            else {
                return;
            };
            let config = Config::default();
            self.runs.push(Run::new(Start {
                time,
                host: host.to_owned(),
                address,
                interval: config.interval,
                timeout: config.timeout,
                settings: String::new(),
            }));
        }
        let Some(run) = self.runs.last_mut() else {
            return;
        };
        match entry {
            Entry::Probe(probe) => run.probes.push(probe),
            Entry::Skipped { probes, .. } => run.skipped += probes,
            Entry::ClockChange { .. } => run.clock_changes += 1,
            Entry::Stop { time, .. } => run.ended = Some(time),
            Entry::Start(_) => {}
        }
    }
}

impl Run {
    fn new(start: Start) -> Self {
        Self {
            start,
            probes: Vec::new(),
            skipped: 0,
            clock_changes: 0,
            ended: None,
        }
    }

    /// When the last thing in the log happened.
    pub fn end(&self) -> Timestamp {
        let last = self.probes.last().map(|p| p.time);
        self.ended.or(last).unwrap_or(self.start.time)
    }

    pub fn stats(&self) -> Stats {
        let mut stats = Stats::default();
        for probe in &self.probes {
            stats.add(&probe.result);
        }
        stats
    }

    /// Whether nothing is known about the time between two probes that follow
    /// each other, because the computer slept for example.
    pub fn is_gap(&self, earlier: &Probe, later: &Probe) -> bool {
        is_gap(
            self.start.interval,
            later.time.duration_since(earlier.time).as_secs_f64(),
        )
    }

    pub fn outages(&self) -> Vec<Outage> {
        let mut outages = Vec::new();
        let mut i = 0;
        while i < self.probes.len() {
            if !self.probes[i].result.is_lost() {
                i += 1;
                continue;
            }
            let first = i;
            let mut end = &self.probes[i];
            loop {
                i += 1;
                match self.probes.get(i) {
                    Some(next) if self.is_gap(end, next) => break,
                    Some(next) if next.result.is_lost() => end = next,
                    Some(next) => {
                        if next.result.rtt().is_some() {
                            end = next;
                        }
                        break;
                    }
                    None => break,
                }
            }
            let start = self.probes[first].time;
            if i - first > 1 {
                outages.push(Outage {
                    start,
                    duration: end.time.duration_since(start).unsigned_abs(),
                    lost: i - first,
                });
            }
        }
        outages
    }

    /// The latencies that the given percentages of the replies stayed below.
    /// Empty without replies.
    pub fn percentiles(&self, percentages: &[f64]) -> Vec<Duration> {
        let mut times: Vec<_> = self.probes.iter().filter_map(|p| p.result.rtt()).collect();
        if times.is_empty() {
            return Vec::new();
        }
        times.sort_unstable();
        let rank = |p: &f64| (times.len() as f64 * p / 100.0).ceil() as usize;
        percentages
            .iter()
            .map(|p| times[rank(p).clamp(1, times.len()) - 1])
            .collect()
    }
}

/// Whether `seconds` between two probes are far more than the interval.
pub fn is_gap(interval: Duration, seconds: f64) -> bool {
    seconds > interval.as_secs_f64() * 2.0 + 1.0
}

/// "3.2 s", "2 min 5 s" or "4 h 10 min"
pub fn format_span(d: Duration) -> String {
    match d.as_secs() {
        0..60 => format!("{:.1} s", d.as_secs_f64()),
        s @ 60..3600 => format!("{} min {} s", s / 60, s % 60),
        s => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

impl Stats {
    /// Add the final result of a probe.
    pub fn add(&mut self, result: &ProbeResult) {
        let lost = |stats: &mut Self, outcome| stats.record(&Ok(outcome));
        match result {
            ProbeResult::Reply {
                from,
                rtt,
                ttl,
                late,
            } => {
                if *late {
                    lost(self, Outcome::TimedOut);
                    self.record_late(*rtt);
                } else {
                    let (from, rtt, ttl) = (*from, *rtt, *ttl);
                    let bytes = 0;
                    self.record(&Ok(Outcome::Reply {
                        from,
                        rtt,
                        ttl,
                        bytes,
                    }));
                }
            }
            ProbeResult::Lost { .. } => lost(self, Outcome::TimedOut),
            ProbeResult::Unreachable { .. } | ProbeResult::TtlExpired { .. } => {
                lost(self, Outcome::TtlExpired { from: None });
            }
            ProbeResult::NotSent { .. } => self.not_sent += 1,
            ProbeResult::Unfinished => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

    fn time(secs: i64) -> Timestamp {
        Timestamp::from_second(secs).unwrap()
    }

    /// One character per second: a digit is a reply in that many ms.
    fn run(results: &str) -> Run {
        let mut log = Log::default();
        for (i, c) in results.chars().enumerate() {
            let result = match c {
                'x' => ProbeResult::Lost { certain: true },
                'u' => ProbeResult::Unreachable {
                    from: None,
                    reason: String::new(),
                },
                '!' => ProbeResult::NotSent {
                    reason: String::new(),
                },
                ' ' => continue,
                c => ProbeResult::Reply {
                    from: HOST,
                    rtt: Duration::from_millis(c.to_digit(10).unwrap().into()),
                    ttl: None,
                    late: c == '9',
                },
            };
            let (seq, time) = (i as u64 + 1, time(i as i64));
            log.add(
                Entry::Probe(Probe { seq, time, result }),
                "example.com",
                HOST,
            );
        }
        log.runs.remove(0)
    }

    fn outages(results: &str) -> Vec<(i64, u64, usize)> {
        let found = run(results).outages().into_iter();
        found
            .map(|o| (o.start.as_second(), o.duration.as_secs(), o.lost))
            .collect()
    }

    #[test]
    fn outages_last_until_the_next_reply() {
        assert_eq!(outages("111x1xux1"), [(5, 3, 3)]);
        // The end is not known, or this computer had a problem of its own.
        assert_eq!(outages("1xxx"), [(1, 2, 3)]);
        assert_eq!(outages("1xx!1"), [(1, 1, 2)]);
        assert_eq!(outages("1xx         xx1"), [(1, 1, 2), (12, 2, 2)]);
        assert_eq!(outages("11!!1"), []);
    }

    #[test]
    fn stats_are_the_same_as_while_running() {
        let stats = run("19xu!").stats();
        assert_eq!((stats.sent, stats.received, stats.late), (4, 1, 1));
        assert_eq!((stats.lost(), stats.rejected, stats.not_sent), (2, 1, 1));
    }

    #[test]
    fn percentiles_are_latencies_that_occurred() {
        let ms = |r: &str| -> Vec<_> {
            let found = run(r).percentiles(&[50.0, 95.0]);
            found.iter().map(Duration::as_millis).collect()
        };
        assert_eq!(ms("5x1234"), [3, 5]);
        assert_eq!(ms("7"), [7, 7]);
        assert_eq!(ms("xx"), []);
    }
}
