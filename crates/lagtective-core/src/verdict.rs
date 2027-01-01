//! Works out from all pings where the connection has a problem, and how sure
//! that is.
//!
//! Pings to a host pass the routers before it, so trouble on the way shows up
//! at everything behind it and at nothing before it. Only what at least two
//! pings show at the same moment counts as evidence. A router can be slow to
//! answer, or ignore pings, while it passes on others at full speed, so what
//! only a router shows is no trouble at all.

use std::collections::VecDeque;
use std::time::Duration;

use jiff::Timestamp;

use crate::analysis::Log;
use crate::conditions::{Conditions, Link};
use crate::record::ProbeResult;
use crate::{Target, format_span};

/// A ping is slow if it takes this many ms longer than usual,
const LEAST: f32 = 5.0;
/// and this many times the usual deviation.
const DEVIATIONS: f32 = 4.0;
/// Less than this, in ms, is listed but is no problem. It is a little more than
/// one picture at 60 per second, so nobody can see it in a game.
pub const NOTICEABLE: f32 = 20.0;
/// What is usual comes from this many pings before,
const HISTORY: usize = 300;
/// at least this many,
const ENOUGH: usize = 30;
/// and is worked out again after this many.
const RENEW: usize = 10;
/// Moments in a block. The blocks show if a connection stays slow.
const BLOCK: usize = 60;
/// An episode that this many moments place the same way is no coincidence.
const LONG: usize = 5;
/// Chance that is accepted that a result is a coincidence.
const DOUBT: f64 = 0.05;
/// Routers that ignore more pings than this, while the hosts answer, are not
/// used to place a loss.
const IGNORED: f64 = 0.05;
/// The same for the place. Stricter, as it is looked at again with every ping,
/// and each look is another chance for a coincidence.
const DOUBT_PLACE: f64 = 0.01;
/// Loss is ruled out down to this share.
const LEAST_LOSS: f64 = 0.01;
/// What only one ping shows is normal if it is rarer than once in this many
/// moments.
const RARE: u64 = 200;

/// Jitter in ms below which a connection is steady. A rule of thumb.
const STEADY: f64 = 10.0;
/// Jitter in ms from which calls suffer, by Microsoft's measure for them, which
/// is the same average. For games no limit is proven.
const UNEVEN: f64 = 30.0;

/// How good the jitter is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Steadiness {
    Steady,
    Fairly,
    Uneven,
}

/// A part of the way, between two routers. Without `after` it begins at this
/// computer, and without `before` it ends at the hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stretch {
    pub after: Option<u8>,
    pub before: Option<u8>,
}

impl Stretch {
    /// Whether the other one is a part of this one.
    fn contains(self, other: Self) -> bool {
        let end = |hop: Option<u8>| hop.unwrap_or(u8::MAX);
        self.after.unwrap_or(0) <= other.after.unwrap_or(0) && end(other.before) <= end(self.before)
    }

    /// "Hop 1 to hop 2"
    pub fn name(self) -> String {
        match (self.after, self.before) {
            (None, None) => "The whole way".to_owned(),
            (None, Some(hop)) => format!("To hop {hop}"),
            (Some(after), Some(before)) => format!("Hop {after} to hop {before}"),
            (Some(hop), None) => format!("Beyond hop {hop}"),
        }
    }

    /// "between hop 1 and hop 2"
    fn place(self) -> String {
        match (self.after, self.before) {
            (None, None) => "somewhere on the way".to_owned(),
            (None, Some(hop)) => format!("before hop {hop}"),
            (Some(after), Some(before)) => format!("between hop {after} and hop {before}"),
            (Some(hop), None) => format!("beyond hop {hop}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Pings took longer than usual for a moment.
    Spike,
    Loss,
    /// Pings took longer than at the best time, for minutes.
    Slow,
}

/// Trouble in one or more moments that follow each other.
#[derive(Debug, Clone)]
pub struct Episode {
    pub kind: Kind,
    /// When its first ping was sent, and its last.
    pub start: Timestamp,
    pub end: Timestamp,
    /// The longest delay that it added, in ms.
    pub delay: f32,
    moments: usize,
    /// Where it was, by how many moments. `None` if they do not tell.
    places: Vec<(Option<Stretch>, usize)>,
    /// The only host that had it, while another one had not, or while there was
    /// no other ping to confirm it.
    alone: Option<usize>,
}

impl Episode {
    /// What more than half of its moments say, of those that say anything, and
    /// how many that are.
    fn most(&self) -> Option<(Stretch, usize)> {
        let told = self.places.iter().filter_map(|(p, n)| Some(((*p)?, *n)));
        let all: usize = told.clone().map(|(_, n)| n).sum();
        let most = told.max_by_key(|(_, n)| *n);
        most.filter(|(_, n)| n * 2 > all)
    }

    fn place(&self) -> Option<Stretch> {
        Some(self.most()?.0)
    }

    fn matters(&self) -> bool {
        self.kind == Kind::Loss || self.delay >= NOTICEABLE
    }

    /// Whether it places itself, without others like it.
    fn is_long(&self) -> bool {
        self.most().is_some_and(|(_, moments)| moments >= LONG)
    }
}

/// What is known about one target.
struct Track {
    target: Target,
    interval: Duration,
    /// Its runs in the log.
    runs: Vec<usize>,
    /// The next probe: which of the runs, and which one in it.
    next: (usize, usize),
    /// The last latencies, in ms.
    recent: VecDeque<f32>,
    /// Usual latency, and how much more is slow.
    usual: Option<(f32, f32)>,
    since_usual: usize,
    /// The latencies of this block.
    block: Vec<f32>,
    /// The latency of the last reply, if the one before had one too.
    last: Option<f32>,
    /// Sum and number of the changes from one reply to the next.
    changes: (f64, u64),
    /// Of a host: pings that got lost, and all.
    lost: (u64, u64),
    /// Of a router: pings it ignored while a host answered, and all those.
    ignored: (u64, u64),
}

impl Track {
    fn is_host(&self) -> bool {
        self.target.hop_number().is_none()
    }

    /// A loss at a router that often ignores pings says nothing.
    fn is_reliable(&self) -> bool {
        let (ignored, all) = self.ignored;
        ignored as f64 <= (all as f64 * IGNORED).max(if all < 20 { 0.0 } else { 1.0 })
    }

    fn learn(&mut self, ms: f32) {
        if self.recent.len() == HISTORY {
            self.recent.pop_front();
        }
        self.recent.push_back(ms);
        self.since_usual += 1;
        if self.recent.len() >= ENOUGH && (self.usual.is_none() || self.since_usual >= RENEW) {
            let mut values: Vec<_> = self.recent.iter().copied().collect();
            let usual = median(&mut values);
            for value in &mut values {
                *value = (*value - usual).abs();
            }
            let limit = LEAST.max(DEVIATIONS * median(&mut values));
            self.usual = Some((usual, limit));
            self.since_usual = 0;
        }
    }
}

/// The pings that left at the same time.
struct Moment {
    time: Timestamp,
    /// By track: nothing known, lost, or the latency in ms.
    results: Vec<(usize, Option<f32>)>,
}

/// The middle latencies of a block of moments, by track.
struct Block {
    start: Timestamp,
    end: Timestamp,
    medians: Vec<(usize, f32)>,
}

/// Follows a log while it grows. Every entry is only looked at once, so that
/// this costs as little after a day as in the first minute.
#[derive(Default)]
pub struct Judge {
    tracks: Vec<Track>,
    runs: usize,
    /// Moments that wait until it is known what is usual.
    held: Vec<Moment>,
    episodes: Vec<Episode>,
    /// Whether the last moment was part of the last episode.
    open: bool,
    /// When the last moment was.
    last: Option<Timestamp>,
    blocks: Vec<Block>,
    in_block: usize,
    /// Moments with a result of every host, and those in which all were lost.
    moments: u64,
    lost: u64,
    /// Time covered by pings, in seconds.
    covered: f64,
}

impl Judge {
    /// Everything about a log that will not grow.
    pub fn read(log: &Log) -> Verdict {
        let mut judge = Self::default();
        judge.update(log, true);
        judge.verdict(log)
    }

    /// Look at what is new in the log. Unless it is `over`, the last moments
    /// wait until the results of all targets are there. Returns whether there
    /// was anything.
    pub fn update(&mut self, log: &Log, over: bool) -> bool {
        for (i, run) in log.runs.iter().enumerate().skip(self.runs) {
            let known = self
                .tracks
                .iter_mut()
                .find(|t| t.target == run.start.target);
            match known {
                Some(track) => {
                    track.runs.push(i);
                    track.interval = run.start.interval;
                }
                None => self.tracks.push(Track {
                    target: run.start.target.clone(),
                    interval: run.start.interval,
                    runs: vec![i],
                    next: (0, 0),
                    recent: VecDeque::new(),
                    usual: None,
                    since_usual: 0,
                    block: Vec::new(),
                    last: None,
                    changes: (0.0, 0),
                    lost: (0, 0),
                    ignored: (0, 0),
                }),
            }
        }
        self.runs = log.runs.len();

        let mut any = false;
        while let Some(moment) = self.next_moment(log, over) {
            any = true;
            self.take(moment);
        }
        if over {
            self.release();
        }
        any
    }

    fn next_moment(&mut self, log: &Log, over: bool) -> Option<Moment> {
        let mut first: Option<Timestamp> = None;
        let mut newest: Option<Timestamp> = None;
        let mut waiting = false;
        for track in &mut self.tracks {
            // On to the next run that has anything.
            while track.next.0 + 1 < track.runs.len()
                && track.next.1 >= log.runs[track.runs[track.next.0]].probes.len()
            {
                track.next = (track.next.0 + 1, 0);
                track.last = None;
            }
            let run = &log.runs[track.runs[track.next.0]];
            match run.probes.get(track.next.1) {
                Some(probe) => first = Some(first.map_or(probe.time, |t| t.min(probe.time))),
                None => waiting |= run.ended.is_none(),
            }
            newest = newest.max(run.probes.last().map(|p| p.time));
        }
        let first = first?;
        let run = &log.runs[self.tracks.first()?.runs[0]];
        // A lost ping is only in the log once no late reply can come.
        let patience = run.start.timeout.as_secs_f64() + 2.0 * run.start.interval.as_secs_f64();
        let passed = newest?.duration_since(first).as_secs_f64();
        if waiting && !over && passed < patience + 6.0 {
            return None;
        }

        let mut results = Vec::new();
        for (t, track) in self.tracks.iter_mut().enumerate() {
            let run = &log.runs[track.runs[track.next.0]];
            let Some(probe) = run.probes.get(track.next.1) else {
                continue;
            };
            let apart = probe.time.duration_since(first).as_secs_f64();
            if apart >= track.interval.as_secs_f64() / 2.0 {
                continue;
            }
            track.next.1 += 1;
            match &probe.result {
                ProbeResult::Reply { rtt, .. } => {
                    results.push((t, Some(rtt.as_secs_f32() * 1000.0)));
                }
                ProbeResult::NotSent { .. }
                | ProbeResult::Unfinished
                | ProbeResult::Lost { certain: false } => {}
                _ => results.push((t, None)),
            }
        }
        let time = first;
        Some(Moment { time, results })
    }

    fn take(&mut self, moment: Moment) {
        let known = |(t, result): &(usize, Option<f32>)| {
            result.is_none() || self.tracks[*t].usual.is_some()
        };
        if self.held.is_empty() && moment.results.iter().all(known) {
            self.look_at(&moment);
            self.learn(&moment);
            return;
        }
        // The first ones are compared with what comes after them.
        self.learn(&moment);
        self.held.push(moment);
        let known = |(t, result): &(usize, Option<f32>)| {
            result.is_none() || self.tracks[*t].usual.is_some()
        };
        let ready = |m: &Moment| m.results.iter().all(known);
        if self.held.len() >= 2 * ENOUGH || self.held.last().is_some_and(ready) {
            self.release();
        }
    }

    fn release(&mut self) {
        for moment in std::mem::take(&mut self.held) {
            self.look_at(&moment);
        }
    }

    fn learn(&mut self, moment: &Moment) {
        for (t, result) in &moment.results {
            if let Some(ms) = result {
                self.tracks[*t].learn(*ms);
            }
        }
    }

    fn look_at(&mut self, moment: &Moment) {
        let interval = self.tracks.iter().map(|t| t.interval).max();
        let interval = interval.unwrap_or_default().as_secs_f64();
        self.covered += interval;
        // Nothing is known about a time in which the computer slept.
        let passed = self.last.map(|last| moment.time.duration_since(last));
        let passed = passed.map_or(0.0, |passed| passed.as_secs_f64());
        if !(0.0..=3.0 * interval).contains(&passed) {
            self.open = false;
            for track in &mut self.tracks {
                track.last = None;
            }
        }
        self.last = Some(moment.time);
        self.count(moment);
        self.add_to_block(moment);

        let host = |t: usize| self.tracks[t].is_host();
        let hosts: Vec<_> = moment.results.iter().filter(|(t, _)| host(*t)).collect();
        if hosts.is_empty() {
            self.open = false;
            return;
        }
        let lost = hosts.iter().filter(|(_, result)| result.is_none()).count();
        if lost == hosts.len() {
            let place = self.place_loss(moment);
            self.add(moment.time, Kind::Loss, 0.0, place, hosts[0].0);
        } else if lost > 0 {
            let alone = hosts.iter().find(|(_, result)| result.is_none());
            let alone = alone.map_or(hosts[0].0, |(t, _)| *t);
            self.add(moment.time, Kind::Loss, 0.0, Place::Alone, alone);
        } else {
            let extra = |(t, result): &(usize, Option<f32>)| {
                let (usual, limit) = self.tracks[*t].usual?;
                Some((*t, result.as_ref()? - usual, limit))
            };
            let extras: Vec<_> = hosts.iter().filter_map(|h| extra(h)).collect();
            let slow: Vec<_> = extras.iter().filter(|(_, ms, limit)| ms > limit).collect();
            let Some((slowest, most, _)) = slow.iter().max_by(|a, b| a.1.total_cmp(&b.1)) else {
                self.open = false;
                return;
            };
            if slow.len() < extras.len() {
                self.add(moment.time, Kind::Spike, *most, Place::Alone, *slowest);
                return;
            }
            let routers = moment.results.iter().filter(|(t, _)| !host(*t));
            let routers = routers.filter_map(|r| extra(r).map(|(t, ms, _)| (t, ms)));
            let routers: Vec<_> = routers.collect();
            let hosts: Vec<_> = extras.iter().map(|(t, ms, _)| (*t, *ms)).collect();
            let (place, delay) = self.place_delay(routers, &hosts);
            self.add(moment.time, Kind::Spike, delay, place, *slowest);
        }
    }

    fn count(&mut self, moment: &Moment) {
        let host = |t: usize| self.tracks[t].is_host();
        let hosts = || moment.results.iter().filter(|(t, _)| host(*t));
        let answered = hosts().any(|(_, result)| result.is_some());
        if hosts().next().is_some() {
            self.moments += 1;
            self.lost += u64::from(!answered);
        }
        for (t, result) in &moment.results {
            let track = &mut self.tracks[*t];
            if track.is_host() {
                track.lost.0 += u64::from(result.is_none());
                track.lost.1 += 1;
            } else if answered {
                track.ignored.0 += u64::from(result.is_none());
                track.ignored.1 += 1;
            }
            if let (Some(now), Some(before)) = (result, track.last) {
                track.changes.0 += f64::from((now - before).abs());
                track.changes.1 += 1;
            }
            track.last = *result;
        }
    }

    fn add_to_block(&mut self, moment: &Moment) {
        for (t, result) in &moment.results {
            self.tracks[*t].block.extend(result);
        }
        if self.in_block == 0 {
            self.blocks.push(Block {
                start: moment.time,
                end: moment.time,
                medians: Vec::new(),
            });
        }
        self.in_block += 1;
        if let Some(block) = self.blocks.last_mut() {
            block.end = moment.time;
            if self.in_block == BLOCK {
                for (t, track) in self.tracks.iter_mut().enumerate() {
                    if track.block.len() >= BLOCK / 2 {
                        block.medians.push((t, median(&mut track.block)));
                    }
                    track.block.clear();
                }
                self.in_block = 0;
            }
        }
    }

    /// All hosts were lost. The place is after the furthest router that
    /// answered, as pings got that far.
    fn place_loss(&self, moment: &Moment) -> Place {
        let mut routers: Vec<_> = moment.results.iter().collect();
        routers.retain(|(t, _)| !self.tracks[*t].is_host());
        routers.sort_by_key(|(t, _)| self.tracks[*t].target.hop_number());
        let witnesses = moment.results.len() - routers.len();
        let (mut stretch, mut routers_out) = (Stretch::default(), 0);
        for (t, result) in routers {
            let hop = self.tracks[*t].target.hop_number();
            if result.is_some() {
                (stretch, routers_out) = (
                    Stretch {
                        after: hop,
                        before: None,
                    },
                    0,
                );
            } else if self.tracks[*t].is_reliable() {
                stretch.before = stretch.before.or(hop);
                routers_out += 1;
            }
        }
        match (stretch, witnesses + routers_out) {
            (_, 1) => Place::Alone,
            // Without a router there is nothing to compare with.
            (Stretch::WHOLE, _) => Place::Unknown,
            (stretch, _) => Place::On(stretch),
        }
    }

    /// All hosts were slow. A delay that began at one point shows at everything
    /// behind it, so none counts as slower than what lies behind it.
    fn place_delay(&self, mut routers: Vec<(usize, f32)>, hosts: &[(usize, f32)]) -> (Place, f32) {
        let hop = |t: usize| self.tracks[t].target.hop_number();
        routers.sort_by_key(|(t, _)| hop(*t));
        let total = hosts.iter().map(|(_, ms)| *ms).fold(f32::MAX, f32::min);
        let mut least = total;
        for (_, ms) in routers.iter_mut().rev() {
            least = least.min(*ms).max(0.0);
            *ms = least;
        }
        let (mut after, mut before_it) = (None, 0.0);
        let mut most: Option<(Stretch, f32, usize)> = None;
        let ends = routers.iter().map(|(t, ms)| (hop(*t), *ms));
        for (i, (before, ms)) in ends.chain([(None, total)]).enumerate() {
            let added = ms - before_it;
            let witnesses = routers.len() - i + hosts.len();
            if most.is_none_or(|(_, most, _)| added > most) {
                most = Some((Stretch { after, before }, added, witnesses));
            }
            (after, before_it) = (before, ms);
        }
        let place = match most {
            Some((_, _, 1)) => Place::Alone,
            Some((Stretch::WHOLE, ..)) | None => Place::Unknown,
            // It came from several places about equally.
            Some((_, added, _)) if added * 2.0 < total => Place::Unknown,
            Some((stretch, ..)) => Place::On(stretch),
        };
        (place, total)
    }

    fn add(&mut self, time: Timestamp, kind: Kind, delay: f32, place: Place, host: usize) {
        let alone = (place == Place::Alone).then_some(host);
        let last = self.episodes.last_mut().filter(|_| self.open);
        let episode = match last.filter(|e| e.kind == kind) {
            Some(episode) => episode,
            None => {
                self.episodes.push(Episode {
                    kind,
                    start: time,
                    end: time,
                    delay,
                    moments: 0,
                    places: Vec::new(),
                    alone,
                });
                let last = self.episodes.len() - 1;
                &mut self.episodes[last]
            }
        };
        self.open = true;
        // One ping that got through does not make it two, and once the others
        // show it as well it is no longer about one host.
        episode.alone = episode.alone.and(alone);
        episode.end = time;
        episode.delay = episode.delay.max(delay);
        episode.moments += 1;
        let place = match place {
            Place::On(stretch) => Some(stretch),
            Place::Unknown | Place::Alone => None,
        };
        match episode.places.iter_mut().find(|(known, _)| *known == place) {
            Some((_, count)) => *count += 1,
            None => episode.places.push((place, 1)),
        }
    }

    /// Minutes in which the connection was slower than at its best.
    fn slow_times(&self) -> Vec<Episode> {
        let mut best: Vec<Option<f32>> = vec![None; self.tracks.len()];
        for (t, median) in self.blocks.iter().flat_map(|b| &b.medians) {
            best[*t] = Some(best[*t].map_or(*median, |best| best.min(*median)));
        }
        let mut found: Vec<Episode> = Vec::new();
        let mut goes_on = false;
        for block in &self.blocks {
            let extra = |host: bool| {
                let own = block.medians.iter();
                let own = own.filter(move |(t, _)| self.tracks[*t].is_host() == host);
                let extra = own.filter_map(|(t, ms)| Some((*t, ms - best[*t]?)));
                extra.collect::<Vec<_>>()
            };
            let hosts = extra(true);
            let limit = |t: usize| {
                let usual = self.tracks[t].usual.map_or(0.0, |(_, limit)| limit);
                // Not more than that, as it can be from the slow time itself.
                usual.clamp(NOTICEABLE, 2.0 * NOTICEABLE)
            };
            if hosts.is_empty() || hosts.iter().any(|(t, ms)| *ms < limit(*t)) {
                goes_on = false;
                continue;
            }
            let (place, delay) = self.place_delay(extra(false), &hosts);
            let alone = (place == Place::Alone).then_some(hosts[0].0);
            let place = match place {
                Place::On(stretch) => Some(stretch),
                _ => None,
            };
            match found.last_mut() {
                Some(last) if goes_on && last.place() == place => {
                    last.end = block.end;
                    last.delay = last.delay.max(delay);
                    last.moments += BLOCK;
                    last.places[0].1 += BLOCK;
                }
                _ => found.push(Episode {
                    kind: Kind::Slow,
                    start: block.start,
                    end: block.end,
                    delay,
                    moments: BLOCK,
                    places: vec![(place, BLOCK)],
                    alone,
                }),
            }
            goes_on = true;
        }
        found
    }

    /// What is known so far.
    pub fn verdict(&self, log: &Log) -> Verdict {
        let slow = self.slow_times();
        // The beginning of a slow time looks like a long spike.
        let in_slow = |e: &Episode| {
            e.kind == Kind::Spike
                && e.moments >= BLOCK / 2
                && slow.iter().any(|s| s.start <= e.end && e.start <= s.end)
        };
        let mut episodes: Vec<_> = self.episodes.iter().filter(|e| !in_slow(e)).collect();
        episodes.extend(&slow);
        episodes.sort_by_key(|e| e.start);

        // The routers that were pinged last, as the way can have changed.
        let mut hops: Vec<u8> = Vec::new();
        for track in &self.tracks {
            if let Some(hop) = track.target.hop_number()
                && !track.recent.is_empty()
                && track.is_reliable()
                && !hops.contains(&hop)
            {
                hops.push(hop);
            }
        }
        hops.sort_unstable();
        let ends = hops.iter().map(|hop| Some(*hop)).chain([None]);
        let mut after = None;
        let mut places: Vec<Finding> = Vec::new();
        for before in ends {
            places.push(Finding::new(Stretch { after, before }));
            after = before;
        }
        let interval = self.tracks.iter().map(|t| t.interval).max();
        let interval = interval.unwrap_or_default();
        let mut alone: Vec<Finding> = Vec::new();
        let mut unplaced = Finding::new(Stretch::WHOLE);
        for episode in episodes {
            if let Some(t) = episode.alone {
                let host = &self.tracks[t].target.host;
                let known = alone.iter().position(|f| f.host.as_ref() == Some(host));
                let i = known.unwrap_or_else(|| {
                    let mut finding = Finding::new(Stretch::WHOLE);
                    finding.host = Some(host.clone());
                    alone.push(finding);
                    alone.len() - 1
                });
                alone[i].add(episode, interval);
                continue;
            }
            let place = episode.place().filter(|_| !hops.is_empty());
            let found =
                place.and_then(|place| places.iter_mut().find(|f| f.stretch.contains(place)));
            found.unwrap_or(&mut unplaced).add(episode, interval);
        }

        let hosts = || self.tracks.iter().filter(|t| t.is_host());
        let jitter = hosts().filter(|t| t.changes.1 >= BLOCK as u64 - 1);
        let jitter = jitter.map(|t| t.changes.0 / t.changes.1 as f64);
        let pairs = hosts().map(|t| t.changes.1).max().unwrap_or(0);
        let router = |t: &&Track| t.target.hop_number() == hops.first().copied();
        let first = self.tracks.iter().rev().find(router);
        let gateway = log.conditions.iter().rev().find_map(|(_, c)| c.gateway);
        let mut verdict = Verdict {
            places,
            alone,
            unplaced,
            moments: self.moments,
            held: self.held.len() as u64,
            lost: self.lost,
            only_host_lost: hosts().map(|t| t.lost.0).max().unwrap_or(0),
            hosts: hosts().count(),
            covered: Duration::from_secs_f64(self.covered),
            interval,
            jitter: jitter.min_by(f64::total_cmp),
            pairs,
            is_gateway: first.is_some_and(|t| gateway == Some(t.target.address)),
            outside: hops
                .iter()
                .copied()
                .filter(|hop| {
                    let it = |t: &&Track| t.target.hop_number() == Some(*hop);
                    let it = self.tracks.iter().rev().find(it);
                    it.is_some_and(|t| crate::path::is_public(t.target.address))
                })
                .min(),
            to_provider: hops.get(1).is_some_and(|hop| {
                let second = |t: &&Track| t.target.hop_number() == Some(*hop);
                let second = self.tracks.iter().rev().find(second);
                hops[0] == 1
                    && *hop == 2
                    && second.is_some_and(|t| crate::path::is_public(t.target.address))
            }),
            link: log.conditions.last().and_then(|(_, c)| c.link),
            traffic: Traffic::Unknown,
            conclusion: Conclusion::Nothing,
        };
        verdict.conclude();
        if let Conclusion::At(_, finding) = &verdict.conclusion {
            let finding = &verdict.places[*finding];
            verdict.traffic = traffic_during(&log.conditions, &finding.times);
        }
        verdict
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Place {
    On(Stretch),
    /// Two pings or more show it, but not where it was.
    Unknown,
    /// Only one ping shows it.
    Alone,
}

impl Default for Stretch {
    fn default() -> Self {
        Self::WHOLE
    }
}

impl Stretch {
    const WHOLE: Self = Self {
        after: None,
        before: None,
    };
}

/// What was found on a part of the way, or with one host only.
#[derive(Debug, Clone)]
pub struct Finding {
    pub stretch: Stretch,
    /// Only pings to this host showed it.
    pub host: Option<String>,
    pub spikes: usize,
    pub losses: usize,
    pub slow: usize,
    /// Spikes that are too small to notice.
    pub small: usize,
    /// The longest delay, in ms.
    pub most: f32,
    /// Begin and end of those that matter, or of the small ones if there are no
    /// others, in the order of time.
    pub times: Vec<(Timestamp, Timestamp)>,
    /// The worst of them.
    pub worst: Option<Timestamp>,
    weight: f32,
    /// How many last long enough to place themselves, and the seconds of the
    /// longest.
    long: (usize, f64),
    /// The most moments in a row that one of them lasted.
    longest: usize,
}

impl Finding {
    fn new(stretch: Stretch) -> Self {
        Self {
            stretch,
            host: None,
            spikes: 0,
            losses: 0,
            slow: 0,
            small: 0,
            most: 0.0,
            times: Vec::new(),
            worst: None,
            weight: 0.0,
            long: (0, 0.0),
            longest: 0,
        }
    }

    /// How many that matter.
    pub fn count(&self) -> usize {
        self.spikes + self.losses + self.slow
    }

    fn add(&mut self, episode: &Episode, interval: Duration) {
        let first = self.count() == 0;
        match episode.kind {
            _ if !episode.matters() => self.small += 1,
            Kind::Spike => self.spikes += 1,
            Kind::Loss => self.losses += 1,
            Kind::Slow => self.slow += 1,
        }
        if !episode.matters() && self.count() > 0 {
            return;
        }
        if first && episode.matters() {
            self.times.clear();
            self.weight = 0.0;
        }
        if episode.matters() {
            self.longest = self.longest.max(episode.moments);
        }
        if episode.matters() && episode.is_long() {
            let seconds = episode.moments as f64 * interval.as_secs_f64();
            self.long = (self.long.0 + 1, self.long.1.max(seconds));
        }
        self.times.push((episode.start, episode.end));
        self.most = self.most.max(episode.delay);
        // A lost ping is worse than a slow one.
        let weight = match episode.kind {
            Kind::Loss => 1000.0 * episode.moments as f32,
            _ => episode.delay,
        };
        if weight > self.weight {
            (self.weight, self.worst) = (weight, Some(episode.start));
        }
    }

    /// "9 spikes", "2 losses, 1 spike" or "Nothing seen"
    pub fn text(&self) -> String {
        let number = |n: usize, one: &str, more: &str| match n {
            0 => None,
            1 => Some(format!("1 {one}")),
            n => Some(format!("{n} {more}")),
        };
        let parts = [
            number(self.losses, "loss", "losses"),
            number(self.slow, "slow time", "slow times"),
            number(self.spikes, "spike", "spikes"),
        ];
        let parts: Vec<_> = parts.into_iter().flatten().collect();
        if parts.is_empty() {
            return number(self.small, "small spike", "small spikes")
                .unwrap_or("Nothing seen".to_owned());
        }
        parts.join(", ")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sure {
    Possibly,
    Likely,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conclusion {
    Nothing,
    /// There were problems, but too few to tell where they come from.
    TooFew,
    /// There are enough of them, but they are in different places.
    Spread,
    /// Most are in the place with this number.
    At(Sure, usize),
    /// Only in pings to one of the hosts, the one with this number.
    OneHost(usize),
    /// Only one ping at a time showed them, as no other was there to confirm.
    Unconfirmed,
}

/// What the traffic of this computer was during the problems.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Traffic {
    Unknown,
    Low,
    /// High in this many of them.
    High(usize),
}

/// What all pings together say.
#[derive(Debug, Clone)]
pub struct Verdict {
    /// Every part of the way, from near to far.
    pub places: Vec<Finding>,
    /// Problems that only one ping showed, by host.
    pub alone: Vec<Finding>,
    /// Problems of all hosts whose place is not known.
    pub unplaced: Finding,
    pub conclusion: Conclusion,
    pub moments: u64,
    /// Moments that wait until it is known what is usual.
    held: u64,
    /// Moments in which the pings to all hosts were lost.
    pub lost: u64,
    only_host_lost: u64,
    hosts: usize,
    /// How long it was pinged.
    pub covered: Duration,
    interval: Duration,
    /// The average change from one ping to the next, in ms, of the host with
    /// the least.
    pub jitter: Option<f64>,
    pairs: u64,
    /// The first router is the one that this computer sends everything to.
    is_gateway: bool,
    /// The second router is the first with a public address.
    to_provider: bool,
    /// The first router with a public address, so surely not at home.
    outside: Option<u8>,
    pub link: Option<Link>,
    traffic: Traffic,
}

impl Verdict {
    /// Routers are needed to tell places apart.
    pub fn has_routers(&self) -> bool {
        self.places.len() > 1
    }

    /// Everything that was looked at, each with a name, from near to far. What
    /// only one host showed is listed if there was any.
    pub fn rows(&self) -> Vec<(String, &Finding)> {
        let mut rows = Vec::new();
        if self.has_routers() {
            rows.extend(self.places.iter().map(|f| (f.stretch.name(), f)));
        }
        if self.unplaced.count() > 0 {
            rows.push(("Place unclear".to_owned(), &self.unplaced));
        }
        let only = if self.hosts > 1 || self.has_routers() {
            "Only"
        } else {
            "To"
        };
        for finding in self.alone.iter().filter(|f| f.count() > 0) {
            let host = finding.host.as_deref().unwrap_or_default();
            rows.push((format!("{only} {host}"), finding));
        }
        if rows.is_empty() {
            rows.push(("On the way".to_owned(), &self.unplaced));
        }
        rows
    }

    fn conclude(&mut self) {
        let placed: usize = self.places.iter().map(Finding::count).sum();
        let all = placed + self.unplaced.count();
        let long: usize = self.places.iter().map(|f| f.long.0).sum();
        // A few short ones elsewhere do not speak against a long one, unless
        // another place has more.
        let highest = self.places.iter().map(Finding::count).max().unwrap_or(0);
        let by_long = (0..self.places.len()).find(|i| {
            let (own, count) = (self.places[*i].long.0, self.places[*i].count());
            own * 2 > long && (count * 2 > all || count == highest && all - count < LONG)
        });
        let top = (0..self.places.len()).max_by_key(|i| self.places[*i].count());
        let single = self.single_pings();
        self.conclusion = if !self.has_routers() && all > 0 {
            Conclusion::TooFew
        } else if let Some(i) = by_long {
            Conclusion::At(Sure::Likely, i)
        } else if all > 0 {
            match top.map(|i| (i, self.places[i].count())) {
                Some((i, most)) if most * 2 > all => {
                    if by_chance(most, all) < DOUBT_PLACE {
                        Conclusion::At(Sure::Likely, i)
                    } else if most >= 2 {
                        Conclusion::At(Sure::Possibly, i)
                    } else {
                        Conclusion::TooFew
                    }
                }
                _ if all >= LONG => Conclusion::Spread,
                _ => Conclusion::TooFew,
            }
        } else {
            single
        };
        // That one host fails often tells more than that something else did once.
        if let Conclusion::OneHost(i) = single
            && self.conclusion == Conclusion::TooFew
            && self.alone[i].count() > all
        {
            self.conclusion = single;
        }
    }

    /// What follows from the problems that only one ping showed.
    fn single_pings(&self) -> Conclusion {
        let all: usize = self.alone.iter().map(Finding::count).sum();
        let top = (0..self.alone.len()).max_by_key(|i| self.alone[*i].count());
        let Some(i) = top else {
            return Conclusion::Nothing;
        };
        let most = self.alone[i].count();
        let long = self.alone[i].longest >= LONG;
        if !long && (most < LONG || (most as u64) * RARE < self.moments) {
            Conclusion::Nothing
        } else if self.hosts > 1 && (long && most == all || by_chance(most, all) < DOUBT_PLACE) {
            Conclusion::OneHost(i)
        } else {
            Conclusion::Unconfirmed
        }
    }

    /// The result in a few words. `running` if more pings will come.
    pub fn headline(&self, running: bool) -> String {
        match self.conclusion {
            Conclusion::Nothing if self.is_learning() => "Learning what is usual".to_owned(),
            Conclusion::Nothing if self.moments == 0 => "Nothing to tell yet".to_owned(),
            Conclusion::Nothing if running && !self.is_uneven() => "No problems so far".to_owned(),
            Conclusion::Nothing if self.is_uneven() => "Uneven latency".to_owned(),
            Conclusion::Nothing if self.is_early() => "Too few pings to tell".to_owned(),
            Conclusion::Nothing => "No problems found".to_owned(),
            Conclusion::TooFew => "A problem, but not clear where".to_owned(),
            Conclusion::Spread => "Problems in different places".to_owned(),
            Conclusion::At(sure, i) => {
                let sure = match sure {
                    Sure::Possibly => "Possibly",
                    Sure::Likely => "Likely",
                };
                format!("{sure} {}", self.owner(self.places[i].stretch))
            }
            Conclusion::OneHost(i) => {
                let host = self.alone[i].host.as_deref().unwrap_or_default();
                format!("Only on the way to {host}")
            }
            Conclusion::Unconfirmed if self.hosts > 1 => "Problems with single pings".to_owned(),
            Conclusion::Unconfirmed => {
                let host = self.alone.iter().find_map(|f| f.host.as_deref());
                format!("Problems with {}", host.unwrap_or("one host"))
            }
        }
    }

    /// Who the place belongs to, as far as that is certain.
    fn owner(&self, stretch: Stretch) -> String {
        match (stretch.after, stretch.before) {
            (None, Some(1)) if self.is_gateway => "your own network".to_owned(),
            (Some(1), Some(2)) if self.is_gateway && self.to_provider => {
                "the line to your provider".to_owned()
            }
            _ => stretch.place(),
        }
    }

    /// What the headline is based on, and what it leaves open.
    pub fn reason(&self, running: bool) -> String {
        let span = format_span(Duration::from_secs(self.covered.as_secs().max(1)));
        let more = if running {
            " More pings will tell."
        } else {
            ""
        };
        match self.conclusion {
            Conclusion::Nothing if self.is_learning() => {
                format!("The first {ENOUGH} pings show what your connection is like.")
            }
            Conclusion::Nothing if self.moments == 0 => "Pings are needed first.".to_owned(),
            Conclusion::Nothing if self.is_uneven() => format!(
                "It changes by {:.0} ms from one ping to the next, on average. \
                 Calls can suffer from that, and maybe games.",
                self.jitter.unwrap_or_default()
            ),
            Conclusion::Nothing if self.is_early() => "Too early to rule anything out.".to_owned(),
            Conclusion::Nothing => {
                let small: usize = self.places.iter().map(|f| f.small).sum();
                let small = small + self.unplaced.small;
                let most = self.places.iter().chain([&self.unplaced]);
                let most = most.map(|f| f.most).fold(0.0, f32::max);
                let small = match small {
                    0 => String::new(),
                    _ => format!(" Only small spikes, up to {most:.0} ms."),
                };
                format!("In {span} of pings.{small} Hiccups between two pings can be missed.")
            }
            Conclusion::TooFew if !self.has_routers() => {
                format!(
                    "{} on the way to all hosts. Without routers to compare, the place is unknown.",
                    self.unplaced.text()
                )
            }
            Conclusion::TooFew => format!("Too few to tell where they come from.{more}"),
            Conclusion::Spread => "No part of the way has most of them.".to_owned(),
            Conclusion::At(_, i) => {
                let finding = &self.places[i];
                let all: usize = self.places.iter().map(Finding::count).sum();
                let all = all + self.unplaced.count();
                let place = finding.stretch.place();
                let count = finding.count();
                let what = if finding.spikes == count {
                    "spikes"
                } else if finding.losses == count {
                    "losses"
                } else {
                    "problems"
                };
                let long = format_span(Duration::from_secs_f64(finding.long.1.max(1.0)));
                let mut text = if finding.long.0 == 0 {
                    format!("{count} of {all} {what} were {place}.")
                } else if finding.slow > 0 {
                    format!("Up to {:.0} ms slower for {long}, {place}.", finding.most)
                } else if finding.losses > 0 {
                    format!("Pings were lost for {long}, {place}.")
                } else {
                    format!("Pings were slow for {long}, {place}.")
                };
                text += &self.advice(finding.stretch);
                text
            }
            Conclusion::OneHost(_) => {
                "Pings to the other hosts were fine at those moments, so your connection worked."
                    .to_owned()
            }
            Conclusion::Unconfirmed if self.hosts > 1 => {
                "Only one ping at a time was slow or lost, so it is no proof.".to_owned()
            }
            Conclusion::Unconfirmed => {
                "It can be the host itself, or the way to it. Ping a second host too, to tell."
                    .to_owned()
            }
        }
    }

    /// What else can be the cause.
    fn advice(&self, stretch: Stretch) -> String {
        let high = match self.traffic {
            Traffic::High(n) => Some(format!(
                " This computer sent or received a lot in {n} of them, which can be the cause."
            )),
            _ => None,
        };
        // A full line delays everything behind the last router at home, and which
        // one that is, is not known for sure.
        let on_line = self.outside.is_none_or(|hop| stretch.after < Some(hop));
        match (stretch.after, high) {
            (_, Some(high)) => high,
            (None, _) if matches!(self.link, Some(Link::Wifi { .. })) => {
                " Wi-Fi is a common cause. Try a cable.".to_owned()
            }
            (None, _) => String::new(),
            _ if on_line && self.traffic == Traffic::Low => {
                " This computer used little then, but other devices can fill the line too."
                    .to_owned()
            }
            _ if on_line => " Heavy traffic at home can look the same.".to_owned(),
            _ => " That is your provider or further on.".to_owned(),
        }
    }

    /// How many pings without a loss rule out that this share gets lost.
    fn needed() -> u64 {
        (DOUBT.ln() / (1.0 - LEAST_LOSS).ln()).ceil() as u64
    }

    /// Whether nothing was looked at yet, as it is not known what is usual.
    pub fn is_learning(&self) -> bool {
        self.moments == 0 && self.held > 0
    }

    /// Whether problems can easily have been missed.
    fn is_early(&self) -> bool {
        self.moments < Self::needed()
    }

    /// How much longer to ping until a loss of 1 % would have shown. `None` if
    /// that is over, or if pings were lost.
    pub fn loss_needs(&self) -> Option<Duration> {
        let missing = Self::needed().saturating_sub(self.moments + self.held);
        (self.only_host_lost == 0 && missing > 0).then(|| self.interval.mul_f64(missing as f64))
    }

    /// "0 of 720", or `None` if it is too early.
    pub fn loss_text(&self) -> Option<String> {
        if self.loss_needs().is_some() || self.moments == 0 {
            return None;
        }
        Some(match (self.lost, self.only_host_lost) {
            (0, n @ 1..) if self.hosts > 1 => format!("{n}, never all hosts"),
            (lost, _) => format!("{lost} of {}", self.moments),
        })
    }

    /// How good the jitter is, once it is known.
    pub fn steadiness(&self) -> Option<Steadiness> {
        Some(match self.jitter? {
            ms if ms < STEADY => Steadiness::Steady,
            ms if ms < UNEVEN => Steadiness::Fairly,
            _ => Steadiness::Uneven,
        })
    }

    fn is_uneven(&self) -> bool {
        self.steadiness() == Some(Steadiness::Uneven)
    }

    /// "0.6 ms, steady"
    pub fn jitter_text(&self) -> Option<String> {
        let rating = match self.steadiness()? {
            Steadiness::Steady => "steady",
            Steadiness::Fairly => "fairly steady",
            Steadiness::Uneven => "uneven",
        };
        let ms = self.jitter?;
        // Rounded so that it never contradicts the word.
        let ms = if ms < STEADY {
            format!("{:.1}", (ms * 10.0).floor() / 10.0)
        } else {
            format!("{:.0}", ms.floor())
        };
        Some(format!("{ms} ms, {rating}"))
    }

    /// How much longer to ping until the jitter is known.
    pub fn jitter_needs(&self) -> Option<Duration> {
        let missing = (BLOCK as u64)
            .saturating_sub(self.pairs + self.held + 1)
            .max(1);
        self.jitter
            .is_none()
            .then(|| self.interval.mul_f64(missing as f64))
    }
}

/// How likely it is that at least `most` of `all` are in one place, if each of
/// them was just as likely to be elsewhere.
fn by_chance(most: usize, all: usize) -> f64 {
    at_least(most, all, 0.5)
}

/// Compares the traffic during the problems with that of the whole time.
fn traffic_during(known: &[(Timestamp, Conditions)], times: &[(Timestamp, Timestamp)]) -> Traffic {
    let rate = |c: &Conditions| Some(c.received?.max(c.sent?));
    let most = known.iter().filter_map(|(_, c)| rate(c)).max();
    let Some(most) = most else {
        return Traffic::Unknown;
    };
    // Below 1 Mbit/s hardly any line is full.
    let high = |c: &Conditions| rate(c).is_some_and(|rate| rate >= 1000 && rate * 2 >= most);
    let mut total = (0.0, 0.0);
    for pair in known.windows(2) {
        let seconds = pair[1].0.duration_since(pair[0].0).as_secs_f64();
        total.0 += if high(&pair[0].1) { seconds } else { 0.0 };
        total.1 += seconds;
    }
    let share = if total.1 > 0.0 {
        total.0 / total.1
    } else {
        1.0
    };
    let second = jiff::SignedDuration::from_secs(1);
    let (mut during, mut covered) = (0, 0);
    for (start, end) in times {
        // The one before tells what it was when it began.
        let (start, end) = (*start - second, *end + second);
        let first = known.partition_point(|(time, _)| *time <= start);
        let last = known.partition_point(|(time, _)| *time <= end);
        let mut then = known[first.saturating_sub(1)..last].iter().peekable();
        covered += usize::from(then.peek().is_some());
        during += usize::from(then.any(|(_, c)| high(c)));
    }
    if covered < times.len() {
        Traffic::Unknown
    } else if during == 0 {
        Traffic::Low
    } else if during * 2 > times.len()
        && during >= 3
        && at_least(during, times.len(), share) < DOUBT
    {
        Traffic::High(during)
    } else {
        Traffic::Unknown
    }
}

/// How likely at least `most` of `all` are, if each has the chance `share`.
fn at_least(most: usize, all: usize, share: f64) -> f64 {
    let share = share.clamp(1e-9, 1.0 - 1e-9);
    // In logarithms, as the number of ways gets huge.
    let mut ways = 0.0f64;
    let mut sum = 0.0;
    for n in 0..=all {
        if n > 0 {
            ways += ((all - n + 1) as f64).ln() - (n as f64).ln();
        }
        if n >= most {
            sum += (ways + n as f64 * share.ln() + (all - n) as f64 * (1.0 - share).ln()).exp();
        }
    }
    sum
}

fn median(values: &mut [f32]) -> f32 {
    let at = values.len() / 2;
    *values.select_nth_unstable_by(at, f32::total_cmp).1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{Entry, Probe, Start};
    use std::net::{IpAddr, Ipv4Addr};

    fn time(ms: i64) -> Timestamp {
        Timestamp::from_millisecond(1_782_671_400_000 + ms).unwrap()
    }

    /// A log that is filled one moment at a time, routers first.
    struct Way {
        log: Log,
        targets: Vec<Target>,
        moment: i64,
    }

    impl Way {
        fn new(hops: u8, hosts: usize) -> Self {
            let mut log = Log::default();
            let router = |hop| {
                let public = if hop == 1 { 192 } else { 62 };
                let address = Ipv4Addr::new(public, 168, 1, hop);
                Target::hop(hop, IpAddr::V4(address))
            };
            let host = |n: usize| {
                let address = Ipv4Addr::from([n as u8 + 1; 4]);
                Target::new(&address.to_string(), IpAddr::V4(address))
            };
            let targets: Vec<_> = (1..=hops).map(router).chain((0..hosts).map(host)).collect();
            for target in &targets {
                let start = Start {
                    time: time(0),
                    target: target.clone(),
                    interval: Duration::from_secs(1),
                    timeout: Duration::from_secs(1),
                    settings: String::new(),
                };
                log.add(target, Entry::Start(start));
            }
            Self {
                log,
                targets,
                moment: 0,
            }
        }

        /// One latency for each, or none if it got lost.
        fn ping(&mut self, results: &[Option<f32>]) {
            for (i, (target, result)) in self.targets.iter().zip(results).enumerate() {
                let result = match result {
                    Some(ms) => ProbeResult::Reply {
                        from: target.address,
                        rtt: Duration::from_secs_f32(ms / 1000.0),
                        ttl: None,
                        late: false,
                    },
                    None => ProbeResult::Lost { certain: true },
                };
                let probe = Probe {
                    seq: self.moment as u64 + 1,
                    time: time(self.moment * 1000 + i as i64),
                    result,
                };
                self.log.add(target, Entry::Probe(probe));
            }
            self.moment += 1;
        }

        /// Pings with the usual latencies and a little noise, plus what is
        /// given for each. Infinite is lost.
        fn add(&mut self, count: usize, extra: &[f32]) {
            for i in 0..count {
                let result = |(t, extra): (usize, &f32)| {
                    let noise = ((i * 7 + t * 3) % 10) as f32 / 10.0;
                    (extra.is_finite()).then(|| 2.0 * (t + 1) as f32 + noise + extra)
                };
                let results: Vec<_> = extra.iter().enumerate().map(result).collect();
                self.ping(&results);
            }
        }

        fn judge(&self) -> Verdict {
            Judge::read(&self.log)
        }
    }

    const LOST: f32 = f32::INFINITY;
    const CALM: [f32; 4] = [0.0; 4];

    fn after_spikes(count: usize, spike: [f32; 4]) -> Verdict {
        let mut way = Way::new(2, 2);
        way.add(60, &CALM);
        for _ in 0..count {
            way.add(1, &spike);
            way.add(20, &CALM);
        }
        way.judge()
    }

    #[test]
    fn spikes_are_placed_where_all_behind_show_them() {
        let headline = |spike| after_spikes(8, spike).headline(true);
        assert_eq!(headline([40.0, 41.0, 42.0, 40.0]), "Likely before hop 1");
        assert_eq!(
            headline([0.0, 41.0, 42.0, 40.0]),
            "Likely between hop 1 and hop 2"
        );
        assert_eq!(headline([0.0, 0.0, 42.0, 40.0]), "Likely beyond hop 2");
        // The first router was slow to answer, but passed on the others.
        assert_eq!(headline([90.0, 0.0, 0.0, 0.0]), "No problems so far");
        let early = after_spikes(1, CALM);
        assert_eq!(early.headline(false), "Too few pings to tell");
        assert_eq!(
            headline([0.0, 90.0, 42.0, 40.0]),
            "Likely between hop 1 and hop 2"
        );
        assert_eq!(
            headline([0.0, 0.0, 42.0, 0.0]),
            "Only on the way to 1.1.1.1"
        );
    }

    #[test]
    fn a_few_are_not_enough() {
        let spike = [0.0, 41.0, 42.0, 40.0];
        assert_eq!(after_spikes(1, spike).conclusion, Conclusion::TooFew);
        let sure = |n| match after_spikes(n, spike).conclusion {
            Conclusion::At(sure, 1) => sure,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            [2, 6, 7].map(sure),
            [Sure::Possibly, Sure::Possibly, Sure::Likely]
        );
    }

    #[test]
    fn small_spikes_are_no_problem() {
        let verdict = after_spikes(8, [0.0, 9.0, 9.0, 9.0]);
        assert_eq!(verdict.conclusion, Conclusion::Nothing);
        assert_eq!(verdict.places[1].text(), "8 small spikes");
    }

    #[test]
    fn a_long_outage_places_itself() {
        let mut way = Way::new(2, 2);
        way.add(60, &CALM);
        way.add(8, &[0.0, LOST, LOST, LOST]);
        way.add(10, &CALM);
        let verdict = way.judge();
        assert_eq!(verdict.headline(false), "Likely between hop 1 and hop 2");
        assert_eq!(verdict.places[1].text(), "1 loss");
        assert_eq!(verdict.loss_text().unwrap(), "8 of 78");
        // The second router only ignored pings.
        let mut way = Way::new(2, 2);
        way.add(60, &CALM);
        way.add(8, &[0.0, LOST, 0.0, 0.0]);
        way.add(300, &CALM);
        let verdict = way.judge();
        assert_eq!(verdict.headline(false), "No problems found");
        assert_eq!(verdict.loss_text().unwrap(), "0 of 368");
    }

    #[test]
    fn one_host_alone_proves_little() {
        let mut way = Way::new(2, 1);
        way.add(60, &CALM[..3]);
        for _ in 0..8 {
            way.add(1, &[0.0, 0.0, 50.0]);
            way.add(20, &CALM[..3]);
        }
        let verdict = way.judge();
        assert_eq!(verdict.conclusion, Conclusion::Unconfirmed);
        assert!(verdict.reason(true).contains("Ping a second host"));
    }

    #[test]
    fn a_connection_that_stays_slow_is_not_usual() {
        let mut way = Way::new(2, 2);
        way.add(300, &CALM);
        way.add(900, &[0.0, 35.0, 35.0, 35.0]);
        let verdict = way.judge();
        assert_eq!(verdict.headline(false), "Likely between hop 1 and hop 2");
        assert_eq!(verdict.places[1].text(), "1 slow time");
        // Also if it was slow first, and got better.
        let mut way = Way::new(2, 2);
        way.add(300, &[0.0, 35.0, 35.0, 35.0]);
        way.add(900, &CALM);
        assert_eq!(way.judge().places[1].text(), "1 slow time");
    }

    #[test]
    fn jitter_is_rated() {
        // Each goes up and down by this much, which is usual here.
        let jitter = |ms: f32| {
            let mut way = Way::new(2, 2);
            for i in 0..320 {
                let now = if i % 2 == 0 { 0.0 } else { ms };
                way.ping(&[Some(1.0), Some(4.0), Some(9.0 + now), Some(14.0 + now)]);
            }
            way.judge()
        };
        let text = |ms| jitter(ms).jitter_text().unwrap();
        assert_eq!(text(2.0), "2.0 ms, steady");
        assert_eq!(text(9.97), "9.9 ms, steady");
        assert_eq!(text(10.5), "10 ms, fairly steady");
        assert_eq!(text(29.9), "29 ms, fairly steady");
        assert_eq!(text(40.0), "40 ms, uneven");
        assert_eq!(jitter(2.0).headline(true), "No problems so far");
        // It would not be true that there is no problem.
        assert_eq!(jitter(40.0).headline(true), "Uneven latency");
        assert!(jitter(40.0).reason(true).contains("by 40 ms"));
    }

    #[test]
    fn at_first_it_learns_what_is_usual() {
        let mut way = Way::new(2, 2);
        let mut judge = Judge::default();
        way.add(10, &CALM);
        assert!(judge.update(&way.log, false));
        let verdict = judge.verdict(&way.log);
        assert_eq!(verdict.headline(true), "Learning what is usual");
        assert_eq!(verdict.loss_needs(), Some(Duration::from_secs(289)));
        // What happened in that time is not forgotten.
        way.add(1, &[0.0, 0.0, LOST, LOST]);
        way.add(25, &CALM);
        judge.update(&way.log, false);
        let verdict = judge.verdict(&way.log);
        assert_eq!(verdict.places[2].text(), "1 loss");
        assert_eq!((verdict.moments, verdict.is_learning()), (36, false));
    }

    #[test]
    fn it_says_how_long_it_still_needs() {
        let mut way = Way::new(2, 2);
        way.add(40, &CALM);
        let verdict = way.judge();
        assert_eq!(verdict.reason(true), "Too early to rule anything out.");
        // 299 pings without a loss rule out 1 %, with a doubt of 5 %.
        assert_eq!(verdict.loss_needs(), Some(Duration::from_secs(259)));
        assert_eq!(verdict.jitter_needs(), Some(Duration::from_secs(20)));
        way.add(259, &CALM);
        let verdict = way.judge();
        assert_eq!((verdict.loss_needs(), verdict.jitter_needs()), (None, None));
        assert_eq!(verdict.loss_text().unwrap(), "0 of 299");
    }

    #[test]
    fn sleep_does_not_make_an_outage_longer() {
        let mut way = Way::new(2, 2);
        way.add(60, &CALM);
        way.add(3, &[0.0, LOST, LOST, LOST]);
        way.moment += 7200;
        way.add(3, &[0.0, LOST, LOST, LOST]);
        way.add(60, &CALM);
        let verdict = way.judge();
        assert_eq!(verdict.places[1].text(), "2 losses");
        assert!(verdict.reason(false).starts_with("2 of 2 losses"));
    }

    #[test]
    fn one_outage_does_not_outweigh_more_trouble_elsewhere() {
        let mut way = Way::new(2, 2);
        way.add(60, &CALM);
        way.add(7, &[0.0, LOST, LOST, LOST]);
        for _ in 0..3 {
            way.add(20, &CALM);
            way.add(1, &[0.0, 0.0, 50.0, 50.0]);
        }
        way.add(20, &CALM);
        let verdict = way.judge();
        assert!(!matches!(
            verdict.conclusion,
            Conclusion::At(Sure::Likely, _)
        ));
        // Alone, it counts, with the length that it had.
        let mut way = Way::new(2, 2);
        way.add(60, &CALM);
        way.add(7, &[0.0, LOST, LOST, LOST]);
        way.add(20, &CALM);
        let reason = way.judge().reason(false);
        assert!(reason.starts_with("Pings were lost for 7.0 s"), "{reason}");
    }

    /// With two routers at home, the line to the provider is behind the second.
    #[test]
    fn a_provider_is_only_named_behind_a_public_router() {
        let reason = |second: [u8; 4]| {
            let mut way = Way::new(2, 2);
            let address = IpAddr::V4(Ipv4Addr::from(second));
            way.targets[1] = Target::hop(2, address);
            way.log = Log::default();
            for target in &way.targets {
                let start = Start {
                    time: time(0),
                    target: target.clone(),
                    interval: Duration::from_secs(1),
                    timeout: Duration::from_secs(1),
                    settings: String::new(),
                };
                way.log.add(target, Entry::Start(start));
            }
            way.add(60, &CALM);
            for _ in 0..8 {
                way.add(1, &[0.0, 0.0, 50.0, 50.0]);
                way.add(20, &CALM);
            }
            way.judge().reason(false)
        };
        assert!(reason([62, 1, 1, 1]).contains("your provider or further on"));
        assert!(reason([10, 0, 0, 1]).contains("traffic at home"));
    }

    #[test]
    fn a_host_that_fails_is_not_hidden_by_one_spike() {
        let mut way = Way::new(2, 2);
        way.add(60, &CALM);
        way.add(1, &[0.0, 0.0, 50.0, 50.0]);
        for _ in 0..8 {
            way.add(20, &CALM);
            way.add(1, &[0.0, 0.0, LOST, 0.0]);
        }
        way.add(20, &CALM);
        assert_eq!(way.judge().headline(false), "Only on the way to 1.1.1.1");
        // In a day, as few as that are normal.
        let mut way = Way::new(2, 2);
        for _ in 0..8 {
            way.add(1000, &CALM);
            way.add(1, &[0.0, 0.0, LOST, 0.0]);
        }
        assert_eq!(way.judge().headline(false), "No problems found");
    }

    fn with_conditions(busy: impl Fn(usize) -> bool) -> Verdict {
        let mut way = Way::new(2, 2);
        let gateway = Some(way.targets[0].address);
        way.add(60, &CALM);
        for i in 0..8 {
            for (at, received) in [(0, 50), (18, if busy(i) { 90_000 } else { 60 }), (23, 40)] {
                let conditions = Conditions {
                    link: Some(Link::Cable),
                    gateway,
                    received: Some(received),
                    sent: Some(0),
                };
                let time = time((way.moment + at) * 1000);
                way.log.conditions.push((time, conditions));
            }
            way.add(20, &CALM);
            way.add(1, &[0.0, 50.0, 50.0, 50.0]);
            way.add(10, &CALM);
        }
        way.judge()
    }

    #[test]
    fn own_traffic_is_told_apart_from_the_provider() {
        let verdict = with_conditions(|_| true);
        assert_eq!(verdict.headline(true), "Likely the line to your provider");
        assert!(verdict.reason(true).contains("a lot in 8 of them"));
        let verdict = with_conditions(|_| false);
        assert!(verdict.reason(true).contains("used little then"));
    }

    #[test]
    fn a_log_that_grows_gives_the_same_verdict() {
        let mut way = Way::new(2, 2);
        let mut judge = Judge::default();
        for i in 0..400 {
            let extra = if i % 41 == 40 { 60.0 } else { 0.0 };
            way.add(1, &[0.0, extra, extra, extra]);
            judge.update(&way.log, false);
        }
        judge.update(&way.log, true);
        let (live, read) = (judge.verdict(&way.log), way.judge());
        assert_eq!(live.headline(true), read.headline(true));
        assert_eq!(live.reason(true), read.reason(true));
        assert_eq!((live.moments, live.jitter), (read.moments, read.jitter));
    }

    /// Random numbers that are the same each time.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }

        fn happens(&mut self, chance: f32) -> bool {
            self.roll() < chance
        }

        /// Mostly short, sometimes much longer, as delays are.
        fn delay(&mut self, mean: f32) -> f32 {
            -mean * (1.0 - self.roll()).ln()
        }
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Trouble {
        None,
        Spikes,
        Losses,
        Outage,
        Slow,
        /// Spikes in two places, just as often, so that neither is likely.
        Two,
    }

    /// How often the verdict was right, wrong or open in the end, and how often
    /// it was "likely" and wrong at any minute on the way.
    #[derive(Default, Debug)]
    struct Score {
        right: usize,
        wrong: usize,
        open: usize,
        ever_wrong: usize,
    }

    /// `None` if it does not say "likely". A router that ignores pings is left
    /// out, which makes a place longer.
    fn is_right(verdict: &Verdict, trouble: Trouble, place: usize, hops: u8) -> Option<bool> {
        let Conclusion::At(Sure::Likely, i) = verdict.conclusion else {
            return None;
        };
        let real = Stretch {
            after: (place > 0).then_some(place as u8),
            before: (place < usize::from(hops)).then_some(place as u8 + 1),
        };
        let one = !matches!(trouble, Trouble::None | Trouble::Two);
        Some(one && verdict.places[i].stretch.contains(real))
    }

    /// Connections with a fault in a known place, and with routers that answer
    /// slowly or ignore pings, and single pings that are slow or lost for no
    /// reason.
    fn simulate(trouble: Trouble, rounds: usize, seed: u64) -> Score {
        let mut dice = Dice(seed);
        for _ in 0..20 {
            dice.roll();
        }
        let mut score = Score::default();
        for _ in 0..rounds {
            let hops = 1 + (dice.roll() * 3.0) as u8;
            let mut way = Way::new(hops, 2);
            let count = way.targets.len();
            // The last place is beyond all routers.
            let place = (dice.roll() * f32::from(hops + 1)) as usize;
            let noise = 0.2 + dice.roll() * 3.0;
            let slow_router: Vec<_> = (0..count).map(|_| dice.roll() * 0.1).collect();
            let ignores: Vec<_> = (0..count)
                .map(|_| {
                    if dice.happens(0.3) {
                        dice.roll() * 0.3
                    } else {
                        0.0
                    }
                })
                .collect();
            let (single, per_ping) = (dice.roll() * 0.01, dice.roll() * 0.005);
            let (chance, length) = (0.005 + dice.roll() * 0.02, 1.0 + dice.roll() * 2.0);
            let size = 25.0 + dice.roll() * 100.0;
            let begin = 100 + (dice.roll() * 300.0) as usize;
            let first = place;
            let other =
                (first + 1 + (dice.roll() * f32::from(hops)) as usize) % (usize::from(hops) + 1);
            let mut place = place;
            let mut left = 0.0;
            let mut judge = Judge::default();
            let mut ever_wrong = false;
            for moment in 0..900 {
                let now = match trouble {
                    Trouble::None => false,
                    Trouble::Spikes | Trouble::Losses | Trouble::Two => {
                        left -= 1.0;
                        if left <= 0.0 && dice.happens(chance) {
                            left = length;
                            if trouble == Trouble::Two {
                                place = if dice.happens(0.5) { first } else { other };
                            }
                        }
                        left > 0.0
                    }
                    Trouble::Outage => (begin..begin + 12).contains(&moment),
                    Trouble::Slow => (begin..begin + 300).contains(&moment),
                };
                let mut results = Vec::new();
                for t in 0..count {
                    let is_router = t < usize::from(hops);
                    let mut ms = 2.0 + 3.0 * t as f32 + dice.delay(noise);
                    let mut lost = dice.happens(per_ping);
                    // Each ping leaves a moment later, and can miss it.
                    if now && t >= place && !dice.happens(0.07) {
                        match trouble {
                            Trouble::Losses | Trouble::Outage => lost = true,
                            _ => ms += size * (0.7 + 0.6 * dice.roll()),
                        }
                    }
                    if is_router && dice.happens(slow_router[t]) {
                        ms += dice.delay(40.0);
                    }
                    if dice.happens(single) {
                        ms += 20.0 + dice.delay(40.0);
                    }
                    lost |= is_router && dice.happens(ignores[t]);
                    results.push((!lost).then_some(ms));
                }
                way.ping(&results);
                if moment % 60 == 59 {
                    judge.update(&way.log, false);
                    let verdict = judge.verdict(&way.log);
                    ever_wrong |= is_right(&verdict, trouble, place, hops) == Some(false);
                }
            }
            judge.update(&way.log, true);
            let verdict = judge.verdict(&way.log);
            match is_right(&verdict, trouble, place, hops) {
                Some(true) => score.right += 1,
                Some(false) => score.wrong += 1,
                None => score.open += 1,
            }
            score.ever_wrong += usize::from(ever_wrong);
        }
        score
    }

    const TROUBLES: [Trouble; 6] = [
        Trouble::None,
        Trouble::Spikes,
        Trouble::Losses,
        Trouble::Outage,
        Trouble::Slow,
        Trouble::Two,
    ];

    #[test]
    fn it_hardly_ever_blames_the_wrong_place() {
        for trouble in TROUBLES {
            let score = simulate(trouble, 60, 7);
            // Two places can look like one for a while, if rarely.
            let (wrong, right) = match trouble {
                Trouble::None => (0, 0),
                Trouble::Two => (6, 0),
                _ => (1, 20),
            };
            let fine = score.ever_wrong <= wrong && score.right >= right;
            assert!(
                fine && (wrong > 1 || score.wrong == 0),
                "{trouble:?}: {score:?}"
            );
        }
    }

    /// For the figures in the PRD: `cargo test --release -p lagtective-core
    /// how_often -- --ignored --nocapture`
    #[test]
    #[ignore = "takes a while, and only prints"]
    fn how_often_it_is_wrong() {
        for trouble in TROUBLES {
            println!("{trouble:?}: {:?}", simulate(trouble, 2000, 20_270_101));
        }
    }
}
