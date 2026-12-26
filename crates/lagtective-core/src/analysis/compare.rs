//! Compares targets that were pinged at the same time, to tell where along
//! the way a connection failed.

use std::ops::Range;
use std::time::Duration;

use jiff::Timestamp;

use super::{Log, Outage, Run};
use crate::Target;

/// Runs that overlap in time: first the routers by distance, then the hosts.
#[derive(Debug)]
pub struct Group<'a> {
    pub runs: Vec<&'a Run>,
}

/// What a group shows about the connection.
#[derive(Debug, Default)]
pub struct Comparison<'a> {
    /// While these lasted, none of the hosts answered.
    pub shared: Vec<SharedOutage<'a>>,
    /// Outages of a host while another one still answered. The connection
    /// itself worked.
    pub partial: Vec<(&'a Target, Outage)>,
    /// Targets that never answered. They may ignore pings, so they are left
    /// out, unless no host answered at all.
    pub silent: Vec<&'a Target>,
    /// Routers that also lost many pings while the hosts answered, so their
    /// losses are not used to find a fault.
    pub unreliable: Vec<&'a Target>,
}

/// An outage of all hosts. The fault is somewhere between `after` and `before`.
#[derive(Debug)]
pub struct SharedOutage<'a> {
    pub start: Timestamp,
    pub duration: Duration,
    /// The furthest router that still answered.
    pub after: Option<&'a Target>,
    /// The nearest router behind it that did not.
    pub before: Option<&'a Target>,
}

impl SharedOutage<'_> {
    /// Where the fault was, such as "between hop 1 and hop 2". `None` if that
    /// is unclear.
    pub fn place(&self, name: impl Fn(&Target) -> String) -> Option<String> {
        Some(match (self.after.map(&name), self.before.map(&name)) {
            (None, None) => return None,
            (None, Some(before)) => format!("between this computer and {before}"),
            (Some(after), None) => format!("beyond {after}"),
            (Some(after), Some(before)) => format!("between {after} and {before}"),
        })
    }
}

/// A stretch of time in milliseconds.
#[derive(Clone, Copy)]
struct Window {
    start: i64,
    end: i64,
    /// When the last lost probe was sent.
    last_lost: i64,
}

impl Log {
    /// The runs, with those that were made at the same time together.
    pub fn groups(&self) -> Vec<Group<'_>> {
        let mut runs: Vec<_> = self.runs.iter().collect();
        runs.sort_by_key(|run| run.start.time);
        let mut groups: Vec<Group> = Vec::new();
        for run in runs {
            match groups.last_mut() {
                Some(group) if run.start.time <= group.end() => group.runs.push(run),
                _ => groups.push(Group { runs: vec![run] }),
            }
        }
        for group in &mut groups {
            group.runs.sort_by_key(|run| {
                let hop = run.start.target.hop_number();
                (hop.is_none(), hop)
            });
        }
        groups
    }
}

impl<'a> Group<'a> {
    pub fn start(&self) -> Timestamp {
        let starts = self.runs.iter().map(|run| run.start.time);
        starts.min().unwrap_or(Timestamp::UNIX_EPOCH)
    }

    pub fn end(&self) -> Timestamp {
        let ends = self.runs.iter().map(|run| run.end());
        ends.max().unwrap_or(Timestamp::UNIX_EPOCH)
    }

    pub fn compare(&self) -> Comparison<'a> {
        let answers = |run: &&Run| run.probes.iter().any(|p| p.result.rtt().is_some());
        let (mut hops, mut hosts): (Vec<&Run>, Vec<&Run>) = self
            .runs
            .iter()
            .partition(|run| run.start.target.hop_number().is_some());
        let silent = self.runs.iter().filter(|run| !answers(run));
        let mut result = Comparison {
            silent: silent.map(|run| &run.start.target).collect(),
            ..Comparison::default()
        };
        hops.retain(answers);
        if hosts.iter().any(answers) {
            hosts.retain(answers);
        }

        let outages: Vec<_> = hosts.iter().map(|run| run.outages()).collect();
        let windows = outages.iter().map(|o| o.iter().map(window).collect());
        let shared = windows.reduce(|a: Vec<_>, b| overlaps(&a, &b));
        let mut shared = shared.unwrap_or_default();
        // The hosts are not pinged at exactly the same moment, so outages that
        // follow each other can seem to overlap a little.
        let interval = hosts.iter().map(|run| run.start.interval).min();
        let shortest = interval.unwrap_or_default().as_millis() as i64 / 2;
        shared.retain(|w| w.end - w.start >= shortest.max(1));

        hops.retain(|run| {
            let reliable = is_reliable(run, &shared);
            if !reliable {
                result.unreliable.push(&run.start.target);
            }
            reliable
        });
        for window in &shared {
            let (mut after, mut before) = (None, None);
            for run in &hops {
                match answered_during(run, window) {
                    // Whatever a nearer router did, pings got past it.
                    Some(true) => (after, before) = (Some(&run.start.target), None),
                    Some(false) => before = before.or(Some(&run.start.target)),
                    None => {}
                }
            }
            result.shared.push(SharedOutage {
                start: Timestamp::from_millisecond(window.start).unwrap_or_default(),
                duration: Duration::from_millis((window.end - window.start) as u64),
                after,
                before,
            });
        }
        for (run, outages) in hosts.iter().zip(outages) {
            for outage in outages {
                let own = window(&outage);
                let common = overlaps(&[own], &shared);
                let common: i64 = common.iter().map(|w| w.end - w.start).sum();
                if common * 2 < own.end - own.start {
                    result.partial.push((&run.start.target, outage));
                }
            }
        }
        result.partial.sort_by_key(|(_, outage)| outage.start);
        result
    }
}

fn window(outage: &Outage) -> Window {
    let start = outage.start.as_millisecond();
    Window {
        start,
        end: start + outage.duration.as_millis() as i64,
        last_lost: outage.last_lost.as_millisecond(),
    }
}

/// The times that are in both lists. Each is in order.
fn overlaps(a: &[Window], b: &[Window]) -> Vec<Window> {
    let mut found = Vec::new();
    let (mut i, mut j) = (0, 0);
    while let (Some(x), Some(y)) = (a.get(i), b.get(j)) {
        let (start, end) = (x.start.max(y.start), x.end.min(y.end));
        if start < end {
            found.push(Window {
                start,
                end,
                last_lost: x.last_lost.min(y.last_lost),
            });
        }
        if x.end < y.end {
            i += 1;
        } else {
            j += 1;
        }
    }
    found
}

/// The probes sent during an outage. Those of other targets left at about the
/// same moments, not exactly.
fn during(run: &Run, window: &Window) -> Range<usize> {
    let margin = run.start.interval.as_millis() as i64 / 2;
    let before = |limit| {
        run.probes
            .partition_point(|p| p.time.as_millisecond() < limit)
    };
    let start = before(window.start - margin);
    start..before(window.last_lost + margin + 1).max(start)
}

/// How many probes in this range were lost, and how many were sent.
fn count(run: &Run, range: Range<usize>) -> (usize, usize) {
    let probes = &run.probes[range];
    let lost = probes.iter().filter(|p| p.result.is_lost()).count();
    let answered = probes.iter().filter(|p| p.result.rtt().is_some()).count();
    (lost, lost + answered)
}

/// `None` if the results are mixed or missing.
fn answered_during(run: &Run, window: &Window) -> Option<bool> {
    let (lost, sent) = count(run, during(run, window));
    if sent == 0 {
        None
    } else if lost * 3 <= sent {
        Some(true)
    } else if lost * 3 >= sent * 2 {
        Some(false)
    } else {
        None
    }
}

/// Whether the target usually answers while the connection works.
fn is_reliable(run: &Run, outages: &[Window]) -> bool {
    let (mut lost, mut sent) = count(run, 0..run.probes.len());
    for window in outages {
        let (l, s) = count(run, during(run, window));
        lost = lost.saturating_sub(l);
        sent = sent.saturating_sub(s);
    }
    lost * 3 <= sent
}

#[cfg(test)]
mod tests {
    use super::super::tests::add;
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};

    /// Results of "1", "2" and so on for routers, and of letters for hosts.
    fn log(results: &[(&str, &str)]) -> Log {
        let mut log = Log::default();
        for (name, results) in results {
            let address = IpAddr::V4(Ipv4Addr::LOCALHOST);
            let target = match name.parse() {
                Ok(hop) => Target::hop(hop, address),
                Err(_) => Target::new(name, address),
            };
            add(&mut log, &target, results);
        }
        log
    }

    fn name(target: Option<&Target>) -> &str {
        target.map_or("-", |t| t.host.trim_start_matches("hop "))
    }

    /// Start, length and place of the shared outages, then the partial ones.
    fn found(results: &[(&str, &str)]) -> (Vec<String>, Vec<String>) {
        let log = log(results);
        let groups = log.groups();
        assert_eq!(groups.len(), 1);
        let found = groups[0].compare();
        let shared = found.shared.iter().map(|o| {
            let (start, seconds) = (o.start.as_second(), o.duration.as_secs());
            format!("{start}+{seconds} {}>{}", name(o.after), name(o.before))
        });
        let partial = found.partial.iter().map(|(target, o)| {
            let (start, seconds) = (o.start.as_second(), o.duration.as_secs());
            format!("{start}+{seconds} {}", name(Some(target)))
        });
        (shared.collect(), partial.collect())
    }

    #[test]
    fn a_fault_is_between_two_routers() {
        let hosts = [("a", "111xxxx11"), ("b", "111xxxx11")];
        let place = |hops: &[(&str, &str)]| {
            let (shared, partial) = found(&[hops, &hosts].concat());
            assert!(partial.is_empty());
            shared
        };
        let (fine, broken) = ("111111111", "111xxxx11");
        assert_eq!(place(&[("1", broken), ("2", broken)]), ["3+4 ->1"]);
        assert_eq!(place(&[("1", fine), ("2", broken)]), ["3+4 1>2"]);
        assert_eq!(place(&[("1", fine), ("2", fine)]), ["3+4 2>-"]);
        assert_eq!(place(&[]), ["3+4 ->-"]);
        // The first one ignored the pings, as those behind it got answers.
        assert_eq!(place(&[("1", broken), ("2", fine)]), ["3+4 2>-"]);
        // Too close to call.
        assert_eq!(place(&[("1", fine), ("2", "111xx1111")]), ["3+4 1>-"]);
    }

    #[test]
    fn a_fault_at_the_end_of_the_log_is_placed_too() {
        let (shared, _) = found(&[("1", "11111"), ("2", "111xx"), ("a", "111xx")]);
        assert_eq!(shared, ["3+1 1>2"]);
    }

    #[test]
    fn routers_that_often_ignore_pings_prove_nothing() {
        let results = [
            ("1", "1111111111"),
            ("2", "x1xx1xxxxx"),
            ("a", "111111xxx1"),
        ];
        let (shared, _) = found(&results);
        assert_eq!(shared, ["6+3 1>-"]);
        let log = log(&results);
        let found = log.groups()[0].compare();
        assert_eq!(name(found.unreliable.first().copied()), "2");
    }

    #[test]
    fn an_outage_of_one_host_is_not_one_of_the_connection() {
        let (shared, partial) = found(&[("a", "1xxx1xx1"), ("b", "11111xx1")]);
        assert_eq!(shared, ["5+2 ->-"]);
        assert_eq!(partial, ["1+3 a"]);
        // The longer one is about more than what both have in common.
        let (shared, partial) = found(&[("a", "1xxxxxxxx1"), ("b", "11xx111111")]);
        assert_eq!(shared, ["2+2 ->-"]);
        assert_eq!(partial, ["1+8 a"]);
    }

    #[test]
    fn hosts_that_never_answer_are_left_out() {
        let results = [("a", "11xx1"), ("b", "xxxxx")];
        assert_eq!(found(&results).0, ["2+2 ->-"]);
        let log = log(&results);
        let silent = log.groups()[0].compare().silent;
        assert_eq!(silent.len(), 1);
        // But if none answers, the connection may have been down all along.
        assert_eq!(found(&[("1", "111"), ("a", "xxx")]).0, ["0+2 1>-"]);
    }

    #[test]
    fn runs_after_each_other_are_not_compared() {
        let log = log(&[("a", "111"), ("b", "    111")]);
        assert_eq!(log.groups().len(), 2);
    }
}
