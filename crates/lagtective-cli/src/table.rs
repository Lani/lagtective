//! The results of several targets side by side: a line for each moment at
//! which they were pinged, with a column for each target.

use std::collections::VecDeque;
use std::time::{Duration, Instant, SystemTime};

use lagtective_core::{Event, Outcome};

use crate::{clock, ms, reason_skipped};

/// Wide enough for every result.
const MIN_WIDTH: usize = 12;

pub struct Table {
    names: Vec<String>,
    /// The moments of which some results are missing.
    rows: VecDeque<Row>,
    ended: Vec<bool>,
    /// How far apart probes on one line may have been sent.
    tolerance: Duration,
    /// All targets skip probes at the same time, but it is said only once.
    last_skip: Option<SystemTime>,
}

struct Row {
    at: Instant,
    time: SystemTime,
    cells: Vec<Cell>,
}

#[derive(Clone)]
enum Cell {
    Empty,
    Waiting(u64),
    Done(u64, String),
}

impl Cell {
    fn seq(&self) -> Option<u64> {
        match self {
            Self::Empty => None,
            Self::Waiting(seq) | Self::Done(seq, _) => Some(*seq),
        }
    }
}

impl Table {
    pub fn new(names: Vec<String>, interval: Duration) -> Self {
        Self {
            rows: VecDeque::new(),
            ended: vec![false; names.len()],
            tolerance: interval / 2,
            last_skip: None,
            names,
        }
    }

    pub fn header(&self) -> String {
        self.line("time", self.names.iter().map(String::as_str))
    }

    fn line<'a>(&self, time: &str, cells: impl Iterator<Item = &'a str>) -> String {
        let mut line = format!("{time:<12}");
        for (name, cell) in self.names.iter().zip(cells) {
            let width = name.chars().count().max(MIN_WIDTH);
            line += &format!("  {cell:>width$}");
        }
        line
    }

    /// Take in an event of a target. Returns the lines to print.
    pub fn event(&mut self, target: usize, event: &Event) -> Vec<String> {
        let mut lines = Vec::new();
        match event {
            Event::Sent { seq, at, time } => self.sent(target, *seq, *at, *time),
            Event::Skipped { probes, time } => {
                let since = self
                    .last_skip
                    .and_then(|last| time.duration_since(last).ok());
                if since.is_none_or(|since| since > self.tolerance) {
                    lines.push(format!("{} {}", clock(*time), reason_skipped(*probes)));
                    self.last_skip = Some(*time);
                }
            }
            Event::Done { seq, result, .. } => {
                let text = match result {
                    Ok(Outcome::Reply { rtt, .. }) => ms(*rtt),
                    Ok(Outcome::TimedOut) => "timed out".to_owned(),
                    Ok(Outcome::Unreachable { .. }) => "unreachable".to_owned(),
                    Ok(Outcome::TtlExpired { .. }) => "TTL expired".to_owned(),
                    Err(_) => "not sent".to_owned(),
                };
                self.set(target, *seq, text);
            }
            Event::Late { seq, sent, rtt, .. } => {
                let late = format!("late {:.0} ms", rtt.as_secs_f64() * 1000.0);
                if !self.set(target, *seq, late) {
                    let (sent, name, rtt) = (clock(*sent), &self.names[target], ms(*rtt));
                    lines.push(format!("{sent} late reply from {name} time={rtt}"));
                }
            }
            Event::GaveUp { .. } => {}
        }
        lines.extend(self.complete());
        lines
    }

    /// The target is not pinged any more. Returns the lines to print.
    pub fn end(&mut self, target: usize) -> Vec<String> {
        self.ended[target] = true;
        for row in &mut self.rows {
            if let Cell::Waiting(_) = row.cells[target] {
                row.cells[target] = Cell::Empty;
            }
        }
        self.complete()
    }

    fn sent(&mut self, target: usize, seq: u64, at: Instant, time: SystemTime) {
        let near = |row: &Row| {
            let apart = row.at.max(at) - row.at.min(at);
            row.cells[target].seq().is_none() && apart <= self.tolerance
        };
        let index = self.rows.iter().position(near).unwrap_or_else(|| {
            let cells = vec![Cell::Empty; self.names.len()];
            self.rows.push_back(Row { at, time, cells });
            self.rows.len() - 1
        });
        self.rows[index].cells[target] = Cell::Waiting(seq);
    }

    /// Returns false if the line was printed already.
    fn set(&mut self, target: usize, seq: u64, text: String) -> bool {
        let mut cells = self.rows.iter_mut().map(|row| &mut row.cells[target]);
        let Some(cell) = cells.find(|cell| cell.seq() == Some(seq)) else {
            return false;
        };
        *cell = Cell::Done(seq, text);
        true
    }

    /// Take out the lines that are complete, up to the first that is not.
    fn complete(&mut self) -> Vec<String> {
        let mut lines = Vec::new();
        while let Some(row) = self.rows.front() {
            // Nothing is added to a line once there is a newer one.
            let is_last = self.rows.len() == 1;
            let done = |(cell, ended): (&Cell, &bool)| match cell {
                Cell::Empty => *ended || !is_last,
                Cell::Waiting(_) => false,
                Cell::Done(..) => true,
            };
            if !row.cells.iter().zip(&self.ended).all(done) {
                break;
            }
            let cells = row.cells.iter().map(|cell| match cell {
                Cell::Done(_, text) => text.as_str(),
                Cell::Empty | Cell::Waiting(_) => "-",
            });
            // After a stop, probes without any result are left out.
            if row.cells.iter().any(|cell| cell.seq().is_some()) {
                lines.push(self.line(&clock(row.time), cells));
            }
            self.rows.pop_front();
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::net::{IpAddr, Ipv4Addr};

    const HOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    struct Test {
        table: Table,
        start: Instant,
    }

    impl Test {
        fn new() -> Self {
            let names = vec!["hop 1".to_owned(), "example.com".to_owned()];
            Self {
                table: Table::new(names, Duration::from_secs(1)),
                start: Instant::now(),
            }
        }

        fn sent(&mut self, target: usize, seq: u64, ms: u64) -> Vec<String> {
            let passed = Duration::from_millis(ms);
            let event = Event::Sent {
                seq,
                at: self.start + passed,
                time: SystemTime::UNIX_EPOCH + passed,
            };
            cells(self.table.event(target, &event))
        }

        /// A reply after so many ms, or none.
        fn done(&mut self, target: usize, seq: u64, rtt: Option<u64>) -> Vec<String> {
            let outcome = rtt.map_or(Outcome::TimedOut, |rtt| Outcome::Reply {
                from: HOST,
                rtt: Duration::from_millis(rtt),
                ttl: None,
                bytes: 56,
            });
            let result: &io::Result<Outcome> = &Ok(outcome);
            let sent = SystemTime::UNIX_EPOCH;
            cells(self.table.event(target, &Event::Done { seq, sent, result }))
        }

        fn late(&mut self, target: usize, seq: u64) -> Vec<String> {
            let event = Event::Late {
                seq,
                sent: SystemTime::UNIX_EPOCH,
                from: HOST,
                ttl: None,
                rtt: Duration::from_millis(1234),
            };
            cells(self.table.event(target, &event))
        }
    }

    /// Without the time, which depends on the time zone.
    fn cells(lines: Vec<String>) -> Vec<String> {
        let cells = |line: &String| {
            let words: Vec<_> = line.split_whitespace().skip(1).collect();
            words.join(" ")
        };
        lines.iter().map(cells).collect()
    }

    #[test]
    fn a_line_waits_for_all_targets() {
        let mut t = Test::new();
        assert!(t.sent(0, 1, 0).is_empty());
        assert!(t.done(0, 1, Some(2)).is_empty());
        assert!(t.sent(1, 1, 3).is_empty());
        assert_eq!(t.done(1, 1, Some(8)), ["2.000 ms 8.000 ms"]);
    }

    #[test]
    fn lines_stay_in_order_while_replies_are_missing() {
        let mut t = Test::new();
        for (seq, ms) in [(1, 0), (2, 1000)] {
            t.sent(0, seq, ms);
            t.sent(1, seq, ms + 1);
        }
        t.done(0, 1, Some(2));
        t.done(0, 2, Some(3));
        assert!(t.done(1, 2, Some(8)).is_empty());
        assert_eq!(
            t.done(1, 1, None),
            ["2.000 ms timed out", "3.000 ms 8.000 ms"]
        );
        assert_eq!(
            t.late(1, 1),
            ["late reply from example.com time=1234.000 ms"]
        );
    }

    #[test]
    fn a_late_reply_can_still_make_it_into_its_line() {
        let mut t = Test::new();
        t.sent(0, 1, 0);
        t.sent(1, 1, 0);
        t.done(1, 1, None);
        assert!(t.late(1, 1).is_empty());
        assert_eq!(t.done(0, 1, Some(2)), ["2.000 ms late 1234 ms"]);
    }

    #[test]
    fn a_target_that_ended_does_not_hold_up_the_others() {
        let mut t = Test::new();
        t.sent(0, 1, 0);
        t.done(0, 1, Some(2));
        assert_eq!(cells(t.table.end(1)), ["2.000 ms -"]);
        t.sent(0, 2, 1000);
        assert_eq!(t.done(0, 2, Some(3)), ["3.000 ms -"]);
        // Nothing is known about the last one.
        t.sent(0, 3, 2000);
        assert!(t.table.end(0).is_empty());
    }
}
