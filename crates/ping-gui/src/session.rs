//! One run of pings against one host, driven by a background thread.

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Instant;

use eframe::egui;
use jiff::{SignedDuration, ZonedDateTime};
use ping_core::{Config, Event, Family, Outcome, Stats};

/// One finished probe. Times are seconds since the session started.
pub struct Sample {
    pub sent: f64,
    /// Latency in ms, or why there was none.
    pub result: Result<f32, String>,
}

#[derive(PartialEq)]
pub enum Phase {
    LookingUp,
    Running,
    Stopped,
    Failed(String),
}

enum Message {
    Resolved(IpAddr),
    Sent(Instant),
    Done(Result<f32, String>, Stats),
    Failed(String),
}

pub struct Session {
    pub host: String,
    pub address: Option<IpAddr>,
    pub phase: Phase,
    pub samples: Vec<Sample>,
    pub stats: Stats,
    /// When the probe that is still waiting for its reply was sent.
    pub in_flight: Option<f64>,
    epoch: Instant,
    started: ZonedDateTime,
    messages: Option<Receiver<Message>>,
    stop: Arc<AtomicBool>,
}

impl Session {
    pub fn start(host: String, ctx: &egui::Context) -> Self {
        let (tx, rx) = channel();
        let mut session = Self::idle(host, Instant::now(), ZonedDateTime::now());
        session.messages = Some(rx);
        let (host, stop, ctx) = (session.host.clone(), session.stop.clone(), ctx.clone());
        thread::spawn(move || work(&host, &stop, &tx, &ctx));
        session
    }

    fn idle(host: String, epoch: Instant, started: ZonedDateTime) -> Self {
        Self {
            host,
            address: None,
            phase: Phase::LookingUp,
            samples: Vec::new(),
            stats: Stats::default(),
            in_flight: None,
            epoch,
            started,
            messages: None,
            stop: Arc::default(),
        }
    }

    /// Take in what the background thread reported. Returns the number of
    /// finished probes.
    pub fn update(&mut self) -> usize {
        let before = self.samples.len();
        while let Some(message) = self.messages.as_ref().and_then(|rx| rx.try_recv().ok()) {
            match message {
                Message::Resolved(address) => {
                    self.address = Some(address);
                    self.phase = Phase::Running;
                }
                Message::Sent(at) => {
                    self.in_flight = Some(at.saturating_duration_since(self.epoch).as_secs_f64());
                }
                Message::Done(result, stats) => {
                    if let Some(sent) = self.in_flight.take() {
                        self.samples.push(Sample { sent, result });
                        self.stats = stats;
                    }
                }
                Message::Failed(reason) => {
                    self.end();
                    self.phase = Phase::Failed(reason);
                }
            }
        }
        self.samples.len() - before
    }

    /// Takes effect at once; the thread winds down by itself.
    pub fn stop(&mut self) {
        if self.is_active() {
            self.end();
            self.phase = Phase::Stopped;
        }
    }

    fn end(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.messages = None;
        self.in_flight = None;
    }

    pub fn is_active(&self) -> bool {
        matches!(self.phase, Phase::LookingUp | Phase::Running)
    }

    /// Seconds since the session started.
    pub fn now(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64()
    }

    /// Wall clock time, for a time in seconds since the start.
    pub fn clock(&self, at: f64) -> ZonedDateTime {
        self.started
            .checked_add(SignedDuration::from_secs_f64(at))
            .unwrap_or_else(|_| self.started.clone())
    }

    /// Consecutive lost probes at the end.
    pub fn losing_streak(&self) -> usize {
        let lost = self.samples.iter().rev();
        lost.take_while(|s| s.result.is_err()).count()
    }

    /// The whole log as text, for the clipboard.
    pub fn as_text(&self) -> String {
        let mut text = format!("Ping {}", self.host);
        if let Some(address) = self.address.filter(|a| a.to_string() != self.host) {
            text += &format!(" ({address})");
        }
        text += &format!(
            "\n{} sent, {} received, {:.1}% lost\n\n",
            self.stats.sent,
            self.stats.received,
            self.stats.loss_percent()
        );
        for sample in &self.samples {
            let time = self.clock(sample.sent).strftime("%Y-%m-%d %H:%M:%S");
            let result = match &sample.result {
                Ok(ms) => format!("{ms:.3} ms"),
                Err(reason) => reason.clone(),
            };
            text += &format!("{time}\t{result}\n");
        }
        text
    }

    /// A session that already ran, one probe per second. `None` is a loss.
    #[cfg(test)]
    pub fn recorded(host: &str, latencies: &[Option<f32>]) -> Self {
        use std::time::Duration;
        let age = latencies.len() as u64;
        let started = ZonedDateTime::now()
            .checked_sub(SignedDuration::from_secs(age as i64))
            .unwrap();
        let epoch = Instant::now() - Duration::from_secs(age);
        let mut session = Self::idle(host.to_owned(), epoch, started);
        session.phase = Phase::Running;
        session.address = "93.184.215.14".parse().ok();
        for (i, latency) in latencies.iter().enumerate() {
            session.record(i as f64, *latency);
        }
        session
    }

    #[cfg(test)]
    pub fn record(&mut self, sent: f64, latency: Option<f32>) {
        let outcome = Ok(match latency {
            Some(ms) => Outcome::Reply {
                from: self.address.unwrap(),
                rtt: std::time::Duration::from_secs_f32(ms / 1000.0),
                ttl: None,
                bytes: 56,
            },
            None => Outcome::TimedOut,
        });
        self.stats.record(&outcome);
        self.samples.push(Sample {
            sent,
            result: read(&outcome),
        });
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn work(host: &str, stop: &AtomicBool, tx: &Sender<Message>, ctx: &egui::Context) {
    // Sending only fails once the session is gone, and then `stop` is set.
    let send = |message| {
        _ = tx.send(message);
        ctx.request_repaint();
    };
    let target = match ping_core::resolve(host, Family::Any) {
        Ok(target) => target,
        Err(_) => {
            return send(Message::Failed(format!(
                "Couldn’t find “{host}”. Check the spelling and your connection."
            )));
        }
    };
    send(Message::Resolved(target.ip()));

    let mut stats = Stats::default();
    let result = ping_core::run(target, &Config::default(), stop, |event| match event {
        Event::Sent { .. } => send(Message::Sent(Instant::now())),
        Event::Done { result, .. } => {
            stats.record(result);
            send(Message::Done(read(result), stats.clone()));
        }
    });
    if let Err(e) = result {
        send(Message::Failed(format!("Couldn’t start pinging: {e}")));
    }
}

fn read(result: &std::io::Result<Outcome>) -> Result<f32, String> {
    match result {
        Ok(Outcome::Reply { rtt, .. }) => Ok(rtt.as_secs_f32() * 1000.0),
        Ok(Outcome::TimedOut) => Err("No reply".to_owned()),
        Ok(Outcome::Unreachable { reason, .. }) => Err(reason.clone()),
        Ok(Outcome::TtlExpired { .. }) => Err("Too many hops".to_owned()),
        Err(e) => {
            let text = e.to_string();
            Err(text.split(" (os error").next().unwrap_or(&text).to_owned())
        }
    }
}

/// Find the host in whatever was typed or pasted, such as a web address.
pub fn parse_host(input: &str) -> String {
    let mut s = input.trim();
    if let Some((_, rest)) = s.split_once("://") {
        s = rest;
    }
    s = s.split(['/', '?', '#']).next().unwrap_or(s);
    s = s.rsplit('@').next().unwrap_or(s);
    if let Some(inner) = s.strip_prefix('[') {
        // An IPv6 address in brackets, maybe with a port.
        s = inner.split(']').next().unwrap_or(inner);
    } else if let Some((host, port)) = s.split_once(':') {
        // More than one colon means a bare IPv6 address.
        if port.bytes().all(|b| b.is_ascii_digit()) {
            s = host;
        }
    }
    s.trim().to_owned()
}

/// Latency as shown to people: no more digits than are useful.
pub fn format_ms(ms: f32) -> String {
    if ms < 0.095 {
        format!("{ms:.2}")
    } else if ms < 99.95 {
        format!("{ms:.1}")
    } else {
        format!("{ms:.0}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn finds_the_host_in_pasted_text() {
        for (input, host) in [
            ("  example.com ", "example.com"),
            ("https://user@example.com:8443/a?b#c", "example.com"),
            ("example.com:22", "example.com"),
            ("10.0.0.1/24", "10.0.0.1"),
            ("::1", "::1"),
            ("fe80::1:22", "fe80::1:22"),
            ("http://[2001:db8::1]:80/", "2001:db8::1"),
            ("https://", ""),
        ] {
            assert_eq!(parse_host(input), host, "{input}");
        }
    }

    #[test]
    fn formats_latency() {
        for (ms, text) in [
            (0.04, "0.04"),
            (7.44, "7.4"),
            (99.96, "100"),
            (142.3, "142"),
        ] {
            assert_eq!(format_ms(ms), text);
        }
    }

    #[test]
    fn pings_loopback_and_stops() {
        let mut session = Session::start("127.0.0.1".into(), &egui::Context::default());
        let deadline = Instant::now() + Duration::from_secs(10);
        while session.samples.is_empty() && Instant::now() < deadline {
            session.update();
            thread::sleep(Duration::from_millis(5));
        }
        assert!(session.samples[0].result.is_ok());
        assert_eq!(session.stats.received, 1);
        session.stop();
        assert!(session.phase == Phase::Stopped && session.in_flight.is_none());
        assert!(session.as_text().contains("1 sent, 1 received, 0.0% lost"));
    }
}
