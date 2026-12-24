use std::io;
use std::time::Duration;

use crate::Outcome;

/// Running totals for a ping session.
#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub sent: u64,
    pub received: u64,
    min: f64,
    max: f64,
    sum: f64,
    sum_sq: f64,
}

impl Stats {
    pub fn record(&mut self, result: &io::Result<Outcome>) {
        self.sent += 1;
        if let Ok(Outcome::Reply { rtt, .. }) = result {
            let s = rtt.as_secs_f64();
            self.min = if self.received == 0 {
                s
            } else {
                self.min.min(s)
            };
            self.max = self.max.max(s);
            self.sum += s;
            self.sum_sq += s * s;
            self.received += 1;
        }
    }

    /// Lost probes as a percentage of those sent.
    pub fn loss_percent(&self) -> f64 {
        if self.sent == 0 {
            return 0.0;
        }
        (self.sent - self.received) as f64 * 100.0 / self.sent as f64
    }

    pub fn min(&self) -> Option<Duration> {
        self.if_any(self.min)
    }

    pub fn max(&self) -> Option<Duration> {
        self.if_any(self.max)
    }

    pub fn avg(&self) -> Option<Duration> {
        self.if_any(self.sum / self.received as f64)
    }

    pub fn std_dev(&self) -> Option<Duration> {
        let n = self.received as f64;
        let mean = self.sum / n;
        // Rounding can push the variance of near-identical samples below zero.
        self.if_any((self.sum_sq / n - mean * mean).max(0.0).sqrt())
    }

    fn if_any(&self, secs: f64) -> Option<Duration> {
        (self.received > 0).then(|| Duration::from_secs_f64(secs))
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
    fn empty_session_has_no_timings() {
        let s = Stats::default();
        assert_eq!(s.loss_percent(), 0.0);
        assert_eq!(
            (s.min(), s.avg(), s.max(), s.std_dev()),
            (None, None, None, None)
        );
    }

    #[test]
    fn losses_and_errors_count_as_sent_only() {
        let mut s = Stats::default();
        s.record(&reply(10));
        s.record(&Ok(Outcome::TimedOut));
        s.record(&Err(io::Error::other("send failed")));
        s.record(&reply(30));
        assert_eq!((s.sent, s.received), (4, 2));
        assert_eq!(s.loss_percent(), 50.0);
        let ms = |d: Option<Duration>| d.unwrap().as_secs_f64() * 1000.0;
        assert!((ms(s.min()) - 10.0).abs() < 1e-6);
        assert!((ms(s.avg()) - 20.0).abs() < 1e-6);
        assert!((ms(s.max()) - 30.0).abs() < 1e-6);
        assert!((ms(s.std_dev()) - 10.0).abs() < 1e-6);
    }
}
