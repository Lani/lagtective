use std::io;
use std::time::Duration;

use crate::Outcome;

/// Running totals for a ping session.
#[derive(Debug, Clone, Default)]
pub struct Stats {
    /// Probes that left this computer and have a result.
    pub sent: u64,
    /// Replies within the timeout.
    pub received: u64,
    /// Replies after the timeout. Slow, but not lost.
    pub late: u64,
    /// Lost probes for which the network reported a reason, such as an
    /// unreachable host. Part of [`Stats::lost`].
    pub rejected: u64,
    /// Probes that could not be sent because of a problem on this computer.
    /// Not part of `sent`, as they say nothing about the network.
    pub not_sent: u64,
    min: f64,
    max: f64,
    sum: f64,
    sum_sq: f64,
}

impl Stats {
    pub fn record(&mut self, result: &io::Result<Outcome>) {
        let Ok(outcome) = result else {
            self.not_sent += 1;
            return;
        };
        self.sent += 1;
        match outcome {
            Outcome::Reply { rtt, .. } => {
                self.add_time(*rtt);
                self.received += 1;
            }
            Outcome::TimedOut => {}
            Outcome::Unreachable { .. } | Outcome::TtlExpired { .. } => self.rejected += 1,
        }
    }

    /// Correct an earlier [`Outcome::TimedOut`]: the reply came after all.
    pub fn record_late(&mut self, rtt: Duration) {
        self.add_time(rtt);
        self.late += 1;
    }

    /// Add the totals of earlier pings.
    pub fn after(mut self, earlier: &Self) -> Self {
        self.min = match (self.answered(), earlier.answered()) {
            (_, 0) => self.min,
            (0, _) => earlier.min,
            _ => self.min.min(earlier.min),
        };
        self.max = self.max.max(earlier.max);
        self.sum += earlier.sum;
        self.sum_sq += earlier.sum_sq;
        self.sent += earlier.sent;
        self.received += earlier.received;
        self.late += earlier.late;
        self.rejected += earlier.rejected;
        self.not_sent += earlier.not_sent;
        self
    }

    fn add_time(&mut self, rtt: Duration) {
        let s = rtt.as_secs_f64();
        self.min = if self.answered() == 0 {
            s
        } else {
            self.min.min(s)
        };
        self.max = self.max.max(s);
        self.sum += s;
        self.sum_sq += s * s;
    }

    /// Probes with a reply, on time or late. The timings are about these.
    fn answered(&self) -> u64 {
        self.received + self.late
    }

    /// Probes that were sent and never answered.
    pub fn lost(&self) -> u64 {
        self.sent - self.answered()
    }

    /// Lost probes as a percentage of those sent.
    pub fn loss_percent(&self) -> f64 {
        if self.sent == 0 {
            return 0.0;
        }
        self.lost() as f64 * 100.0 / self.sent as f64
    }

    pub fn min(&self) -> Option<Duration> {
        self.if_any(self.min)
    }

    pub fn max(&self) -> Option<Duration> {
        self.if_any(self.max)
    }

    pub fn avg(&self) -> Option<Duration> {
        self.if_any(self.sum / self.answered() as f64)
    }

    pub fn std_dev(&self) -> Option<Duration> {
        let n = self.answered() as f64;
        let mean = self.sum / n;
        // Rounding can push the variance of near-identical samples below zero.
        self.if_any((self.sum_sq / n - mean * mean).max(0.0).sqrt())
    }

    fn if_any(&self, secs: f64) -> Option<Duration> {
        (self.answered() > 0).then(|| Duration::from_secs_f64(secs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(ms: u64) -> io::Result<Outcome> {
        Ok(Outcome::Reply {
            from: [127, 0, 0, 1].into(),
            rtt: Duration::from_millis(ms),
            ttl: None,
            bytes: 0,
        })
    }

    #[test]
    fn totals_can_be_continued() {
        // Fractions that add up exactly.
        let (mut all, mut first, mut second) = Default::default();
        for (i, result) in [reply(500), Ok(Outcome::TimedOut), reply(1000), reply(250)]
            .iter()
            .enumerate()
        {
            Stats::record(&mut all, result);
            Stats::record(if i < 2 { &mut first } else { &mut second }, result);
        }
        let text = |stats: &Stats| format!("{stats:?}");
        assert_eq!(text(&second.clone().after(&first)), text(&all));
        assert_eq!(text(&Stats::default().after(&all)), text(&all));
        assert_eq!(text(&all.clone().after(&Stats::default())), text(&all));
    }

    #[test]
    fn empty_session_has_no_timings() {
        let s = Stats::default();
        assert_eq!(s.loss_percent(), 0.0);
        assert_eq!(
            (s.min(), s.avg(), s.max(), s.std_dev()),
            (None, None, None, None)
        );
    }

    #[test]
    fn only_what_was_sent_can_be_lost() {
        let mut s = Stats::default();
        s.record(&reply(10));
        s.record(&Ok(Outcome::TimedOut));
        s.record(&Err(io::Error::other("send failed")));
        s.record(&reply(30));
        assert_eq!((s.sent, s.received, s.not_sent), (3, 2, 1));
        assert_eq!(s.lost(), 1);
        assert!((s.loss_percent() - 100.0 / 3.0).abs() < 1e-9);
        let ms = |d: Option<Duration>| d.unwrap().as_secs_f64() * 1000.0;
        assert!((ms(s.min()) - 10.0).abs() < 1e-6);
        assert!((ms(s.avg()) - 20.0).abs() < 1e-6);
        assert!((ms(s.max()) - 30.0).abs() < 1e-6);
        assert!((ms(s.std_dev()) - 10.0).abs() < 1e-6);
    }

    #[test]
    fn late_replies_count_in_the_timings_but_not_as_loss() {
        let mut s = Stats::default();
        s.record(&Ok(Outcome::TimedOut));
        assert_eq!((s.lost(), s.avg()), (1, None));
        s.record_late(Duration::from_millis(1500));
        s.record(&reply(500));
        assert_eq!((s.sent, s.received, s.late, s.lost()), (2, 1, 1, 0));
        assert_eq!(s.max(), Some(Duration::from_millis(1500)));
        assert_eq!(s.avg(), Some(Duration::from_secs(1)));
    }
}
