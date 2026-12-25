//! One run of pings against one host, driven by a background thread, or a log
//! of earlier ones.

use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui;
use jiff::{SignedDuration, Timestamp, ZonedDateTime, tz::TimeZone};
use ping_core::{
    Config, Entry, Event, Family, LogFile, Outage, ProbeResult, Recorder, Stats, format_span,
    is_gap,
};

/// One finished probe.
pub struct Sample {
    seq: u64,
    /// Seconds since the session started, for the graph.
    pub sent: f64,
    /// What the clock said.
    time: Timestamp,
    /// Latency in ms, or why there was none.
    pub result: Result<f32, Missing>,
    /// The reply came after the timeout.
    late: bool,
    /// Nothing is known about the time before this one, because the computer
    /// slept for example.
    pub after_gap: bool,
}

/// Why a probe has no latency.
#[derive(Clone, PartialEq)]
pub enum Missing {
    /// It got lost in the network, and maybe someone reported that.
    Lost(String, Option<IpAddr>),
    /// It never left this computer, which says nothing about the network.
    NotSent(String),
}

impl Missing {
    pub fn is_lost(&self) -> bool {
        matches!(self, Self::Lost(..))
    }

    /// A few words, for next to a mark.
    pub fn label(&self) -> &str {
        match self {
            Self::Lost(reason, _) => reason,
            Self::NotSent(_) => "Not sent",
        }
    }

    /// All that is known.
    pub fn detail(&self) -> String {
        match self {
            Self::Lost(reason, None) => reason.clone(),
            Self::Lost(reason, Some(from)) => format!("{reason}, says {from}"),
            Self::NotSent(reason) => format!("Not sent: {reason}"),
        }
    }
}

#[derive(PartialEq)]
pub enum Phase {
    LookingUp,
    Running,
    Stopped,
    Failed(String),
    /// Read from a file. The text says when it was and how it went.
    Opened(String),
}

enum Message {
    Resolved(IpAddr),
    Sent(u64, Instant, SystemTime),
    Done(u64, Result<f32, Missing>, Stats),
    Late(u64, f32, Stats),
    Failed(String),
}

pub struct Session {
    pub host: String,
    pub address: Option<IpAddr>,
    pub phase: Phase,
    pub samples: Vec<Sample>,
    pub stats: Stats,
    interval: Duration,
    /// When the probes that have no result yet were sent, by number.
    waiting: BTreeMap<u64, (f64, Timestamp)>,
    epoch: Instant,
    started: ZonedDateTime,
    /// Seconds that the computer slept. On Linux `epoch` does not know.
    slept: f64,
    /// A log that covers more than one day needs dates.
    show_dates: bool,
    messages: Option<Receiver<Message>>,
    stop: Arc<AtomicBool>,
    archive: Arc<Mutex<Archive>>,
}

/// The log of a session, and the file it is saved to. The background thread
/// adds to it, so that saving goes on while the window is hidden.
#[derive(Default)]
struct Archive {
    entries: Vec<Entry>,
    file: Option<LogFile>,
    path: Option<PathBuf>,
    problem: Option<String>,
    ended: bool,
    /// How many times something was written to the file.
    written: u64,
}

impl Archive {
    fn add(&mut self, entries: Vec<Entry>) {
        if let Some(file) = &mut self.file {
            if !entries.is_empty() {
                file.write(&entries);
                self.written += 1;
            }
            if let Some(problem) = file.problem() {
                self.fail(problem);
            }
        }
        self.entries.extend(entries);
    }

    /// Write what there is, and from now on also what is added.
    fn save(&mut self, path: PathBuf) {
        let mut file = match LogFile::create(&path) {
            Ok(file) => file,
            Err(e) => return self.fail(e.to_string()),
        };
        file.write(&self.entries);
        self.written += 1;
        self.path = Some(path);
        self.problem = None;
        if !self.ended {
            self.file = Some(file);
        } else if let Err(problem) = file.close() {
            self.fail(problem);
        }
    }

    fn fail(&mut self, problem: String) {
        self.file = None;
        self.path = None;
        self.problem = Some(problem);
    }
}

fn lock(archive: &Mutex<Archive>) -> MutexGuard<'_, Archive> {
    archive.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Session {
    pub fn start(host: String, ctx: &egui::Context) -> Self {
        let (tx, rx) = channel();
        let mut session = Self::idle(host, Instant::now(), ZonedDateTime::now());
        session.messages = Some(rx);
        let (host, stop, ctx) = (session.host.clone(), session.stop.clone(), ctx.clone());
        let archive = session.archive.clone();
        thread::spawn(move || work(&host, &stop, &tx, &archive, &ctx));
        session
    }

    fn idle(host: String, epoch: Instant, started: ZonedDateTime) -> Self {
        Self {
            host,
            address: None,
            phase: Phase::LookingUp,
            samples: Vec::new(),
            stats: Stats::default(),
            interval: Config::default().interval,
            waiting: BTreeMap::new(),
            epoch,
            started,
            slept: 0.0,
            show_dates: false,
            messages: None,
            stop: Arc::default(),
            archive: Arc::default(),
        }
    }

    /// Read a log. If it is about several hosts, take the one with most pings.
    pub fn open(path: &Path) -> Result<Self, String> {
        let log = ping_core::read_log(path).map_err(|e| e.to_string())?;
        let mut pings = HashMap::<&str, usize>::new();
        for run in &log.runs {
            *pings.entry(&run.start.host).or_default() += run.probes.len();
        }
        let most = pings.iter().max_by_key(|(host, count)| (**count, **host));
        let Some((host, 1..)) = most.map(|(host, count)| (host.to_string(), *count)) else {
            return Err("there are no pings in it".to_owned());
        };
        let others = pings.len() - 1;
        let mut runs: Vec<_> = log.runs.iter().filter(|r| r.start.host == host).collect();
        runs.sort_by_key(|run| run.start.time);

        let zone = TimeZone::system();
        let first = runs[0].start.time;
        let mut session = Self::idle(host, Instant::now(), first.to_zoned_datetime(zone.clone()));
        let mut outages = Vec::new();
        for run in &runs {
            session.address = Some(run.start.address);
            session.interval = run.start.interval;
            for probe in &run.probes {
                if probe.result == ProbeResult::Unfinished {
                    continue;
                }
                session.stats.add(&probe.result);
                // The graph needs times that only go up, even if the clock
                // was set back.
                let sent = probe.time.duration_since(first).as_secs_f64();
                let sent = session.samples.last().map_or(sent, |s| s.sent.max(sent));
                let seq = session.samples.len() as u64 + 1;
                session.add(seq, (sent, probe.time), read(&probe.result));
                if let (ProbeResult::Reply { late: true, .. }, Some(sample)) =
                    (&probe.result, session.samples.last_mut())
                {
                    sample.late = true;
                }
            }
            outages.extend(run.outages());
        }
        let last = session.samples.last().map_or(first, |s| s.time);
        let end = last.to_zoned_datetime(zone);
        session.show_dates = session.started.date() != end.date();
        session.phase = Phase::Opened(describe(&session.started, &end, &outages, others));
        Ok(session)
    }

    /// Ask where to save the log. The rest of the session is added as well.
    pub fn ask_where_to_save(&self, ctx: &egui::Context) {
        // Not every system allows a colon in a name.
        let host = self.host.replace(':', "-");
        let name = format!(
            "ping {host} {}.csv",
            self.started.strftime("%Y-%m-%d %H.%M")
        );
        let (archive, ctx) = (self.archive.clone(), ctx.clone());
        thread::spawn(move || {
            let dialog = rfd::FileDialog::new()
                .set_title("Save log")
                .set_file_name(name)
                .add_filter("Log (CSV)", &["csv"]);
            if let Some(path) = dialog.save_file() {
                lock(&archive).save(path);
                ctx.request_repaint();
            }
        });
    }

    /// The file that holds the log, if it is saved, and how many times it was
    /// written to. `None` for a moment while the background thread is at it.
    pub fn saved(&self) -> Option<(Option<PathBuf>, u64)> {
        let archive = self.archive.try_lock().ok()?;
        Some((archive.path.clone(), archive.written))
    }

    #[cfg(test)]
    pub fn save_to(&self, path: PathBuf) {
        lock(&self.archive).save(path);
    }

    /// Write one more line to the file, as a finished ping does.
    #[cfg(test)]
    pub fn write_more(&self) {
        let time = self.started.timestamp();
        lock(&self.archive).add(vec![Entry::Skipped { time, probes: 1 }]);
    }

    /// Why saving failed. Reported once.
    pub fn save_problem(&self) -> Option<String> {
        self.archive.try_lock().ok()?.problem.take()
    }

    /// Stop, and wait a moment for the end of the log to be written.
    pub fn close(&mut self) {
        self.stop();
        let deadline = Instant::now() + Duration::from_secs(2);
        while lock(&self.archive).file.is_some() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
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
                Message::Sent(seq, at, time) => {
                    let time = Timestamp::try_from(time).unwrap_or(self.started.timestamp());
                    let passed = at.saturating_duration_since(self.epoch).as_secs_f64();
                    let shown = time.duration_since(self.started.timestamp()).as_secs_f64();
                    // Small differences are the clock being corrected.
                    if shown - passed - self.slept > 2.0 {
                        self.slept = shown - passed;
                    }
                    self.waiting.insert(seq, (passed + self.slept, time));
                }
                Message::Done(seq, result, stats) => {
                    if let Some(sent) = self.waiting.remove(&seq) {
                        self.add(seq, sent, result);
                        self.stats = stats;
                    }
                }
                Message::Late(seq, ms, stats) => {
                    let found = self.samples.binary_search_by_key(&seq, |s| s.seq);
                    if let Ok(i) = found {
                        self.samples[i].result = Ok(ms);
                        self.samples[i].late = true;
                    }
                    self.stats = stats;
                }
                Message::Failed(reason) => {
                    self.end();
                    self.phase = Phase::Failed(reason);
                }
            }
        }
        self.samples.len() - before
    }

    /// Keeps the samples in the order they were sent, as a quick reply can
    /// overtake a slow one.
    fn add(&mut self, seq: u64, (sent, time): (f64, Timestamp), result: Result<f32, Missing>) {
        let place = self.samples.partition_point(|s| s.seq < seq);
        let previous = place.checked_sub(1).map(|i| self.samples[i].sent);
        let sample = Sample {
            seq,
            sent,
            time,
            result,
            late: false,
            after_gap: previous.is_some_and(|p| is_gap(self.interval, sent - p)),
        };
        self.samples.insert(place, sample);
    }

    /// When the newest probe that has no result yet was sent.
    pub fn in_flight(&self) -> Option<f64> {
        self.waiting.last_key_value().map(|(_, sent)| sent.0)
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
        self.waiting.clear();
    }

    pub fn is_active(&self) -> bool {
        matches!(self.phase, Phase::LookingUp | Phase::Running)
    }

    /// Seconds since the session started.
    pub fn now(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64() + self.slept
    }

    /// Wall clock time, for a time in seconds since the start.
    pub fn clock(&self, at: f64) -> ZonedDateTime {
        self.started
            .checked_add(SignedDuration::from_secs_f64(at))
            .unwrap_or_else(|_| self.started.clone())
    }

    /// When a sample was sent, as shown to people.
    pub fn time_of(&self, sample: &Sample) -> String {
        let format = if self.show_dates {
            "%-d %b %H:%M:%S"
        } else {
            "%H:%M:%S"
        };
        self.zoned(sample).strftime(format).to_string()
    }

    fn zoned(&self, sample: &Sample) -> ZonedDateTime {
        let zone = self.started.time_zone().clone();
        sample.time.to_zoned_datetime(zone)
    }

    /// Consecutive lost probes at the end.
    pub fn losing_streak(&self) -> usize {
        let lost = self.samples.iter().rev();
        lost.take_while(|s| s.result.as_ref().is_err_and(Missing::is_lost))
            .count()
    }

    /// The whole log as text, for the clipboard.
    pub fn as_text(&self) -> String {
        let mut text = format!("Ping {}", self.host);
        if let Some(address) = self.address.filter(|a| a.to_string() != self.host) {
            text += &format!(" ({address})");
        }
        let stats = &self.stats;
        text += &format!("\n{} sent, {} received", stats.sent, stats.received);
        if stats.late > 0 {
            text += &format!(", {} late", stats.late);
        }
        if stats.sent > 0 {
            text += &format!(", {:.1}% lost", stats.loss_percent());
        }
        text.push('\n');
        if stats.not_sent > 0 {
            text += &format!(
                "{} not sent because of a problem on this computer, not counted as lost\n",
                stats.not_sent
            );
        }
        text.push('\n');
        for sample in &self.samples {
            let time = self.zoned(sample).strftime("%Y-%m-%d %H:%M:%S %:z");
            let result = match &sample.result {
                Ok(ms) if sample.late => format!("{ms:.3} ms, late"),
                Ok(ms) => format!("{ms:.3} ms"),
                Err(missing) => missing.detail(),
            };
            text += &format!("{time}\t{result}\n");
        }
        text
    }

    /// A session that already ran, one probe per second. `None` is a loss.
    #[cfg(test)]
    pub fn recorded(host: &str, latencies: &[Option<f32>]) -> Self {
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
        self.record_result(
            sent,
            Ok(match latency {
                Some(ms) => ping_core::Outcome::Reply {
                    from: self.address.unwrap(),
                    rtt: Duration::from_secs_f32(ms / 1000.0),
                    ttl: None,
                    bytes: 56,
                },
                None => ping_core::Outcome::TimedOut,
            }),
        );
    }

    #[cfg(test)]
    pub fn record_result(&mut self, sent: f64, result: std::io::Result<ping_core::Outcome>) {
        // Make it something that already happened.
        let latest = Instant::now() - Duration::from_secs_f64(sent);
        self.epoch = self.epoch.min(latest);
        self.stats.record(&result);
        let time = self.clock(sent).timestamp();
        let seq = self.samples.len() as u64 + 1;
        self.add(seq, (sent, time), read(&ProbeResult::from(&result)));
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// For example "25 Dec 2026, 18:29–19:40 · 3 outages, longest 2 min 5 s".
fn describe(
    start: &ZonedDateTime,
    end: &ZonedDateTime,
    outages: &[Outage],
    others: usize,
) -> String {
    let same_day = start.date() == end.date();
    let mut text = format!(
        "{}{}",
        start.strftime("%-d %b %Y, %H:%M"),
        end.strftime(if same_day {
            "–%H:%M"
        } else {
            " – %-d %b %Y, %H:%M"
        })
    );
    let longest = outages.iter().map(|o| o.duration).max();
    text += &match (outages.len(), longest.map(format_span)) {
        (1, Some(span)) => format!(" · 1 outage of {span}"),
        (n, Some(span)) => format!(" · {n} outages, longest {span}"),
        (_, None) => " · No outages".to_owned(),
    };
    match others {
        0 => {}
        1 => text += " · 1 other host not shown",
        n => text += &format!(" · {n} other hosts not shown"),
    }
    text
}

fn work(
    host: &str,
    stop: &AtomicBool,
    tx: &Sender<Message>,
    archive: &Mutex<Archive>,
    ctx: &egui::Context,
) {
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

    let config = Config::default();
    let (mut recorder, start) = Recorder::start(host, target.ip(), &config);
    lock(archive).add(vec![start]);
    let mut stats = Stats::default();
    let result = ping_core::run(target, &config, stop, |event| {
        let entries = recorder.event(&event);
        if !entries.is_empty() {
            lock(archive).add(entries);
        }
        match event {
            Event::Sent { seq, at, time } => send(Message::Sent(seq, at, time)),
            Event::Done { seq, result, .. } => {
                stats.record(result);
                let result = read(&ProbeResult::from(result));
                send(Message::Done(seq, result, stats.clone()));
            }
            Event::Late { seq, rtt, .. } => {
                stats.record_late(rtt);
                send(Message::Late(seq, to_ms(rtt), stats.clone()));
            }
            Event::Skipped { .. } | Event::GaveUp { .. } => {}
        }
    });
    let reason = match &result {
        Ok(_) => "stopped".to_owned(),
        Err(e) => format!("error: {e}"),
    };
    {
        let mut archive = lock(archive);
        archive.add(recorder.finish(&stats, &reason));
        archive.ended = true;
        if let Some(file) = archive.file.take()
            && let Err(problem) = file.close()
        {
            archive.fail(problem);
        }
    }
    if let Err(e) = result {
        send(Message::Failed(format!("Couldn’t start pinging: {e}")));
    }
}

fn to_ms(rtt: Duration) -> f32 {
    rtt.as_secs_f32() * 1000.0
}

fn read(result: &ProbeResult) -> Result<f32, Missing> {
    Err(match result {
        ProbeResult::Reply { rtt, .. } => return Ok(to_ms(*rtt)),
        ProbeResult::Lost { .. } | ProbeResult::Unfinished => {
            Missing::Lost("No reply".to_owned(), None)
        }
        ProbeResult::Unreachable { from, reason } => Missing::Lost(reason.clone(), *from),
        ProbeResult::TtlExpired { from } => Missing::Lost("Too many hops".to_owned(), *from),
        ProbeResult::NotSent { reason } => {
            // Windows adds a sentence about where to find help.
            let reason = reason.split(". ").next().unwrap_or(reason);
            Missing::NotSent(reason.trim_end_matches('.').to_owned())
        }
    })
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
    use ping_core::Outcome;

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
    fn a_late_reply_replaces_the_loss() {
        let (tx, rx) = channel();
        let mut session = Session::idle("example.com".into(), Instant::now(), ZonedDateTime::now());
        session.messages = Some(rx);
        let mut stats = Stats::default();
        let mut done = |seq, result: std::io::Result<ping_core::Outcome>| {
            stats.record(&result);
            let result = read(&ProbeResult::from(&result));
            tx.send(Message::Done(seq, result, stats.clone())).unwrap();
        };
        for seq in 1..=3 {
            tx.send(Message::Sent(seq, Instant::now(), SystemTime::now()))
                .unwrap();
        }
        // Results can come in out of order.
        done(2, Err(std::io::Error::other("No network. See Help.")));
        done(1, Ok(Outcome::TimedOut));
        done(3, Ok(Outcome::TimedOut));
        assert_eq!(session.update(), 3);
        assert_eq!(session.losing_streak(), 1);
        stats.record_late(Duration::from_millis(1200));
        tx.send(Message::Late(1, 1200.0, stats)).unwrap();
        assert_eq!(session.update(), 0);

        let text = session.as_text();
        assert!(
            text.contains("2 sent, 0 received, 1 late, 50.0% lost"),
            "{text}"
        );
        let lines: Vec<_> = text.lines().filter_map(|l| l.split('\t').nth(1)).collect();
        assert_eq!(
            lines,
            ["1200.000 ms, late", "Not sent: No network", "No reply"]
        );
    }

    /// Where the tests put a log. Each has its own.
    fn temp(name: &str) -> PathBuf {
        let name = format!("ping-gui-{}-{name}.csv", std::process::id());
        std::env::temp_dir().join(name)
    }

    #[test]
    fn a_saved_log_can_be_opened() {
        let path = temp("saved");
        let mut session = Session::start("127.0.0.1".into(), &egui::Context::default());
        let deadline = Instant::now() + Duration::from_secs(10);
        while session.samples.len() < 2 && Instant::now() < deadline {
            session.update();
            // Saved halfway: the file gets what came before and after.
            if session.samples.len() == 1 && lock(&session.archive).path.is_none() {
                lock(&session.archive).save(path.clone());
            }
            thread::sleep(Duration::from_millis(5));
        }
        session.close();
        assert_eq!(lock(&session.archive).path.as_ref(), Some(&path));
        assert!(session.save_problem().is_none());

        let opened = Session::open(&path);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let opened = opened.unwrap();
        assert!(text.contains(",stop,"), "{text}");
        assert_eq!(opened.host, "127.0.0.1");
        assert_eq!((opened.stats.sent, opened.stats.received), (2, 2));
        assert!((opened.samples[1].sent - opened.samples[0].sent - 1.0).abs() < 0.2);
        let Phase::Opened(summary) = &opened.phase else {
            panic!()
        };
        assert!(summary.contains("No outages"), "{summary}");
    }

    #[test]
    fn saving_where_it_is_not_possible_is_reported() {
        let session = Session::recorded("example.com", &[Some(1.0)]);
        lock(&session.archive).save(std::env::temp_dir());
        assert!(session.save_problem().is_some());
        assert!(lock(&session.archive).path.is_none());
    }

    #[test]
    fn sleep_shows_as_a_gap() {
        let (tx, rx) = channel();
        let mut session = Session::idle("example.com".into(), Instant::now(), ZonedDateTime::now());
        session.messages = Some(rx);
        let (at, time) = (session.epoch, SystemTime::now());
        let second = Duration::from_secs(1);
        // On Linux only the clock shows that an hour went by.
        for (seq, at, time) in [
            (1, at, time),
            (2, at + second, time + second),
            (3, at + 2 * second, time + 3600 * second),
            (4, at + 3 * second, time + 3601 * second),
        ] {
            tx.send(Message::Sent(seq, at, time)).unwrap();
            tx.send(Message::Done(seq, Ok(1.0), Stats::default()))
                .unwrap();
        }
        session.update();
        let gaps: Vec<_> = session.samples.iter().map(|s| s.after_gap).collect();
        assert_eq!(gaps, [false, false, true, false]);
        assert!((session.samples[3].sent - 3601.0).abs() < 0.1);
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
        assert!(session.phase == Phase::Stopped && session.in_flight().is_none());
        assert!(session.as_text().contains("1 sent, 1 received, 0.0% lost"));
    }
}
