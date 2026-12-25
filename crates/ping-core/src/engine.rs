//! Decides when to send and what counts as lost. The backends only send and
//! collect, so both systems follow the same rules, and the tests below can use
//! a simulated clock.

use std::collections::BTreeMap;
use std::io;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use crate::{Config, Event, Outcome, Stats};

/// Most probes to keep track of at once. Must stay well below 65,536, where
/// ICMP sequence numbers start over.
const MAX_OPEN: usize = 4096;

/// How far sending may fall behind and still make up for it. After a longer
/// pause, such as the computer sleeping, the missed probes are skipped. With
/// longer intervals, being less than one probe behind is not a pause.
const CATCH_UP: Duration = Duration::from_millis(100);

/// How often to look at `stop`.
const STOP_CHECK: Duration = Duration::from_millis(50);

/// A way to send echo requests.
pub(crate) trait Transport {
    fn now(&self) -> Instant {
        Instant::now()
    }

    /// The time on the clock, which can be set or corrected at any moment.
    fn time(&self) -> SystemTime {
        SystemTime::now()
    }

    /// Send a request without waiting for the answer. An error means that it
    /// did not leave this computer.
    fn send(&mut self, seq: u16) -> io::Result<()>;

    /// Wait until something arrives, but no longer than `until`. Whatever had
    /// arrived by the returned time is included.
    fn wait(&mut self, until: Instant) -> io::Result<(Instant, Vec<Arrival>)>;
}

pub(crate) struct Arrival {
    pub seq: u16,
    pub at: Instant,
    pub answer: Answer,
}

pub(crate) enum Answer {
    Reply {
        from: IpAddr,
        ttl: Option<u8>,
        bytes: usize,
    },
    /// The network reported that the request did not make it.
    Rejected(Outcome),
    /// The request turned out not to have left this computer.
    NotSent(io::Error),
}

/// When a probe was sent.
#[derive(Clone, Copy)]
struct Sent {
    at: Instant,
    time: SystemTime,
}

struct Report<F> {
    stats: Stats,
    on_event: F,
}

impl<F: FnMut(Event)> Report<F> {
    fn done(&mut self, seq: u64, sent: SystemTime, result: io::Result<Outcome>) {
        self.stats.record(&result);
        (self.on_event)(Event::Done {
            seq,
            sent,
            result: &result,
        });
    }
}

pub(crate) fn run(
    transport: &mut impl Transport,
    config: &Config,
    stop: &AtomicBool,
    on_event: impl FnMut(Event),
) -> io::Result<Stats> {
    let mut report = Report {
        stats: Stats::default(),
        on_event,
    };
    // The probes whose replies are still of interest. They time out in the same
    // order.
    let mut open = BTreeMap::<u64, Sent>::new();
    // Probes before this one have timed out.
    let mut in_time = 1;
    let mut last = 0;
    let mut next = transport.now();

    while !stop.load(Ordering::Relaxed) {
        let more = config.count.is_none_or(|c| last < c);
        if !more && open.is_empty() {
            break;
        }
        // If need be, stop looking out for the oldest late reply.
        if open.len() >= MAX_OPEN
            && let Some(oldest) = open.first_entry()
            && *oldest.key() < in_time
        {
            let (seq, _) = oldest.remove_entry();
            (report.on_event)(Event::GaveUp { seq });
        }
        let may_send = more && open.len() < MAX_OPEN;

        let now = transport.now();
        if may_send && now >= next {
            let behind = now - next;
            if behind > CATCH_UP.max(config.interval) && !config.interval.is_zero() {
                let probes = (behind.as_nanos() / config.interval.as_nanos()) as u64;
                let time = transport.time();
                (report.on_event)(Event::Skipped { probes, time });
                next = now;
            }
            last += 1;
            let (at, time) = (transport.now(), transport.time());
            (report.on_event)(Event::Sent {
                seq: last,
                at,
                time,
            });
            // What handled the event may have taken its time.
            let sent = Sent {
                at: transport.now(),
                time,
            };
            // The ICMP sequence field is 16 bits wide, so it wraps.
            match transport.send(last as u16) {
                Ok(()) => {
                    open.insert(last, sent);
                }
                Err(e) => report.done(last, time, Err(e)),
            }
            next += config.interval;
        }

        let mut until = now + STOP_CHECK;
        if may_send {
            until = until.min(next);
        }
        if let Some(sent) = open.values().next() {
            until = until.min(sent.at + config.timeout + config.late_window);
        }
        if let Some((_, sent)) = open.range(in_time..).next() {
            until = until.min(sent.at + config.timeout);
        }
        let (at, arrivals) = transport.wait(until)?;

        for arrival in arrivals {
            let Some(seq) = full_seq(last, arrival.seq) else {
                continue;
            };
            // Unknown ones are duplicates, or later than the late window.
            let Some(sent) = open.remove(&seq) else {
                continue;
            };
            let timed_out = seq < in_time;
            let rtt = arrival.at.saturating_duration_since(sent.at);
            match arrival.answer {
                Answer::Reply { from, ttl, bytes } => {
                    if !timed_out && rtt <= config.timeout {
                        let reply = Outcome::Reply {
                            from,
                            rtt,
                            ttl,
                            bytes,
                        };
                        report.done(seq, sent.time, Ok(reply));
                    } else {
                        if !timed_out {
                            report.done(seq, sent.time, Ok(Outcome::TimedOut));
                        }
                        report.stats.record_late(rtt);
                        (report.on_event)(Event::Late {
                            seq,
                            sent: sent.time,
                            from,
                            ttl,
                            rtt,
                        });
                    }
                }
                // Already reported as lost, and this does not change that.
                _ if timed_out => (report.on_event)(Event::GaveUp { seq }),
                Answer::Rejected(outcome) => report.done(seq, sent.time, Ok(outcome)),
                Answer::NotSent(e) => report.done(seq, sent.time, Err(e)),
            }
        }

        while let Some((&seq, &sent)) = open.range(in_time..).next()
            && at >= sent.at + config.timeout
        {
            in_time = seq + 1;
            report.done(seq, sent.time, Ok(Outcome::TimedOut));
        }
        while let Some(oldest) = open.first_entry()
            && at >= oldest.get().at + config.timeout + config.late_window
        {
            let (seq, _) = oldest.remove_entry();
            (report.on_event)(Event::GaveUp { seq });
        }
    }
    Ok(report.stats)
}

/// The most recent probe, up to `last`, that was sent as `seq`.
fn full_seq(last: u64, seq: u16) -> Option<u64> {
    last.checked_sub((last as u16).wrapping_sub(seq).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCALHOST: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

    #[derive(Clone, Copy)]
    enum Fate {
        ReplyAfter(u64),
        Lost,
        Rejected,
        NotSent,
    }

    /// A network with a clock of its own. `fate` gets the ms since the start.
    struct Simulated<F> {
        start: Instant,
        now: Instant,
        fate: F,
        under_way: Vec<Arrival>,
        /// Sleep from the first of these times until the second.
        sleep: Option<(u64, u64)>,
        sent_at: Vec<u64>,
    }

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    impl<F: Fn(u64) -> Fate> Simulated<F> {
        fn new(fate: F) -> Self {
            let start = Instant::now();
            Self {
                start,
                now: start,
                fate,
                under_way: Vec::new(),
                sleep: None,
                sent_at: Vec::new(),
            }
        }

        fn run(&mut self, config: &Config) -> (Stats, Vec<String>) {
            let mut events = Vec::new();
            let stats = run(self, config, &AtomicBool::new(false), |event| {
                events.push(match event {
                    Event::Sent { seq, .. } => format!("sent {seq}"),
                    Event::Skipped { probes, .. } => format!("skipped {probes}"),
                    Event::GaveUp { seq } => format!("gave up {seq}"),
                    Event::Done { seq, result, .. } => match result {
                        Ok(Outcome::Reply { rtt, .. }) => format!("reply {seq} {rtt:?}"),
                        Ok(Outcome::TimedOut) => format!("timeout {seq}"),
                        Ok(_) => format!("rejected {seq}"),
                        Err(_) => format!("not sent {seq}"),
                    },
                    Event::Late { seq, rtt, .. } => format!("late {seq} {rtt:?}"),
                });
            });
            (stats.unwrap(), events)
        }
    }

    impl<F: Fn(u64) -> Fate> Transport for Simulated<F> {
        fn now(&self) -> Instant {
            self.now
        }

        fn send(&mut self, seq: u16) -> io::Result<()> {
            let time = (self.now - self.start).as_millis() as u64;
            self.sent_at.push(time);
            let (delay, answer) = match (self.fate)(time) {
                Fate::ReplyAfter(delay) => {
                    let (from, ttl, bytes) = (LOCALHOST, None, 56);
                    (delay, Answer::Reply { from, ttl, bytes })
                }
                Fate::Lost => return Ok(()),
                Fate::Rejected => (5, Answer::Rejected(Outcome::TtlExpired { from: None })),
                Fate::NotSent => return Err(io::Error::other("no network")),
            };
            let at = self.now + ms(delay);
            self.under_way.push(Arrival { seq, at, answer });
            Ok(())
        }

        fn wait(&mut self, until: Instant) -> io::Result<(Instant, Vec<Arrival>)> {
            let first = self.under_way.iter().map(|a| a.at).min();
            self.now = first.map_or(until, |at| at.min(until)).max(self.now);
            if let Some((from, to)) = self.sleep
                && self.now >= self.start + ms(from)
            {
                self.now = self.start + ms(to);
                self.sleep = None;
            }
            let now = self.now;
            let arrived = self.under_way.extract_if(.., |a| a.at <= now).collect();
            Ok((now, arrived))
        }
    }

    fn config(count: u64, interval: u64, timeout: u64) -> Config {
        Config {
            count: Some(count),
            interval: ms(interval),
            timeout: ms(timeout),
            ..Config::default()
        }
    }

    #[test]
    fn an_outage_does_not_slow_down_sending() {
        // Half of the 20 seconds nothing answers.
        let mut network = Simulated::new(|time| match time {
            10_000.. => Fate::Lost,
            _ => Fate::ReplyAfter(8),
        });
        let (stats, _) = network.run(&config(200, 100, 1000));
        assert_eq!((stats.sent, stats.received), (200, 100));
        assert_eq!(stats.loss_percent(), 50.0);
        let schedule: Vec<_> = (0..200).map(|i| i * 100).collect();
        assert_eq!(network.sent_at, schedule);
    }

    #[test]
    fn a_reply_after_the_timeout_is_late_and_not_lost() {
        let (stats, events) =
            Simulated::new(|_| Fate::ReplyAfter(1200)).run(&config(1, 1000, 1000));
        assert_eq!(events, ["sent 1", "timeout 1", "late 1 1.2s"]);
        assert_eq!((stats.sent, stats.received, stats.late), (1, 0, 1));
        assert_eq!(stats.loss_percent(), 0.0);
    }

    #[test]
    fn a_reply_after_the_late_window_stays_lost() {
        let late_window = Config::default().late_window.as_millis() as u64;
        let (stats, events) = Simulated::new(|_| Fate::ReplyAfter(1000 + late_window + 1))
            .run(&config(1, 1000, 1000));
        assert_eq!(events, ["sent 1", "timeout 1", "gave up 1"]);
        assert_eq!(stats.loss_percent(), 100.0);
    }

    #[test]
    fn what_was_not_sent_is_not_lost() {
        let mut network = Simulated::new(|time| match time {
            1000..3000 => Fate::NotSent,
            3000 => Fate::Rejected,
            _ => Fate::ReplyAfter(8),
        });
        let (stats, events) = network.run(&config(5, 1000, 1000));
        assert_eq!((stats.sent, stats.received, stats.not_sent), (3, 2, 2));
        assert_eq!((stats.lost(), stats.rejected), (1, 1));
        assert!(events.contains(&"not sent 2".to_owned()));
        assert!(events.contains(&"rejected 4".to_owned()));
    }

    #[test]
    fn overlapping_replies_go_to_their_own_probe() {
        // The second overtakes the first.
        let mut network = Simulated::new(|time| Fate::ReplyAfter(if time == 0 { 50 } else { 5 }));
        let (_, events) = network.run(&config(2, 10, 1000));
        assert_eq!(events, ["sent 1", "sent 2", "reply 2 5ms", "reply 1 50ms"]);
    }

    #[test]
    fn sequence_numbers_start_over() {
        let count = u64::from(u16::MAX) + 10;
        let (stats, _) = Simulated::new(|_| Fate::ReplyAfter(20)).run(&config(count, 1, 1000));
        assert_eq!((stats.sent, stats.received), (count, count));

        assert_eq!(full_seq(65_537, 1), Some(65_537));
        assert_eq!(full_seq(65_537, 65_535), Some(65_535));
        assert_eq!(full_seq(3, 4), None);
    }

    #[test]
    fn probes_missed_while_asleep_are_skipped() {
        let mut network = Simulated::new(|_| Fate::ReplyAfter(8));
        network.sleep = Some((2500, 60_000));
        let (stats, events) = network.run(&config(5, 1000, 1000));
        // Those due at 3 to 59 seconds.
        assert!(events.contains(&"skipped 57".to_owned()));
        assert_eq!(network.sent_at, [0, 1000, 2000, 60_000, 61_000]);
        assert_eq!(stats.received, 5);
    }

    #[test]
    fn a_long_timeout_does_not_open_endless_probes() {
        let count = MAX_OPEN as u64 + 200;
        let (stats, _) = Simulated::new(|_| Fate::Lost).run(&config(count, 1, 20_000));
        assert_eq!((stats.sent, stats.lost()), (count, count));
    }

    #[test]
    fn stopping_does_not_wait_or_count_what_is_open() {
        let mut network = Simulated::new(|_| Fate::Lost);
        let stop = AtomicBool::new(false);
        let stats = run(&mut network, &config(9, 1000, 60_000), &stop, |event| {
            stop.store(
                matches!(event, Event::Sent { seq: 3, .. }),
                Ordering::Relaxed,
            );
        });
        assert_eq!(stats.unwrap().sent, 0);
        assert!(network.now - network.start < ms(2100));
    }
}
