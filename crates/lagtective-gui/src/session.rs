//! Pings of one or more hosts and the routers on the way, driven by background
//! threads, or a log of earlier ones.

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui;
use jiff::{SignedDuration, Timestamp, ZonedDateTime, tz::TimeZone};
use lagtective_core::{
    Config, Entry, Event, Family, Log, LogFile, ProbeResult, Recorder, Run, Stats, Step, Target,
    find_path, format_span, is_gap,
};

use crate::settings::Settings;
use crate::stretches::{self, Insight};

/// More do not fit below the graph.
const MAX_TRACKS: usize = 8;

/// How long to wait before looking for the routers again, if nothing answered.
const RETRY: Duration = Duration::from_secs(5);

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
    pub insight: Insight,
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

/// The first number is the place of the track it is about.
enum Message {
    Resolved(Vec<IpAddr>),
    Routers(Vec<Target>),
    Sent(usize, u64, Instant, SystemTime),
    Done(usize, u64, Result<f32, Missing>, Stats),
    Late(usize, u64, f32, Stats),
    Failed(String),
    /// As many pings were sent as the settings allow, and all have a result.
    Finished,
}

/// The pings of one host or router.
pub struct Track {
    name: String,
    pub address: Option<IpAddr>,
    /// How many steps away it is, if it is a router.
    pub hop: Option<u8>,
    pub samples: Vec<Sample>,
    pub stats: Stats,
    pub interval: Duration,
    /// When the probes that have no result yet were sent, by number.
    waiting: BTreeMap<u64, (f64, Timestamp)>,
}

impl Track {
    fn new(name: &str, interval: Duration) -> Self {
        Self {
            name: name.to_owned(),
            address: None,
            hop: None,
            samples: Vec::new(),
            stats: Stats::default(),
            interval,
            waiting: BTreeMap::new(),
        }
    }

    fn of(target: &Target, interval: Duration) -> Self {
        Self {
            address: Some(target.address),
            hop: target.hop_number(),
            ..Self::new(&target.host, interval)
        }
    }

    /// "Hop 2" or the host.
    pub fn label(&self) -> String {
        match self.hop {
            Some(hop) => format!("Hop {hop}"),
            None => self.name.clone(),
        }
    }

    /// With the address, unless that is the name.
    pub fn title(&self) -> String {
        match self.address.filter(|a| a.to_string() != self.name) {
            Some(address) => format!("{} ({address})", self.label()),
            None => self.label(),
        }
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
            insight: Insight::default(),
        };
        self.samples.insert(place, sample);
    }

    /// When the newest probe that has no result yet was sent.
    pub fn in_flight(&self) -> Option<f64> {
        self.waiting.last_key_value().map(|(_, sent)| sent.0)
    }

    /// Consecutive lost probes at the end.
    pub fn losing_streak(&self) -> usize {
        let lost = self.samples.iter().rev();
        lost.take_while(|s| s.result.as_ref().is_err_and(Missing::is_lost))
            .count()
    }

    /// The sample that was sent at about this time.
    pub fn at(&self, time: f64) -> Option<&Sample> {
        self.samples.get(self.index_at(time)?)
    }

    pub fn index_at(&self, time: f64) -> Option<usize> {
        let half = self.interval.as_secs_f64() / 2.0;
        let after = self.samples.partition_point(|s| s.sent < time);
        let apart = |i: &usize| (self.samples[*i].sent - time).abs();
        (after.saturating_sub(1)..(after + 1).min(self.samples.len()))
            .filter(|i| apart(i) <= half)
            .min_by(|a, b| apart(a).total_cmp(&apart(b)))
    }
}

/// An outage, and what is known about its cause.
#[derive(Clone)]
pub struct Fault {
    start: Timestamp,
    duration: Duration,
    /// Every host was out, not only one of them.
    pub shared: bool,
    /// Where the fault was, or the host that was out.
    place: String,
}

impl Fault {
    /// `seconds` is how long it lasted, as far as known.
    pub fn text(&self, seconds: f64) -> String {
        let span = format_span(Duration::from_secs_f64(seconds.max(0.0)));
        if self.shared {
            format!("Outage of {span}{}", self.place)
        } else {
            format!("Only {} was out, for {span}", self.place)
        }
    }
}

fn find_faults(log: &Log) -> Vec<Fault> {
    let mut faults = Vec::new();
    for group in log.groups() {
        let found = group.compare();
        let several = group.runs.len() > 1;
        faults.extend(found.shared.iter().map(|outage| {
            let place = match outage.place(|target| target.host.clone()) {
                Some(place) => format!(" {place}"),
                None if several => ", place unclear".to_owned(),
                None => String::new(),
            };
            Fault {
                start: outage.start,
                duration: outage.duration,
                shared: true,
                place,
            }
        }));
        faults.extend(found.partial.iter().map(|(target, outage)| Fault {
            start: outage.start,
            duration: outage.duration,
            shared: false,
            place: target.host.clone(),
        }));
    }
    faults.sort_by_key(|fault| fault.start);
    faults
}

/// Reads like the track that is shown: `session.samples` are its samples.
pub struct Session {
    /// As it is in the host field: one or more names.
    pub host: String,
    pub phase: Phase,
    /// How it pings. Of an opened log, only the tracks know.
    config: Config,
    /// The hosts, and then the routers. Never empty.
    pub tracks: Vec<Track>,
    shown: usize,
    faults: Vec<Fault>,
    /// How often the faults were looked for when these were copied.
    searches: u64,
    /// Changes along with what is known about the pings.
    revision: u64,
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

impl Deref for Session {
    type Target = Track;

    fn deref(&self) -> &Track {
        &self.tracks[self.shown]
    }
}

/// The log of a session, and the file it is saved to. The background threads
/// add to it, so that saving goes on while the window is hidden.
#[derive(Default)]
struct Archive {
    /// In the order of the tracks.
    targets: Vec<Target>,
    /// With the place of the target each is about.
    entries: Vec<(usize, Entry)>,
    /// The same by target, to look for faults.
    log: Log,
    /// Whether the last probe of each target was lost.
    losing: Vec<bool>,
    faults: Vec<Fault>,
    searches: u64,
    file: Option<LogFile>,
    path: Option<PathBuf>,
    problem: Option<String>,
    ended: bool,
    /// How many times a result of the first host was written to the file.
    written: u64,
}

impl Archive {
    /// Returns the place of the first one.
    fn add_targets(&mut self, targets: &[Target]) -> usize {
        let first = self.targets.len();
        self.targets.extend_from_slice(targets);
        self.losing.resize(self.targets.len(), false);
        first
    }

    fn add(&mut self, track: usize, entries: Vec<Entry>) {
        if entries.is_empty() {
            return;
        }
        let target = &self.targets[track];
        if let Some(file) = &self.file {
            file.write(target, &entries);
            // Once per moment, not once for each target.
            self.written += u64::from(track == 0);
            if let Some(problem) = file.problem() {
                self.fail(problem);
            }
        }
        let mut changed = false;
        for entry in entries {
            if let Entry::Probe(probe) = &entry {
                let lost = probe.result.is_lost();
                changed |= lost || self.losing[track];
                self.losing[track] = lost;
            }
            self.log.add(&self.targets[track], entry.clone());
            self.entries.push((track, entry));
        }
        // Nothing new can be found while all goes well.
        if changed {
            self.faults = find_faults(&self.log);
            self.searches += 1;
        }
    }

    /// Write what there is, and from now on also what is added.
    fn save(&mut self, path: PathBuf) {
        let file = match LogFile::create(&path) {
            Ok(file) => file,
            Err(e) => return self.fail(e.to_string()),
        };
        for (track, entry) in &self.entries {
            file.write(&self.targets[*track], std::slice::from_ref(entry));
        }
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
    /// `host` is what [`parse_hosts`] made of it.
    pub fn start(host: String, settings: &Settings, ctx: &egui::Context) -> Self {
        let (tx, rx) = channel();
        let config = settings.config();
        let mut session = Self::idle(host, config, Instant::now(), ZonedDateTime::now());
        session.messages = Some(rx);
        let worker = Worker {
            stop: session.stop.clone(),
            tx,
            archive: session.archive.clone(),
            config: session.config.clone(),
            family: settings.family(),
            routers: settings.routers,
            answered: AtomicBool::new(false),
            pinging_routers: AtomicBool::new(false),
            ctx: ctx.clone(),
        };
        let hosts: Vec<_> = session.tracks.iter().map(|t| t.name.clone()).collect();
        thread::spawn(move || worker.work(&hosts));
        session
    }

    fn idle(host: String, config: Config, epoch: Instant, started: ZonedDateTime) -> Self {
        let track = |name| Track::new(name, config.interval);
        let mut tracks: Vec<_> = host.split_whitespace().map(track).collect();
        if tracks.is_empty() {
            tracks.push(track(""));
        }
        Self {
            host,
            phase: Phase::LookingUp,
            config,
            tracks,
            shown: 0,
            faults: Vec::new(),
            searches: 0,
            revision: 0,
            epoch,
            started,
            slept: 0.0,
            show_dates: false,
            messages: None,
            stop: Arc::default(),
            archive: Arc::default(),
        }
    }

    /// Read a log. If it is about several hosts, it first shows one with about
    /// as many pings as any. A router is only first if there is nothing else.
    pub fn open(path: &Path) -> Result<Self, String> {
        let log = lagtective_core::read_log(path).map_err(|e| e.to_string())?;
        let (tracks, others) = choose_tracks(&log);
        let starts = tracks.iter().flatten().map(|run| run.start.time);
        let Some(first) = starts.min() else {
            return Err("there are no pings in it".to_owned());
        };
        let mut tracks: Vec<_> = tracks.iter().map(|runs| read_track(runs, first)).collect();
        stretches::settle(&mut tracks, f64::MIN);

        let hosts: Vec<_> = tracks.iter().filter(|t| t.hop.is_none()).collect();
        let host = match hosts[..] {
            [] => tracks[0].name.clone(),
            _ => {
                let names: Vec<_> = hosts.iter().map(|t| t.name.as_str()).collect();
                names.join(" ")
            }
        };
        let zone = TimeZone::system();
        let started = first.to_zoned_datetime(zone.clone());
        let last = tracks.iter().filter_map(|t| t.samples.last());
        let end = last.map(|s| s.time).max().unwrap_or(first);
        let end = end.to_zoned_datetime(zone);
        let faults = find_faults(&log);
        let summary = describe(&started, &end, &faults, others);
        let show_dates = started.date() != end.date();
        let mut session = Self::idle(host, Config::default(), Instant::now(), started);
        session.tracks = tracks;
        session.faults = faults;
        session.show_dates = show_dates;
        session.phase = Phase::Opened(summary);
        Ok(session)
    }

    /// The places of the tracks from near to far: routers, then hosts.
    pub fn near_to_far(&self) -> Vec<usize> {
        let mut order: Vec<_> = (0..self.tracks.len()).collect();
        order.sort_by_key(|i| (self.tracks[*i].hop.is_none(), self.tracks[*i].hop));
        order
    }

    /// Tells whether something that was worked out from the samples still holds.
    pub fn version(&self) -> (u64, usize, usize) {
        (self.revision, self.shown, self.samples.len())
    }

    pub fn shown(&self) -> usize {
        self.shown
    }

    pub fn show_track(&mut self, track: usize) {
        self.shown = track.min(self.tracks.len() - 1);
    }

    /// Every outage with its begin and end in seconds since the start.
    pub fn faults(&self) -> impl DoubleEndedIterator<Item = (f64, f64, &Fault)> {
        let started = self.started.timestamp();
        let recent = self.recent_outage();
        self.faults.iter().map(move |fault| {
            let start = fault.start.duration_since(started).as_secs_f64();
            let mut end = start + fault.duration.as_secs_f64();
            // The last pings are only searched once no late reply can come.
            if let Some((from, to)) = recent
                && fault.shared
                && from <= end
                && start <= to
            {
                end = end.max(to);
            }
            (start, end, fault)
        })
    }

    /// How long after it was sent the result of a ping can still change.
    fn until_final(&self) -> Duration {
        self.config.timeout + self.config.late_window
    }

    /// Begin and end of an outage of all hosts that goes on or was a moment
    /// ago. Its place may not be known yet.
    pub fn recent_outage(&self) -> Option<(f64, f64)> {
        if !self.is_active() {
            return None;
        }
        let recent = (self.until_final() + 3 * self.config.interval).as_secs_f64();
        let hosts = self.tracks.iter().filter(|t| t.hop.is_none());
        let outages = hosts.map(|track| {
            let samples = &track.samples;
            let is_lost = |s: &Sample| s.result.as_ref().is_err_and(Missing::is_lost);
            // Only look at the last few, as there can be a day of them.
            let oldest = samples.last()?.sent - recent;
            let start = samples.partition_point(|s| s.sent < oldest);
            let last = start + samples[start..].iter().rposition(is_lost)?;
            let before = samples[..last].iter().rposition(|s| !is_lost(s));
            let first = before.map_or(0, |i| i + 1);
            let end = samples.get(last + 1).unwrap_or(&samples[last]);
            (first < last).then_some((samples[first].sent, end.sent))
        });
        // None at all if one of them had none.
        let outages: Option<Vec<_>> = outages.collect();
        let shared = outages?
            .into_iter()
            .reduce(|a, b| (a.0.max(b.0), a.1.min(b.1)))?;
        (shared.0 < shared.1).then_some(shared)
    }

    /// Ask where to save the log. The rest of the session is added as well.
    pub fn ask_where_to_save(&self, ctx: &egui::Context) {
        // Not every system allows a colon in a name.
        let host = self.host.replace(':', "-");
        let name = format!(
            "lagtective {host} {}.csv",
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
        lock(&self.archive).add(0, vec![Entry::Skipped { time, probes: 1 }]);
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

    /// Take in what the background threads reported. Returns the number of
    /// finished probes of the track that is shown.
    pub fn update(&mut self) -> usize {
        let before = self.samples.len();
        let mut changed = false;
        while let Some(message) = self.messages.as_ref().and_then(|rx| rx.try_recv().ok()) {
            match message {
                Message::Resolved(addresses) => {
                    for (track, address) in self.tracks.iter_mut().zip(addresses) {
                        track.address = Some(address);
                    }
                    self.phase = Phase::Running;
                }
                Message::Routers(routers) => {
                    let interval = self.config.interval;
                    let routers = routers.iter().map(|t| Track::of(t, interval));
                    self.tracks.extend(routers);
                }
                Message::Sent(track, seq, at, time) => {
                    let time = Timestamp::try_from(time).unwrap_or(self.started.timestamp());
                    let passed = at.saturating_duration_since(self.epoch).as_secs_f64();
                    let shown = time.duration_since(self.started.timestamp()).as_secs_f64();
                    // Small differences are the clock being corrected.
                    if shown - passed - self.slept > 2.0 {
                        self.slept = shown - passed;
                    }
                    let sent = (passed + self.slept, time);
                    self.tracks[track].waiting.insert(seq, sent);
                }
                Message::Done(track, seq, result, stats) => {
                    let track = &mut self.tracks[track];
                    if let Some(sent) = track.waiting.remove(&seq) {
                        track.add(seq, sent, result);
                        track.stats = stats;
                        changed = true;
                    }
                }
                Message::Late(track, seq, ms, stats) => {
                    let track = &mut self.tracks[track];
                    let found = track.samples.binary_search_by_key(&seq, |s| s.seq);
                    if let Ok(i) = found {
                        track.samples[i].result = Ok(ms);
                        track.samples[i].late = true;
                    }
                    track.stats = stats;
                    changed = true;
                }
                Message::Failed(reason) => {
                    self.end();
                    self.phase = Phase::Failed(reason);
                }
                Message::Finished => self.stop(),
            }
        }
        if changed {
            self.settle();
        }
        // Also after a stop, as the last results are only then final.
        if let Ok(archive) = self.archive.try_lock()
            && archive.searches != self.searches
        {
            self.faults.clone_from(&archive.faults);
            self.searches = archive.searches;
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
        for track in &mut self.tracks {
            track.waiting.clear();
        }
    }

    /// How many pings it stopped after by itself, if it did.
    pub fn finished(&self) -> Option<u64> {
        let stats = &self.tracks[0].stats;
        let done = |count: &u64| stats.sent + stats.not_sent >= *count;
        self.config.count.filter(done)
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

    /// Take the newest results into account for what is known about each ping.
    fn settle(&mut self) {
        self.revision += 1;
        let hosts = &self.tracks[0].samples;
        // Until there are enough, each one changes what is usual.
        let few = self.tracks.iter().any(|t| t.samples.len() <= 40);
        // Those whose result is new, and the pings to others at the same time.
        let recent = (self.until_final() + 5 * self.config.interval).as_secs_f64();
        let recent = hosts.last().map_or(0.0, |s| s.sent - recent);
        let first = hosts.partition_point(|s| s.sent < recent);
        let half = self.tracks[0].interval.as_secs_f64() / 2.0;
        let from = match hosts.get(first) {
            Some(sample) if !few => sample.sent - half,
            _ => f64::MIN,
        };
        stretches::settle(&mut self.tracks, from);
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

    /// All pings of the track that is shown as text, for the clipboard.
    pub fn as_text(&self) -> String {
        let mut text = format!("Ping {}", self.title());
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
        Self::recorded_with(Config::default(), host, latencies)
    }

    #[cfg(test)]
    pub fn recorded_with(config: Config, host: &str, latencies: &[Option<f32>]) -> Self {
        let interval = config.interval;
        let age = interval * latencies.len() as u32;
        let started = ZonedDateTime::now()
            .checked_sub(SignedDuration::try_from(age).unwrap())
            .unwrap();
        let epoch = Instant::now() - age;
        let mut session = Self::idle(host.to_owned(), config, epoch, started);
        session.phase = Phase::Running;
        let target = Target::new(host, "93.184.215.14".parse().unwrap());
        session.tracks = vec![Track::of(&target, interval)];
        lock(&session.archive).add_targets(&[target]);
        for (i, latency) in latencies.iter().enumerate() {
            session.record(i as f64 * interval.as_secs_f64(), *latency);
        }
        stretches::settle(&mut session.tracks, f64::MIN);
        session
    }

    /// Several targets that were pinged at the same moments, hosts first.
    #[cfg(test)]
    pub fn recorded_all(results: &[(Target, Vec<Option<f32>>)]) -> Self {
        let mut session = Self::recorded("", &vec![None; results[0].1.len()]);
        let (targets, _): (Vec<_>, Vec<_>) = results.iter().cloned().unzip();
        let second = session.config.interval;
        session.tracks = targets.iter().map(|t| Track::of(t, second)).collect();
        let names = targets.iter().filter(|t| t.hop_number().is_none());
        session.host = names.map(|t| t.host.as_str()).collect::<Vec<_>>().join(" ");
        *lock(&session.archive) = Archive::default();
        lock(&session.archive).add_targets(&targets);
        for (track, (target, latencies)) in results.iter().enumerate() {
            session.shown = track;
            let entry = |(i, latency): (usize, &Option<f32>)| {
                Entry::Probe(lagtective_core::Probe {
                    seq: i as u64 + 1,
                    time: session.clock(i as f64).timestamp(),
                    result: match latency {
                        Some(ms) => ProbeResult::Reply {
                            from: target.address,
                            rtt: Duration::from_secs_f32(ms / 1000.0),
                            ttl: None,
                            late: false,
                        },
                        None => ProbeResult::Lost { certain: true },
                    },
                })
            };
            let entries = latencies.iter().enumerate().map(entry).collect();
            lock(&session.archive).add(track, entries);
            for (i, latency) in latencies.iter().enumerate() {
                session.record(i as f64, *latency);
            }
        }
        // One target after the other is not how they come in otherwise.
        let mut archive = lock(&session.archive);
        archive.faults = find_faults(&archive.log);
        archive.searches += 1;
        drop(archive);
        session.shown = 0;
        stretches::settle(&mut session.tracks, f64::MIN);
        session
    }

    #[cfg(test)]
    pub fn record(&mut self, sent: f64, latency: Option<f32>) {
        self.record_result(
            sent,
            Ok(match latency {
                Some(ms) => lagtective_core::Outcome::Reply {
                    from: self.address.unwrap(),
                    rtt: Duration::from_secs_f32(ms / 1000.0),
                    ttl: None,
                    bytes: 56,
                },
                None => lagtective_core::Outcome::TimedOut,
            }),
        );
    }

    #[cfg(test)]
    pub fn record_result(&mut self, sent: f64, result: std::io::Result<lagtective_core::Outcome>) {
        // Make it something that already happened.
        let latest = Instant::now() - Duration::from_secs_f64(sent);
        self.epoch = self.epoch.min(latest);
        let time = self.clock(sent).timestamp();
        let track = &mut self.tracks[self.shown];
        track.stats.record(&result);
        let seq = track.samples.len() as u64 + 1;
        track.add(seq, (sent, time), read(&ProbeResult::from(&result)));
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// For example "25 Dec 2026, 18:29–19:40 · 3 outages, longest 2 min 5 s".
fn describe(start: &ZonedDateTime, end: &ZonedDateTime, faults: &[Fault], others: usize) -> String {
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
    let outages = faults.iter().filter(|f| f.shared).map(|f| f.duration);
    text += &match (outages.clone().count(), outages.max().map(format_span)) {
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

/// The runs to show of each target, and how many targets are left out.
fn choose_tracks(log: &Log) -> (Vec<Vec<&Run>>, usize) {
    let pings = |runs: &[&Run]| runs.iter().map(|run| run.probes.len()).sum::<usize>();
    let mut tracks: Vec<Vec<&Run>> = Vec::new();
    for run in &log.runs {
        let target = &run.start.target;
        // The address of a host can change. Another router is another router.
        let same = |runs: &Vec<&Run>| {
            let known = &runs[0].start.target;
            known.host == target.host
                && (target.hop_number().is_none() || known.address == target.address)
        };
        match tracks.iter_mut().find(|runs| same(runs)) {
            Some(runs) => runs.push(run),
            None => tracks.push(vec![run]),
        }
    }
    tracks.retain(|runs| pings(runs) > 0);
    let count = tracks.len();
    let (mut routers, mut hosts): (Vec<_>, Vec<_>) = tracks
        .into_iter()
        .partition(|runs| runs[0].start.target.hop_number().is_some());
    // The log can end between the pings of two hosts, so a few less is as many.
    let most = hosts.iter().map(|runs| pings(runs)).max().unwrap_or(0);
    let first = hosts.iter().position(|runs| pings(runs) * 10 >= most * 9);
    if let Some(first) = first {
        let first = hosts.remove(first);
        hosts.sort_by_key(|runs| std::cmp::Reverse(pings(runs)));
        hosts.insert(0, first);
    }
    hosts.truncate(MAX_TRACKS - routers.len().min(MAX_TRACKS / 2));
    routers.truncate(MAX_TRACKS - hosts.len());
    hosts.append(&mut routers);
    let others = count - hosts.len();
    (hosts, others)
}

/// The probes of all runs, with times relative to `first`.
fn read_track(runs: &[&Run], first: Timestamp) -> Track {
    let start = &runs[0].start;
    let mut track = Track::of(&start.target, start.interval);
    let mut runs = runs.to_vec();
    runs.sort_by_key(|run| run.start.time);
    for run in runs {
        track.address = Some(run.start.target.address);
        track.interval = run.start.interval;
        for probe in &run.probes {
            if probe.result == ProbeResult::Unfinished {
                continue;
            }
            track.stats.add(&probe.result);
            // The graph needs times that only go up, even if the clock was
            // set back.
            let sent = probe.time.duration_since(first).as_secs_f64();
            let sent = track.samples.last().map_or(sent, |s| s.sent.max(sent));
            let seq = track.samples.len() as u64 + 1;
            track.add(seq, (sent, probe.time), read(&probe.result));
            if let (ProbeResult::Reply { late: true, .. }, Some(sample)) =
                (&probe.result, track.samples.last_mut())
            {
                sample.late = true;
            }
        }
    }
    track
}

/// What the background threads of a session share.
struct Worker {
    stop: Arc<AtomicBool>,
    tx: Sender<Message>,
    archive: Arc<Mutex<Archive>>,
    config: Config,
    family: Family,
    /// Whether to look for the routers on the way.
    routers: bool,
    /// Whether any host has replied yet.
    answered: AtomicBool,
    /// The routers were found, and are pinged now.
    pinging_routers: AtomicBool,
    ctx: egui::Context,
}

impl Worker {
    fn send(&self, message: Message) {
        // This only fails once the session is gone, and then `stop` is set.
        _ = self.tx.send(message);
        self.ctx.request_repaint();
    }

    fn work(&self, hosts: &[String]) {
        let mut targets = Vec::new();
        for host in hosts {
            let Ok(address) = lagtective_core::resolve(host, self.family) else {
                return self.send(Message::Failed(self.why_not_found(host)));
            };
            targets.push((Target::new(host, address.ip()), address));
        }
        let addresses = targets.iter().map(|(target, _)| target.address);
        self.send(Message::Resolved(addresses.collect()));

        let start = Instant::now();
        thread::scope(|scope| {
            if self.routers {
                scope.spawn(|| self.ping_routers(&targets, start));
            }
            let mut errors = self.ping(&targets, &self.config);
            // After enough pings the routers stop by themselves, so that their
            // last ones get a result too. Without the hosts they are of no use.
            if !errors.is_empty() || !self.pinging_routers.load(Ordering::Relaxed) {
                self.stop.store(true, Ordering::Relaxed);
            }
            if errors.len() == targets.len() {
                let e = errors.swap_remove(0);
                self.send(Message::Failed(format!("Couldn’t start pinging: {e}")));
            }
        });
        let mut archive = lock(&self.archive);
        archive.ended = true;
        if let Some(file) = archive.file.take()
            && let Err(problem) = file.close()
        {
            archive.fail(problem);
        }
        drop(archive);
        // If it was stopped or failed, nobody listens any more.
        self.send(Message::Finished);
    }

    fn why_not_found(&self, host: &str) -> String {
        let version = match self.family {
            Family::V4 => "IPv4",
            Family::V6 => "IPv6",
            Family::Any => "",
        };
        if !version.is_empty() && lagtective_core::resolve(host, Family::Any).is_ok() {
            return format!("“{host}” has no {version} address. Change that in the settings.");
        }
        format!("Couldn’t find “{host}”. Check the spelling and your connection.")
    }

    /// Find the routers on the way to the first host, and ping them as well.
    fn ping_routers(&self, hosts: &[(Target, SocketAddr)], start: Instant) {
        let mut tries = 0;
        let mut routers = loop {
            let routers = find_path(hosts[0].1, &self.stop);
            tries += 1;
            // If the connection is down now, more can be found later. But some
            // hosts never answer.
            if self.answered.load(Ordering::Relaxed) || (tries >= 3 && !routers.is_empty()) {
                break routers;
            }
            if !self.wait_until(Instant::now() + RETRY) {
                return;
            }
        };
        routers.retain(|router| hosts.iter().all(|(host, _)| host.address != router.address));
        // Ping them at the same moments as the hosts, to compare them.
        let interval = self.config.interval;
        let rounds = (start.elapsed().as_secs_f64() / interval.as_secs_f64()).ceil();
        // And end with them.
        let left = |count: u64| count.saturating_sub(rounds as u64);
        let config = Config {
            count: self.config.count.map(left),
            ..self.config.clone()
        };
        if routers.is_empty()
            || config.count == Some(0)
            || !self.wait_until(start + interval.mul_f64(rounds))
        {
            return;
        }
        self.pinging_routers.store(true, Ordering::Relaxed);
        self.send(Message::Routers(routers.clone()));
        let address = |router: Target| {
            let address = (router.address, 0).into();
            (router, address)
        };
        let routers: Vec<_> = routers.into_iter().map(address).collect();
        // One that cannot be pinged just has no results.
        self.ping(&routers, &config);
    }

    /// Returns false if the session was stopped before.
    fn wait_until(&self, time: Instant) -> bool {
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return false;
            }
            let left = time.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            thread::sleep(left.min(Duration::from_millis(20)));
        }
    }

    /// Ping until stopped, or often enough. Returns the errors of those that
    /// failed.
    fn ping(&self, targets: &[(Target, SocketAddr)], config: &Config) -> Vec<io::Error> {
        let (names, addresses): (Vec<_>, Vec<_>) = targets.iter().cloned().unzip();
        let first = lock(&self.archive).add_targets(&names);
        let mut recorders = Vec::new();
        for (i, target) in names.iter().enumerate() {
            let (recorder, start) = Recorder::start(target, config);
            lock(&self.archive).add(first + i, vec![start]);
            recorders.push((Some(recorder), Stats::default()));
        }
        let mut errors = Vec::new();
        lagtective_core::run_many(&addresses, config, &self.stop, |i, step| {
            let track = first + i;
            let (recorder, stats) = &mut recorders[i];
            let event = match step {
                Step::Event(event) => event,
                Step::Ended(result) => {
                    let reason = match &result {
                        Ok(_) if self.stop.load(Ordering::Relaxed) => "stopped".to_owned(),
                        Ok(_) => "count reached".to_owned(),
                        Err(e) => format!("error: {e}"),
                    };
                    if let Some(recorder) = recorder.take() {
                        lock(&self.archive).add(track, recorder.finish(stats, &reason));
                    }
                    errors.extend(result.err());
                    return;
                }
            };
            if let Some(recorder) = recorder {
                let entries = recorder.event(&event);
                if !entries.is_empty() {
                    lock(&self.archive).add(track, entries);
                }
            }
            match event {
                Event::Sent { seq, at, time } => self.send(Message::Sent(track, seq, at, time)),
                Event::Done { seq, result, .. } => {
                    stats.record(result);
                    let result = read(&ProbeResult::from(result));
                    if result.is_ok() && first == 0 {
                        self.answered.store(true, Ordering::Relaxed);
                    }
                    self.send(Message::Done(track, seq, result, stats.clone()));
                }
                Event::Late { seq, rtt, .. } => {
                    stats.record_late(rtt);
                    self.send(Message::Late(track, seq, to_ms(rtt), stats.clone()));
                }
                Event::Skipped { .. } | Event::GaveUp { .. } => {}
            }
        });
        errors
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

/// The hosts in what was typed, with a space between them.
pub fn parse_hosts(input: &str) -> String {
    let mut hosts: Vec<String> = Vec::new();
    for part in input.split(|c: char| c.is_whitespace() || c == ',') {
        let host = parse_host(part);
        if !host.is_empty() && !hosts.contains(&host) && hosts.len() < MAX_TRACKS / 2 {
            hosts.push(host);
        }
    }
    hosts.join(" ")
}

/// Find the host in whatever was typed or pasted, such as a web address.
fn parse_host(input: &str) -> String {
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
    use crate::settings::IpVersion;
    use lagtective_core::Outcome;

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
    fn finds_several_hosts() {
        for (input, hosts) in [
            ("example.com", "example.com"),
            ("1.1.1.1, 8.8.8.8  1.1.1.1", "1.1.1.1 8.8.8.8"),
            ("https://a.example/x b.example:80", "a.example b.example"),
            (" , ", ""),
        ] {
            assert_eq!(parse_hosts(input), hosts, "{input}");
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
        let mut session = idle();
        session.messages = Some(rx);
        let mut stats = Stats::default();
        let mut done = |seq, result: std::io::Result<lagtective_core::Outcome>| {
            stats.record(&result);
            let result = read(&ProbeResult::from(&result));
            tx.send(Message::Done(0, seq, result, stats.clone()))
                .unwrap();
        };
        for seq in 1..=3 {
            tx.send(Message::Sent(0, seq, Instant::now(), SystemTime::now()))
                .unwrap();
        }
        // Results can come in out of order.
        done(2, Err(std::io::Error::other("No network. See Help.")));
        done(1, Ok(Outcome::TimedOut));
        done(3, Ok(Outcome::TimedOut));
        assert_eq!(session.update(), 3);
        assert_eq!(session.losing_streak(), 1);
        stats.record_late(Duration::from_millis(1200));
        tx.send(Message::Late(0, 1, 1200.0, stats)).unwrap();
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

    fn idle() -> Session {
        let (now, config) = (ZonedDateTime::now(), Config::default());
        Session::idle("example.com".into(), config, Instant::now(), now)
    }

    fn start(settings: &Settings) -> Session {
        Session::start("127.0.0.1".into(), settings, &egui::Context::default())
    }

    /// Where the tests put a log. Each has its own.
    fn temp(name: &str) -> PathBuf {
        let name = format!("lagtective-gui-{}-{name}.csv", std::process::id());
        std::env::temp_dir().join(name)
    }

    #[test]
    fn a_saved_log_can_be_opened() {
        let path = temp("saved");
        let mut session = start(&Settings::default());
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
    fn a_host_is_shown_rather_than_a_router() {
        let path = temp("several");
        let address = "127.0.0.1".parse().unwrap();
        let file = LogFile::create(&path).unwrap();
        let targets = [Target::hop(3, address), Target::new("a.example", address)];
        for (target, count) in targets.iter().zip([5, 2]) {
            let (_, start) = Recorder::start(target, &Config::default());
            let time = start.time();
            let result = ProbeResult::Lost { certain: true };
            let probe = |seq| {
                let result = result.clone();
                Entry::Probe(lagtective_core::Probe { seq, time, result })
            };
            let entries: Vec<_> = [start].into_iter().chain((1..=count).map(probe)).collect();
            file.write(target, &entries);
        }
        file.close().unwrap();
        let session = Session::open(&path);
        std::fs::remove_file(&path).unwrap();
        let session = session.unwrap();
        assert_eq!((&*session.host, session.samples.len()), ("a.example", 2));
        let order = session.near_to_far().into_iter();
        let order: Vec<_> = order.map(|i| session.tracks[i].label()).collect();
        assert_eq!(order, ["Hop 3", "a.example"]);
    }

    #[test]
    fn outages_are_explained() {
        let hop = Target::hop(2, "10.0.0.1".parse().unwrap());
        let hosts = ["1.1.1.1", "8.8.8.8"].map(|ip| Target::new(ip, ip.parse().unwrap()));
        let [a, b] = hosts;
        let ok = Some(1.0);
        let mut session = Session::recorded_all(&[
            (a, vec![ok, None, None, ok, ok, ok, ok, None, None]),
            (b, vec![ok, None, None, ok, None, None, ok, None, None]),
            (hop, vec![ok; 9]),
        ]);
        assert_eq!(session.recent_outage(), Some((7.0, 8.0)));
        session.update();
        let faults: Vec<_> = session
            .faults()
            .map(|(a, b, f)| (a.round(), f.text(b - a)))
            .collect();
        assert_eq!(
            faults,
            [
                (1.0, "Outage of 2.0 s beyond hop 2".to_owned()),
                (4.0, "Only 8.8.8.8 was out, for 2.0 s".to_owned()),
                (7.0, "Outage of 1.0 s beyond hop 2".to_owned()),
            ]
        );
        // The search is behind, but the text already tells how long it lasted.
        for track in [0, 1] {
            session.show_track(track);
            session.record(9.0, None);
            session.record(10.0, ok);
        }
        let text = session.faults().last().map(|(a, b, f)| f.text(b - a));
        assert_eq!(text.unwrap(), "Outage of 3.0 s beyond hop 2");
        assert_eq!(session.recent_outage(), Some((7.0, 10.0)));
    }

    #[test]
    fn what_is_recent_depends_on_the_interval() {
        let config = Config {
            interval: Duration::from_secs(20),
            timeout: Duration::from_secs(3),
            ..Config::default()
        };
        let ok = Some(1.0);
        let recorded = |results: &[Option<f32>]| {
            Session::recorded_with(config.clone(), "example.com", results).recent_outage()
        };
        assert_eq!(recorded(&[ok, ok, None, None]), Some((40.0, 60.0)));
        assert_eq!(recorded(&[ok, None, None, ok, ok]), Some((20.0, 60.0)));
        assert_eq!(recorded(&[None, None, ok, ok, ok, ok, ok]), None);
    }

    /// Let it go on until it is over, however long that takes.
    fn finish(session: &mut Session) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while session.is_active() && Instant::now() < deadline {
            session.update();
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn settings_are_used_and_it_stops_by_itself() {
        let settings = Settings {
            interval: Duration::from_millis(20),
            size: 1000,
            count: Some(5),
            ..Settings::default()
        };
        let mut session = start(&settings);
        finish(&mut session);
        assert!(session.phase == Phase::Stopped);
        assert_eq!((session.samples.len(), session.finished()), (5, Some(5)));
        assert_eq!(session.interval, settings.interval);
        let archive = lock(&session.archive);
        let Some((_, Entry::Start(start))) = archive.entries.first() else {
            panic!()
        };
        assert!(start.settings.contains("interval_ms=20;"), "{start:?}");
        assert!(start.settings.contains("size=1000;"), "{start:?}");
        let stop = archive.entries.last();
        assert!(matches!(stop, Some((0, Entry::Stop { .. }))), "{stop:?}");
    }

    #[test]
    #[ignore = "needs an internet connection"]
    fn routers_stop_together_with_the_hosts() {
        let settings = Settings {
            count: Some(10),
            ..Settings::default()
        };
        let host = "1.1.1.1".to_owned();
        let mut session = Session::start(host, &settings, &egui::Context::default());
        finish(&mut session);
        assert!(session.phase == Phase::Stopped);
        assert_eq!(session.samples.len(), 10);
        assert!(session.tracks.len() > 1);
        let last = session.samples[9].sent;
        for track in &session.tracks {
            let sent = track.samples.last().map(|s| s.sent);
            assert!(sent.is_some_and(|sent| (sent - last).abs() < 0.2));
            assert!(track.samples.len() <= 10);
        }
    }

    #[test]
    fn a_host_without_the_wanted_ip_version_is_explained() {
        let settings = Settings {
            ip: IpVersion::V6,
            ..Settings::default()
        };
        let mut session = start(&settings);
        finish(&mut session);
        let Phase::Failed(reason) = &session.phase else {
            panic!()
        };
        assert!(reason.contains("has no IPv6 address"), "{reason}");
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
        let mut session = idle();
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
            tx.send(Message::Sent(0, seq, at, time)).unwrap();
            tx.send(Message::Done(0, seq, Ok(1.0), Stats::default()))
                .unwrap();
        }
        session.update();
        let gaps: Vec<_> = session.samples.iter().map(|s| s.after_gap).collect();
        assert_eq!(gaps, [false, false, true, false]);
        assert!((session.samples[3].sent - 3601.0).abs() < 0.1);
    }

    #[test]
    fn pings_loopback_and_stops() {
        let mut session = start(&Settings::default());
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
