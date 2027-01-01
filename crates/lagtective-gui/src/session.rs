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
    Conditions, Config, Entry, Event, Family, Judge, Log, LogFile, ProbeResult, Recorder, Run,
    Stats, Step, Target, Verdict, find_path, format_span, is_gap,
};
use serde::{Deserialize, Serialize};

use crate::instance::Wish;
use crate::settings::Settings;
use crate::stretches::{self, Insight};
use crate::{recordings, sound};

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

/// A moment at which the user felt lag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    /// Seconds since the session started, for the graph.
    pub at: f64,
    /// What the clock said.
    time: Timestamp,
}

/// All that another process needs to go on with the pings. The results are in
/// the recording.
#[derive(Debug, Serialize, Deserialize)]
pub struct Handover {
    pub host: String,
    pub settings: Settings,
    pub recording: PathBuf,
    /// How many pings are left, if not all.
    left: Option<u64>,
    targets: Known,
    /// Whether to go on, or only to show what is there.
    pub live: bool,
    /// What to show after that, if the program was started again.
    #[serde(default)]
    pub wish: Wish,
}

/// What is pinged, if that was found out already.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Known {
    hosts: Vec<Option<IpAddr>>,
    routers: Vec<(u8, IpAddr)>,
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
    /// The number of the last ping, and the totals, before another process
    /// handed it over.
    before: (u64, Stats),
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
            before: Default::default(),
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

    /// Whether a probe sent up to then has no result yet.
    pub fn is_waiting(&self, until: f64) -> bool {
        self.waiting.values().any(|(sent, _)| *sent <= until)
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
    /// What all pings together say, once there are any.
    pub verdict: Option<Arc<Verdict>>,
    /// In the order of time.
    pub marks: Vec<Mark>,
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
    /// Where a new recording goes.
    folder: Option<PathBuf>,
    settings: Settings,
    ctx: Option<egui::Context>,
}

/// What there is of a session on disk.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Recording {
    /// Nothing, or not all of it, as it was stopped.
    #[default]
    Off,
    /// Each ping is added to the file.
    On,
    /// The pings are over, and the file has all of them.
    Done,
}

impl Deref for Session {
    type Target = Track;

    fn deref(&self) -> &Track {
        &self.tracks[self.shown]
    }
}

/// The log of a session, and the file it is recorded in. The background threads
/// add to it, so that recording goes on while the window is hidden.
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
    /// Where to record to, once there is something to record.
    record_to: Option<PathBuf>,
    /// The recording, while it is added to.
    file: Option<LogFile>,
    /// Where it is. It stays after the end, or if the user stopped recording.
    recorded: Option<PathBuf>,
    /// How many of the entries are in it.
    in_file: usize,
    /// There is a ping in it.
    pinged: bool,
    marks: Vec<Timestamp>,
    /// Only write to the file, and keep nothing in memory.
    forget: bool,
    problem: Option<String>,
    ended: bool,
    judge: Judge,
    verdict: Option<Arc<Verdict>>,
    /// How many times a result of the first host was written to the file.
    written: u64,
}

impl Archive {
    /// Add to the recording of a session that was handed over.
    fn continued(handover: &Handover) -> Result<Self, String> {
        let file = LogFile::append(&handover.recording).map_err(|e| e.to_string())?;
        Ok(Self {
            file: Some(file),
            recorded: Some(handover.recording.clone()),
            pinged: true,
            ..Self::default()
        })
    }

    /// Returns the place of the first one.
    fn add_targets(&mut self, targets: &[Target]) -> usize {
        let first = self.targets.len();
        self.targets.extend_from_slice(targets);
        self.losing.resize(self.targets.len(), false);
        first
    }

    /// The first ones, of which the address is known now.
    fn set_targets<'a>(&mut self, targets: impl Iterator<Item = &'a Target>) {
        for (i, target) in targets.enumerate() {
            match self.targets.get_mut(i) {
                Some(known) => known.clone_from(target),
                None => _ = self.add_targets(std::slice::from_ref(target)),
            }
        }
    }

    fn add(&mut self, track: usize, entries: Vec<Entry>) {
        if entries.is_empty() {
            return;
        }
        self.write(track, &entries);
        if self.forget {
            return;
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
        self.look_at_log(false);
        // Nothing new can be found while all goes well.
        if changed {
            self.faults = find_faults(&self.log);
            self.searches += 1;
        }
    }

    fn look_at_log(&mut self, over: bool) {
        if self.judge.update(&self.log, over) || over && !self.log.runs.is_empty() {
            self.verdict = Some(Arc::new(self.judge.verdict(&self.log)));
        }
    }

    /// What the connection of this computer is like from now on.
    fn add_conditions(&mut self, time: Timestamp, conditions: Conditions) {
        if self.ended || self.targets.is_empty() {
            return;
        }
        // It is about all of them, but each line in the file has a target.
        let entry = Entry::Conditions { time, conditions };
        self.write(0, std::slice::from_ref(&entry));
        if !self.forget {
            self.log.add(&self.targets[0], entry.clone());
            self.entries.push((0, entry));
        }
    }

    fn write(&mut self, track: usize, entries: &[Entry]) {
        if let Some(path) = self.record_to.take() {
            self.record(path);
        }
        let Some(file) = &self.file else { return };
        file.write(&self.targets[track], entries);
        let problem = file.problem();
        self.in_file += entries.len();
        self.pinged |= entries.iter().any(|e| matches!(e, Entry::Probe(_)));
        // Once per moment, not once for each target.
        self.written += u64::from(track == 0);
        if let Some(problem) = problem {
            self.fail(&problem);
        }
    }

    /// Returns false if there is nothing to mark, or it was just done.
    fn mark(&mut self, time: Timestamp) -> bool {
        // A key can bounce, or be held down.
        let again = self.marks.last().is_some_and(|last| {
            time.duration_since(*last).abs() < SignedDuration::from_millis(500)
        });
        if again || self.ended || self.targets.is_empty() {
            return false;
        }
        self.marks.push(time);
        // It is about all of them, but each line in the file has a target.
        self.write(0, &[Entry::Mark { time }]);
        if !self.forget {
            self.entries.push((0, Entry::Mark { time }));
        }
        true
    }

    /// Start a recording with what there is, and go on with it.
    fn record(&mut self, path: PathBuf) {
        let made = path.parent().map_or(Ok(()), std::fs::create_dir_all);
        match made.and_then(|()| LogFile::create(&path)) {
            Ok(file) => {
                self.recorded = Some(path);
                self.in_file = 0;
                self.pinged = false;
                self.catch_up(file);
            }
            Err(e) => self.fail(&e.to_string()),
        }
    }

    /// Go on with the recording that was stopped, or else start one at `path`.
    fn resume(&mut self, path: PathBuf) {
        if self.state() != Recording::Off {
            return;
        }
        // It may have been deleted or moved meanwhile.
        match self.recorded.clone().filter(|path| path.exists()) {
            Some(path) => match LogFile::append(&path) {
                Ok(file) => self.catch_up(file),
                Err(e) => self.fail(&e.to_string()),
            },
            None => self.record(path),
        }
        if self.ended {
            self.close();
        }
    }

    /// Write what is missing in the file, and from now on also what is added.
    fn catch_up(&mut self, file: LogFile) {
        for (track, entry) in &self.entries[self.in_file..] {
            file.write(&self.targets[*track], std::slice::from_ref(entry));
            self.pinged |= matches!(entry, Entry::Probe(_));
        }
        self.in_file = self.entries.len();
        self.written += 1;
        self.problem = None;
        self.file = Some(file);
    }

    fn close(&mut self) {
        self.record_to = None;
        let Some(file) = self.file.take() else { return };
        if let Err(problem) = file.close() {
            self.fail(&problem);
        } else if !self.pinged
            && let Some(path) = self.recorded.take()
        {
            // Nobody needs an empty one.
            _ = std::fs::remove_file(path);
        }
    }

    fn end(&mut self) {
        self.ended = true;
        self.look_at_log(true);
        self.close();
    }

    fn fail(&mut self, problem: &str) {
        self.file = None;
        self.recorded = None;
        self.in_file = 0;
        self.problem = Some(format!("Couldn’t record: {problem}."));
    }

    fn state(&self) -> Recording {
        if self.file.is_some() || self.record_to.is_some() {
            Recording::On
        } else if self.ended && self.recorded.is_some() && self.in_file >= self.entries.len() {
            Recording::Done
        } else {
            Recording::Off
        }
    }
}

/// Marks lag in a session, from any thread.
#[derive(Clone)]
pub struct Marker {
    stop: Arc<AtomicBool>,
    archive: Arc<Mutex<Archive>>,
    ctx: Option<egui::Context>,
}

impl Marker {
    /// The sound tells that it was understood.
    pub fn mark(&self) {
        let now = Timestamp::now();
        // As exact as in the file.
        let now = Timestamp::from_millisecond(now.as_millisecond()).unwrap_or(now);
        if !self.stop.load(Ordering::Relaxed) && lock(&self.archive).mark(now) {
            sound::confirm();
            if let Some(ctx) = &self.ctx {
                ctx.request_repaint();
            }
        }
    }
}

/// Pings that are only written to a file, for when there is no window.
pub struct Background {
    pub marker: Marker,
    thread: Option<thread::JoinHandle<()>>,
}

impl Background {
    /// Go on with what a window did.
    pub fn start(handover: &Handover) -> Result<Self, String> {
        let archive = Archive {
            forget: true,
            ..Archive::continued(handover)?
        };
        let marker = Marker {
            stop: Arc::default(),
            archive: Arc::new(Mutex::new(archive)),
            ctx: None,
        };
        // Nobody listens to the messages.
        let (tx, _) = channel();
        let worker = Worker::new(&marker, tx, &handover.settings, handover.left);
        let (hosts, known) = (handover.host.clone(), handover.targets.clone());
        let thread = thread::spawn(move || worker.work(&hosts, known));
        Ok(Self {
            marker,
            thread: Some(thread),
        })
    }

    /// Whether it has come to an end by itself.
    pub fn is_over(&self) -> bool {
        self.thread
            .as_ref()
            .is_none_or(|thread| thread.is_finished())
    }

    /// How many marks were made here, and why something could not be written.
    pub fn state(&self) -> (usize, Option<String>) {
        let archive = lock(&self.marker.archive);
        (archive.marks.len(), archive.problem.clone())
    }

    /// Stop, and wait until everything is in the file.
    pub fn stop(&mut self) {
        self.marker.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            _ = thread.join();
        }
    }
}

fn lock(archive: &Mutex<Archive>) -> MutexGuard<'_, Archive> {
    archive.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Session {
    /// `host` is what [`parse_hosts`] made of it. Recordings go to `folder`, by
    /// themselves if the settings say so.
    pub fn start(
        host: String,
        settings: &Settings,
        folder: Option<&Path>,
        ctx: &egui::Context,
    ) -> Self {
        let config = settings.config();
        let mut session = Self::idle(host, config, Instant::now(), ZonedDateTime::now());
        session.folder = folder.map(Path::to_owned);
        if settings.record {
            lock(&session.archive).record_to = session.new_path();
        }
        session.run(settings, settings.count, Known::default(), ctx);
        session
    }

    fn run(&mut self, settings: &Settings, count: Option<u64>, known: Known, ctx: &egui::Context) {
        let (tx, rx) = channel();
        self.messages = Some(rx);
        self.ctx = Some(ctx.clone());
        self.settings = settings.clone();
        let worker = Worker::new(&self.marker(), tx, settings, count);
        let host = self.host.clone();
        thread::spawn(move || worker.work(&host, known));
    }

    /// Go on with what another process recorded.
    pub fn resume(handover: &Handover, ctx: &egui::Context) -> Result<Self, String> {
        if !handover.live {
            return Self::open(&handover.recording);
        }
        let mut entries = Vec::new();
        let mut log = Log::default();
        let read = lagtective_core::read_entries(&handover.recording, |target, entry| {
            log.add(&target, entry.clone());
            entries.push((target, entry));
        });
        read.map_err(|e| e.to_string())?;
        let config = handover.settings.config();
        let now = ZonedDateTime::now();
        let (mut runs, _) = choose_tracks(&log);
        let starts = runs.iter().flatten().map(|run| run.start.time);
        let first = starts.min().unwrap_or(now.timestamp());
        let started = first.to_zoned_datetime(TimeZone::system());
        let mut session = Self::idle(handover.host.clone(), config, Instant::now(), started);

        // The hosts as they were typed, and then the routers.
        let mut known = Known::default();
        let mut targets = Vec::new();
        for track in &mut session.tracks {
            let own = |runs: &Vec<&Run>| runs[0].start.target.host == track.name;
            if let Some(i) = runs.iter().position(own) {
                *track = read_track(&runs.remove(i), first);
            }
            known.hosts.push(track.address);
            // It gets its address when it is looked up.
            let nowhere = IpAddr::from([0; 4]);
            targets.push(Target::new(&track.name, track.address.unwrap_or(nowhere)));
        }
        runs.retain(|runs| runs[0].start.target.hop_number().is_some());
        runs.sort_by_key(|runs| runs[0].start.target.hop_number());
        for runs in &runs {
            let target = &runs[0].start.target;
            let hop = target.hop_number().unwrap_or_default();
            known.routers.push((hop, target.address));
            session.tracks.push(read_track(runs, first));
            targets.push(target.clone());
        }
        for track in &mut session.tracks {
            track.before = (track.samples.len() as u64, track.stats.clone());
        }
        stretches::settle(&mut session.tracks, f64::MIN);
        let count = session.left();
        if count == Some(0) {
            return Self::open(&handover.recording);
        }

        // On Linux the time since the start can be longer than the computer
        // was awake, so count it as sleep.
        let last = session.tracks.iter().filter_map(|t| t.samples.last());
        let last = last.map(|s| s.sent).fold(0.0, f64::max);
        let passed = now.timestamp().duration_since(first).as_secs_f64();
        session.slept = passed.max(last);

        let mut archive = Archive::continued(handover)?;
        archive.marks.clone_from(&log.marks);
        archive.add_targets(&targets);
        let place = |target: &Target| targets.iter().position(|t| t == target);
        let entries = entries.into_iter();
        // A host can have had another address before.
        let entries = entries.filter_map(|(target, entry)| Some((place(&target)?, entry)));
        archive.entries = entries.collect();
        archive.faults = find_faults(&log);
        archive.log = log;
        archive.look_at_log(false);
        archive.searches = 1;
        archive.in_file = archive.entries.len();
        *lock(&session.archive) = archive;
        session.folder = handover.recording.parent().map(Path::to_owned);
        session.run(&handover.settings, count, known, ctx);
        Ok(session)
    }

    /// Stop, and tell another process how to go on. `None` if there is no
    /// recording, which is needed for it.
    pub fn hand_over(&mut self) -> Option<Handover> {
        self.update();
        self.close();
        // If recording was stopped just now.
        self.record_now();
        let archive = lock(&self.archive);
        let routers = self
            .tracks
            .iter()
            .filter_map(|t| Some((t.hop?, t.address?)));
        Some(Handover {
            host: self.host.clone(),
            settings: self.settings.clone(),
            recording: archive.recorded.clone()?,
            left: self.left(),
            targets: Known {
                hosts: self.hosts().map(|t| t.address).collect(),
                routers: routers.collect(),
            },
            live: self.left() != Some(0),
            wish: Wish::default(),
        })
    }

    /// How many pings are still to be sent, if there is an end.
    fn left(&self) -> Option<u64> {
        let stats = &self.tracks[0].stats;
        let done = stats.sent + stats.not_sent;
        self.config.count.map(|count| count.saturating_sub(done))
    }

    /// A file for a recording of this. `None` if there is no place for it.
    fn new_path(&self) -> Option<PathBuf> {
        let folder = self.folder.as_deref()?;
        Some(recordings::new_path(folder, &self.host, &self.started))
    }

    /// Where a recording goes that is started later.
    pub fn set_folder(&mut self, folder: Option<&Path>) {
        self.folder = folder.map(Path::to_owned);
    }

    /// Record from now on, with what there is already. It may be going on.
    pub fn record_now(&self) {
        if let Some(path) = self.new_path() {
            lock(&self.archive).resume(path);
        }
    }

    /// Start or stop recording, as the user wants it. On another thread, as
    /// there can be a day of pings to write.
    pub fn set_recording(&self, on: bool, ctx: &egui::Context) {
        let (archive, path, ctx) = (self.archive.clone(), self.new_path(), ctx.clone());
        thread::spawn(move || {
            let mut archive = lock(&archive);
            match path {
                _ if !on => archive.close(),
                Some(path) => archive.resume(path),
                None => archive.fail("there is no folder for it"),
            }
            drop(archive);
            ctx.request_repaint();
        });
    }

    /// Whether it is in a file, or there is nothing to lose.
    pub fn is_safe(&self) -> bool {
        matches!(self.phase, Phase::Opened(_))
            || self.samples.is_empty()
            || lock(&self.archive).state() != Recording::Off
    }

    /// The file of the recording, or the log that was opened.
    pub fn file(&self) -> Option<PathBuf> {
        lock(&self.archive).recorded.clone()
    }

    pub fn marker(&self) -> Marker {
        Marker {
            stop: self.stop.clone(),
            archive: self.archive.clone(),
            ctx: self.ctx.clone(),
        }
    }

    fn hosts(&self) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(|t| t.hop.is_none())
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
            verdict: None,
            faults: Vec::new(),
            marks: Vec::new(),
            searches: 0,
            revision: 0,
            epoch,
            started,
            slept: 0.0,
            show_dates: false,
            messages: None,
            stop: Arc::default(),
            archive: Arc::default(),
            folder: None,
            settings: Settings::default(),
            ctx: None,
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
        lock(&session.archive).recorded = Some(path.to_owned());
        session.verdict = Some(Arc::new(Judge::read(&log)));
        session.tracks = tracks;
        session.faults = faults;
        session.take_marks(&log.marks);
        session.show_dates = show_dates;
        session.phase = Phase::Opened(summary);
        Ok(session)
    }

    fn take_marks(&mut self, marks: &[Timestamp]) {
        let started = self.started.timestamp();
        let mark = |time: &Timestamp| Mark {
            at: time.duration_since(started).as_secs_f64(),
            time: *time,
        };
        self.marks = marks.iter().map(mark).collect();
        self.marks.sort_by_key(|mark| mark.time);
        self.revision += 1;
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

    /// What is recorded, where, and how many times the file was written to. `None`
    /// for a moment while a background thread is at it.
    pub fn recording(&self) -> Option<(Recording, Option<PathBuf>, u64)> {
        let archive = self.archive.try_lock().ok()?;
        Some((archive.state(), archive.recorded.clone(), archive.written))
    }

    /// As the background thread does after the last ping.
    #[cfg(test)]
    pub fn end_log(&self) {
        lock(&self.archive).end();
    }

    /// Write one more line to the file, as a finished ping does.
    #[cfg(test)]
    pub fn write_more(&self) {
        let probe = lagtective_core::Probe {
            seq: 1,
            time: self.started.timestamp(),
            result: ProbeResult::Lost { certain: true },
        };
        lock(&self.archive).add(0, vec![Entry::Probe(probe)]);
    }

    /// Why recording failed. Reported once.
    pub fn record_problem(&self) -> Option<String> {
        self.archive.try_lock().ok()?.problem.take()
    }

    /// Stop, and wait a moment for the end of the log to be written.
    pub fn close(&mut self) {
        self.stop();
        let deadline = Instant::now() + Duration::from_secs(2);
        let is_open = || lock(&self.archive).file.is_some();
        while is_open() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Take in what the background threads reported. Returns the number of
    /// finished probes of the track that is shown.
    pub fn update(&mut self) -> usize {
        let before = self.samples.len();
        // When the first ping was sent whose result is new.
        let mut changed: Option<f64> = None;
        let mut change = |sent: f64| changed = Some(changed.map_or(sent, |c| c.min(sent)));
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
                    let track = &mut self.tracks[track];
                    track.waiting.insert(track.before.0 + seq, sent);
                }
                Message::Done(track, seq, result, stats) => {
                    let track = &mut self.tracks[track];
                    let seq = track.before.0 + seq;
                    if let Some(sent) = track.waiting.remove(&seq) {
                        change(sent.0);
                        track.add(seq, sent, result);
                        track.stats = stats.after(&track.before.1);
                    }
                }
                Message::Late(track, seq, ms, stats) => {
                    let track = &mut self.tracks[track];
                    let seq = track.before.0 + seq;
                    let found = track.samples.binary_search_by_key(&seq, |s| s.seq);
                    if let Ok(i) = found {
                        track.samples[i].result = Ok(ms);
                        track.samples[i].late = true;
                        change(track.samples[i].sent);
                    }
                    track.stats = stats.after(&track.before.1);
                }
                Message::Failed(reason) => {
                    self.end();
                    self.phase = Phase::Failed(reason);
                }
                Message::Finished => self.stop(),
            }
        }
        if let Some(first) = changed {
            self.settle(first);
        }
        // Also after a stop, as the last results are only then final.
        let archive = self.archive.clone();
        if let Ok(archive) = archive.try_lock() {
            if archive.searches != self.searches {
                self.faults.clone_from(&archive.faults);
                self.searches = archive.searches;
            }
            // That of an opened log does not come from there.
            if archive.verdict.is_some() {
                self.verdict.clone_from(&archive.verdict);
            }
            if archive.marks.len() > self.marks.len() {
                self.take_marks(&archive.marks);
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

    /// Whether the routers may still be found.
    pub fn looks_for_routers(&self) -> bool {
        let found = self.tracks.iter().any(|t| t.hop.is_some());
        self.settings.routers && !found && self.is_active() && self.now() < 20.0
    }

    /// When the ping was sent that left at this time, in seconds since the start.
    pub fn seconds_at(&self, time: Timestamp) -> f64 {
        // Not worked out from the time, as the clock can have been changed.
        let near = self.samples.partition_point(|s| s.time < time);
        let near = near.saturating_sub(1)..(near + 1).min(self.samples.len());
        let apart = |s: &&Sample| s.time.duration_since(time).abs();
        let nearest = self.samples[near].iter().min_by_key(apart);
        nearest.map_or(0.0, |s| s.sent)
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
    /// The first of those was sent at `changed`.
    fn settle(&mut self, changed: f64) {
        self.revision += 1;
        let hosts = &self.tracks[0].samples;
        // Until there are enough, each one changes what is usual.
        let few = self.tracks.iter().any(|t| t.samples.len() <= 40);
        // Those whose result is new, and the pings to others at the same time.
        let recent = (self.until_final() + 5 * self.config.interval).as_secs_f64();
        let recent = hosts.last().map_or(0.0, |s| s.sent - recent).min(changed);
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
        self.time_text(sample.time)
    }

    /// The same for a mark.
    pub fn time_of_mark(&self, mark: &Mark) -> String {
        self.time_text(mark.time)
    }

    fn time_text(&self, time: Timestamp) -> String {
        let format = if self.show_dates {
            "%-d %b %H:%M:%S"
        } else {
            "%H:%M:%S"
        };
        self.zoned(time).strftime(format).to_string()
    }

    fn zoned(&self, time: Timestamp) -> ZonedDateTime {
        let zone = self.started.time_zone().clone();
        time.to_zoned_datetime(zone)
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
        let date = |time| self.zoned(time).strftime("%Y-%m-%d %H:%M:%S %:z");
        let mut marks = self.marks.iter().peekable();
        let mut mark_until = |time: Option<Timestamp>| {
            let mut lines = String::new();
            while let Some(mark) = marks.next_if(|m| time.is_none_or(|time| m.time < time)) {
                let answer = stretches::plain(&stretches::answer(self, mark));
                lines += &format!("{}\tLag marked. {answer}\n", date(mark.time));
            }
            lines
        };
        for sample in &self.samples {
            text += &mark_until(Some(sample.time));
            let time = date(sample.time);
            let result = match &sample.result {
                Ok(ms) if sample.late => format!("{ms:.3} ms, late"),
                Ok(ms) => format!("{ms:.3} ms"),
                Err(missing) => missing.detail(),
            };
            text += &format!("{time}\t{result}\n");
        }
        text += &mark_until(None);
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
        archive.judge = Judge::default();
        archive.look_at_log(true);
        session.verdict.clone_from(&archive.verdict);
        drop(archive);
        session.shown = 0;
        stretches::settle(&mut session.tracks, f64::MIN);
        session
    }

    /// As if lag was marked so many seconds after the start.
    #[cfg(test)]
    pub fn mark_at(&mut self, at: f64) {
        let time = self.clock(at).timestamp();
        assert!(lock(&self.archive).mark(time));
        self.update();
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
    ctx: Option<egui::Context>,
}

impl Worker {
    fn new(marker: &Marker, tx: Sender<Message>, settings: &Settings, count: Option<u64>) -> Self {
        Self {
            stop: marker.stop.clone(),
            tx,
            archive: marker.archive.clone(),
            config: Config {
                count,
                ..settings.config()
            },
            family: settings.family(),
            routers: settings.routers,
            answered: AtomicBool::new(false),
            pinging_routers: AtomicBool::new(false),
            ctx: marker.ctx.clone(),
        }
    }

    fn send(&self, message: Message) {
        // This only fails once the session is gone, and then `stop` is set.
        _ = self.tx.send(message);
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
    }

    /// `known` is empty unless this goes on with what was pinged before.
    fn work(&self, hosts: &str, known: Known) {
        self.ping_all(hosts, known);
        lock(&self.archive).end();
        // If it was stopped or failed, nobody listens any more.
        self.send(Message::Finished);
    }

    fn ping_all(&self, hosts: &str, known: Known) {
        let mut targets = Vec::new();
        for (i, host) in hosts.split_whitespace().enumerate() {
            // An address with a network card is more than what is known.
            let address = known.hosts.get(i).copied().flatten();
            let address = match address.filter(|_| !host.contains('%')) {
                Some(address) => Ok((address, 0).into()),
                None => lagtective_core::resolve(host, self.family),
            };
            let Ok(address) = address else {
                return self.send(Message::Failed(self.why_not_found(host)));
            };
            targets.push((Target::new(host, address.ip()), address));
        }
        let addresses = targets.iter().map(|(target, _)| target.address);
        self.send(Message::Resolved(addresses.collect()));
        let routers = known.routers.iter();
        let routers: Vec<_> = routers.map(|(hop, ip)| Target::hop(*hop, *ip)).collect();
        // In the order of the tracks, which are there already when it goes on.
        lock(&self.archive).set_targets(targets.iter().map(|t| &t.0).chain(&routers));

        let start = Instant::now();
        thread::scope(|scope| {
            if self.routers {
                scope.spawn(|| match routers.is_empty() {
                    true => self.find_routers(&targets, start),
                    // Those that are known are pinged from the start.
                    false => self.ping_routers(routers, targets.len(), &self.config),
                });
            }
            let mut errors = lagtective_core::watch_during(
                targets[0].0.address,
                |time, conditions| lock(&self.archive).add_conditions(time, conditions),
                || self.ping(&targets, 0, &self.config),
            );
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
    fn find_routers(&self, hosts: &[(Target, SocketAddr)], start: Instant) {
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
        self.send(Message::Routers(routers.clone()));
        let first = lock(&self.archive).add_targets(&routers);
        self.ping_routers(routers, first, &config);
    }

    /// Ping routers along with the hosts. `first` is the place of the first.
    fn ping_routers(&self, routers: Vec<Target>, first: usize, config: &Config) {
        self.pinging_routers.store(true, Ordering::Relaxed);
        let address = |router: Target| {
            let address = (router.address, 0).into();
            (router, address)
        };
        let routers: Vec<_> = routers.into_iter().map(address).collect();
        // One that cannot be pinged just has no results.
        self.ping(&routers, first, config);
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

    /// Ping until stopped, or often enough. `first` is the place of the first
    /// target. Returns the errors of those that failed.
    fn ping(
        &self,
        targets: &[(Target, SocketAddr)],
        first: usize,
        config: &Config,
    ) -> Vec<io::Error> {
        let (names, addresses): (Vec<_>, Vec<_>) = targets.iter().cloned().unzip();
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
        Session::start(
            "127.0.0.1".into(),
            settings,
            None,
            &egui::Context::default(),
        )
    }

    /// Where the tests put a log. Each has its own.
    fn temp(name: &str) -> PathBuf {
        let name = format!("lagtective-gui-{}-{name}.csv", std::process::id());
        std::env::temp_dir().join(name)
    }

    #[test]
    fn recording_can_be_stopped_and_goes_on_without_a_hole() {
        let dir = temp("paused").with_extension("");
        let ctx = egui::Context::default();
        let settings = Settings {
            interval: Duration::from_millis(50),
            routers: false,
            record: false,
            ..Settings::default()
        };
        let mut session = Session::start("127.0.0.1".into(), &settings, Some(&dir), &ctx);
        let pings = |session: &mut Session, count: usize| {
            wait_for("pings", || {
                session.update();
                session.samples.len() >= count
            });
        };
        let state = |session: &Session| lock(&session.archive).state();
        pings(&mut session, 3);
        assert_eq!((state(&session), files(&dir)), (Recording::Off, 0));
        assert!(!session.is_safe());

        session.set_recording(true, &ctx);
        wait_for("recording", || state(&session) == Recording::On);
        session.set_recording(false, &ctx);
        wait_for("stop", || state(&session) == Recording::Off);
        let path = session.file().unwrap();
        let part = Session::open(&path).unwrap().samples.len();
        assert!(part >= 3);
        pings(&mut session, part + 3);
        assert_eq!(Session::open(&path).unwrap().samples.len(), part);

        // It gets what it missed, in the same file, also once the pings are over.
        session.record_now();
        pings(&mut session, part + 6);
        session.set_recording(false, &ctx);
        wait_for("stop", || state(&session) == Recording::Off);
        pings(&mut session, part + 12);
        session.close();
        wait_for("end", || lock(&session.archive).ended);
        assert!(!session.is_safe());
        session.record_now();
        assert_eq!(state(&session), Recording::Done);
        assert!(session.is_safe() && session.record_problem().is_none());

        let text = std::fs::read_to_string(&path).unwrap();
        let opened = Session::open(&path).unwrap();
        assert_eq!(files(&dir), 1);
        assert!(text.contains(",stop,"), "{text}");
        assert_eq!(opened.host, "127.0.0.1");
        let sent: Vec<_> = opened.samples.iter().map(|s| s.seq).collect();
        let all: Vec<_> = (1..=sent.len() as u64).collect();
        assert_eq!(sent, all);
        assert!(sent.len() >= part + 12);
        let Phase::Opened(summary) = &opened.phase else {
            panic!()
        };
        assert!(summary.contains("No outages"), "{summary}");

        // One that was deleted is written again as a whole.
        std::fs::remove_file(&path).unwrap();
        lock(&session.archive).in_file -= 1;
        session.record_now();
        let again = Session::open(&session.file().unwrap()).unwrap();
        assert_eq!(again.samples.len(), sent.len());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "no {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn files(dir: &Path) -> usize {
        std::fs::read_dir(dir).map_or(0, Iterator::count)
    }

    /// From a window to the tray and back, but in one process.
    #[test]
    fn pings_can_be_handed_over() {
        let dir = temp("handover").with_extension("");
        let ctx = egui::Context::default();
        let settings = Settings {
            interval: Duration::from_millis(50),
            count: Some(60),
            routers: false,
            ..Settings::default()
        };
        let mut first = Session::start("127.0.0.1".into(), &settings, Some(&dir), &ctx);
        wait_for("pings", || {
            first.update();
            first.samples.len() >= 10
        });
        // Stopped at the last moment, but the other one needs all of it.
        lock(&first.archive).close();
        first.marker().mark();
        // The key is still down.
        first.marker().mark();
        let handover = first.hand_over().unwrap();
        assert!(!first.is_active() && handover.live);
        let sent = first.samples.len() as u64;
        assert_eq!(handover.left, Some(60 - sent));

        let text = ron::to_string(&handover).unwrap();
        let handover: Handover = ron::from_str(&text).unwrap();
        let mut background = Background::start(&handover).unwrap();
        thread::sleep(Duration::from_millis(550));
        background.marker.mark();
        assert_eq!(background.state(), (1, None));
        assert!(!background.is_over());
        background.stop();
        background.marker.mark();
        assert_eq!(background.state().0, 1);
        // Nothing stays in memory.
        assert!(lock(&background.marker.archive).entries.is_empty());

        let mut second = Session::resume(&handover, &ctx).unwrap();
        let there = second.samples.len();
        assert!(there as u64 > sent + 5, "{there} after {sent}");
        assert!(second.is_active());
        wait_for("end", || {
            second.update();
            !second.is_active()
        });
        second.close();
        second.update();
        assert_eq!(second.finished(), Some(60));
        assert_eq!((second.stats.sent, second.samples.len()), (60, 60));
        assert_eq!(second.marks.len(), 2);
        let in_order = |a: &Sample, b: &Sample| a.sent < b.sent && a.seq < b.seq;
        assert!(second.samples.windows(2).all(|s| in_order(&s[0], &s[1])));

        let log = Session::open(&second.file().unwrap()).unwrap();
        assert_eq!((log.samples.len(), log.marks.len()), (60, 2));
        assert_eq!(files(&dir), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nothing_is_recorded_without_pings() {
        let dir = temp("nothing").with_extension("");
        let ctx = egui::Context::default();
        let host = "no such host.invalid".replace(' ', "-");
        let mut session = Session::start(host, &Settings::default(), Some(&dir), &ctx);
        wait_for("failure", || {
            session.update();
            matches!(session.phase, Phase::Failed(_))
        });
        assert_eq!(files(&dir), 0);
        // And a mark is not made without one either.
        session.marker().mark();
        session.update();
        assert!(session.marks.is_empty());
        _ = std::fs::remove_dir_all(&dir);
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
        let mut session = Session::start(host, &settings, None, &egui::Context::default());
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
    fn recording_where_it_is_not_possible_is_reported() {
        let file = temp("no-folder");
        std::fs::write(&file, "").unwrap();
        let mut session = Session::recorded("example.com", &[Some(1.0)]);
        session.set_folder(Some(&file));
        session.record_now();
        std::fs::remove_file(&file).unwrap();
        assert!(session.record_problem().is_some());
        assert!(session.file().is_none());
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
