//! Works out on which stretch of the way a delay was added.
//!
//! Pings to a host pass the routers before it, so a delay shows up at every
//! target behind it. What a stretch added is therefore the difference between
//! two neighbours. A router can also be slow to answer while it passes on
//! other pings at full speed, so none counts as slower than what lies behind.

use std::collections::HashMap;
use std::ops::Range;

use crate::session::{Mark, Missing, Sample, Session, Track};

/// A delay has to be this much longer than usual to stand out, in ms.
const LEAST: f32 = 5.0;
/// And this many times the usual deviation, for connections that vary a lot.
const DEVIATIONS: f32 = 4.0;
/// What is usual is worked out anew after this many pings,
const BLOCK: usize = 30;
/// from this many before them.
const HISTORY: usize = 300;
/// With fewer nothing can be called unusual.
const ENOUGH: usize = 3;

/// The part of the way between a target and the router before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    /// The router where it begins, or `None` for this computer.
    pub after: Option<u8>,
    /// The delay it added, in ms.
    pub added: f32,
    /// How much of that is more than usual.
    pub extra: f32,
    pub unusual: bool,
}

/// What is known about a ping from those to other targets at the same moment.
#[derive(Clone, Default)]
pub struct Insight {
    /// `None` without a reply.
    pub stretch: Option<Stretch>,
    /// The track whose stretch added most of an unusual delay.
    pub cause: Option<usize>,
    /// A router that did not answer, or slowly, while pings got past it.
    pub passed: bool,
}

/// Usual delay and deviation.
type Usual = Option<(f32, f32)>;

/// Work out the insights of all samples sent since `from`.
pub fn settle(tracks: &mut [Track], from: f64) {
    let half = tracks[0].interval.as_secs_f64() / 2.0;
    let mut routers: Vec<_> = (0..tracks.len())
        .filter(|i| tracks[*i].hop.is_some())
        .collect();
    routers.sort_by_key(|i| tracks[*i].hop);
    let hosts: Vec<_> = (0..tracks.len())
        .filter(|i| tracks[*i].hop.is_none())
        .collect();

    // The samples of each moment, by track, one moment after the other.
    let mut next: Vec<_> = tracks
        .iter()
        .map(|t| t.samples.partition_point(|s| s.sent < from))
        .collect();
    let first = next.clone();
    let mut moments: Vec<Option<usize>> = Vec::new();
    loop {
        let sent = |(track, i): (&Track, &usize)| track.samples.get(*i).map(|s| s.sent);
        let starts = tracks.iter().zip(&next).filter_map(sent);
        let Some(start) = starts.reduce(f64::min) else {
            break;
        };
        for (track, i) in tracks.iter().zip(&mut next) {
            let now = track.samples.get(*i).is_some_and(|s| s.sent < start + half);
            moments.push(now.then_some(*i));
            *i += usize::from(now);
        }
    }

    for moment in moments.chunks(tracks.len()) {
        let latency = |t: usize| moment[t].and_then(|i| tracks[t].samples[i].result.clone().ok());
        let fastest = |a: Option<f32>, b: Option<f32>| match (a, b) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let latencies: Vec<_> = (0..tracks.len()).map(latency).collect();
        let mut reached = latencies.clone();
        let mut passed = vec![false; tracks.len()];
        let mut behind = hosts.iter().map(|t| latencies[*t]).fold(None, fastest);
        for &t in routers.iter().rev() {
            if let Some(best) = behind {
                passed[t] = latencies[t].is_none_or(|own| own > best + LEAST);
                // Without an answer of its own, nothing is known about it.
                reached[t] = latencies[t].map(|own| own.min(best));
            }
            behind = fastest(behind, latencies[t]);
        }
        let (mut after, mut before) = (None, 0.0);
        for &t in routers.iter().chain(&hosts) {
            let stretch = reached[t].map(|ms| Stretch {
                after,
                added: (ms - before).max(0.0),
                extra: 0.0,
                unusual: false,
            });
            if let (Some(ms), Some(hop)) = (reached[t], tracks[t].hop) {
                (after, before) = (Some(hop), ms);
            }
            if let Some(i) = moment[t] {
                tracks[t].samples[i].insight = Insight {
                    stretch,
                    cause: None,
                    passed: passed[t],
                };
            }
        }
    }

    for (track, first) in tracks.iter_mut().zip(first) {
        let mut known = HashMap::new();
        for i in first..track.samples.len() {
            let Some(mut stretch) = track.samples[i].insight.stretch else {
                continue;
            };
            let block = i / BLOCK;
            let usual = *known
                .entry((block, stretch.after))
                .or_insert_with(|| usual(&track.samples, block, stretch.after));
            if let Some((usual, deviation)) = usual {
                stretch.extra = stretch.added - usual;
                stretch.unusual = stretch.extra > LEAST.max(DEVIATIONS * deviation);
                track.samples[i].insight.stretch = Some(stretch);
            }
        }
    }

    for moment in moments.chunks(tracks.len()) {
        let extra = |t: usize| {
            let stretch = tracks[t].samples[moment[t]?].insight.stretch?;
            stretch.unusual.then_some(stretch.extra)
        };
        let extras: Vec<_> = (0..tracks.len()).map(extra).collect();
        for (t, sample) in moment.iter().enumerate() {
            let Some(i) = *sample else { continue };
            if tracks[t].samples[i].result.is_err() {
                continue;
            }
            let on_the_way = way(tracks, t).filter(|t| extras[*t].is_some());
            let cause = on_the_way.max_by(|a, b| {
                extras[*a]
                    .unwrap_or(0.0)
                    .total_cmp(&extras[*b].unwrap_or(0.0))
            });
            tracks[t].samples[i].insight.cause = cause;
        }
    }
}

/// The routers that pings to a target pass, and the target itself.
fn way(tracks: &[Track], target: usize) -> impl Iterator<Item = usize> {
    (0..tracks.len()).filter(move |&t| {
        let nearer = match (tracks[t].hop, tracks[target].hop) {
            (Some(hop), Some(end)) => hop < end,
            (Some(_), None) => true,
            (None, _) => false,
        };
        t == target || nearer
    })
}

fn usual(samples: &[Sample], block: usize, after: Option<u8>) -> Usual {
    let start = block * BLOCK;
    let median = |range: Range<usize>| {
        let range = range.start..range.end.min(samples.len());
        let stretches = samples[range].iter().filter_map(|s| s.insight.stretch);
        let same = stretches.filter(|s| s.after == after);
        let mut added: Vec<_> = same.map(|s| s.added).collect();
        if added.len() < ENOUGH {
            return None;
        }
        let median = middle(&mut added);
        let mut apart: Vec<_> = added.iter().map(|ms| (ms - median).abs()).collect();
        Some((median, middle(&mut apart)))
    };
    // The first pings have none before them, and neither has a new way.
    median(start.saturating_sub(HISTORY)..start).or_else(|| median(start..start + BLOCK))
}

fn middle(values: &mut [f32]) -> f32 {
    let at = values.len() / 2;
    *values.select_nth_unstable_by(at, f32::total_cmp).1
}

/// Something in the pings of one track that is worth going to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spike {
    pub first: usize,
    /// The slowest ping of it, or the first that got lost.
    pub peak: usize,
    pub lost: bool,
}

/// Delays that are unusual and losses. Pings in a row count as one.
pub fn spikes(samples: &[Sample], range: Range<usize>) -> Vec<Spike> {
    let mut spikes: Vec<Spike> = Vec::new();
    let mut open = false;
    for i in range {
        let sample = &samples[i];
        let lost = sample.result.as_ref().is_err_and(Missing::is_lost);
        if !lost && sample.insight.cause.is_none() {
            open = false;
            continue;
        }
        let latency = |i: usize| samples[i].result.as_ref().copied().unwrap_or(0.0);
        match spikes.last_mut() {
            Some(spike) if open && spike.lost == lost && !sample.after_gap => {
                if latency(i) > latency(spike.peak) {
                    spike.peak = i;
                }
            }
            _ => spikes.push(Spike {
                first: i,
                peak: i,
                lost,
            }),
        }
        open = true;
    }
    spikes
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tone {
    Plain,
    /// Time and place, which are not what matters most.
    Quiet,
    Slow,
    Lost,
}

pub type Text = Vec<(String, Tone)>;

/// Without the tones.
pub fn plain(text: &Text) -> String {
    text.iter().map(|(part, _)| part.as_str()).collect()
}

/// "between hop 1 and hop 2", or nothing if there are no routers.
fn place(after: Option<u8>, target: &Track) -> Option<String> {
    Some(match (after, target.hop) {
        (None, None) => return None,
        (None, Some(hop)) => format!("before hop {hop}"),
        (Some(after), None) => format!("beyond hop {after}"),
        (Some(after), Some(hop)) => format!("between hop {after} and hop {hop}"),
    })
}

/// What happened to a ping of the track that is shown, and where. If `brief`,
/// it only tells the main cause of a delay.
pub fn explain(session: &Session, index: usize, brief: bool) -> Text {
    explain_ping(session, session.shown(), index, brief)
}

/// The same for any track.
fn explain_ping(session: &Session, shown: usize, index: usize, brief: bool) -> Text {
    let track = &session.tracks[shown];
    let sample = &track.samples[index];
    let time = sample.sent;
    let plain = |text: &str| vec![(text.to_owned(), Tone::Plain)];
    let others = || {
        let tracks = session.tracks.iter().enumerate();
        tracks
            .filter(|(t, other)| *t != shown && other.hop.is_none())
            .filter_map(|(_, other)| other.at(time))
    };
    match &sample.result {
        Err(missing) if !missing.is_lost() => return plain(&missing.detail()),
        Err(_) => {
            let margin = track.interval.as_secs_f64() / 2.0;
            if sample.insight.passed {
                let text = format!("{} didn’t answer, but pings got past it", track.label());
                return plain(&text);
            }
            let text = if let Some((start, end, fault)) = session
                .faults()
                .find(|(a, b, _)| (a - margin..b + margin).contains(&time))
            {
                fault.text(end - start)
            } else if others().any(|s| s.result.is_ok()) {
                format!("Only {} didn’t reply", track.label())
            } else {
                match lost_at(session, time) {
                    Some(place) => format!("Lost {place}"),
                    None => "Lost".to_owned(),
                }
            };
            return vec![(text, Tone::Lost)];
        }
        Ok(_) => {}
    }

    let mut causes: Vec<_> = way(&session.tracks, shown)
        .filter_map(|t| {
            let stretch = session.tracks[t].at(time)?.insight.stretch?;
            stretch.unusual.then_some((t, stretch))
        })
        .collect();
    let most = causes.iter().map(|(_, s)| s.extra).fold(0.0, f32::max);
    // Leave out what hardly matters.
    causes.retain(|(_, s)| s.extra * 3.0 > most);
    causes.sort_by_key(|(t, _)| (session.tracks[*t].hop.is_none(), session.tracks[*t].hop));
    let mut text = Text::new();
    if brief && causes.len() > 1 {
        causes.retain(|(_, s)| s.extra == most);
        text.push(("Mostly ".to_owned(), Tone::Plain));
    }
    for (i, (t, stretch)) in causes.iter().enumerate() {
        if i > 0 {
            text.push((" and ".to_owned(), Tone::Plain));
        }
        let place = place(stretch.after, &session.tracks[*t]);
        let place = place.unwrap_or("more than usual".to_owned());
        text.push((format!("+{:.0} ms {place}", stretch.extra), Tone::Slow));
    }
    if let [(t, _)] = causes[..]
        && t == shown
        && track.hop.is_none()
    {
        let slow = |s: &Sample| s.insight.stretch.is_none_or(|s| s.unusual);
        let mut others = others().peekable();
        if others.peek().is_some() && !others.any(slow) {
            text.push((format!(", but only to {}", track.label()), Tone::Plain));
        }
    }
    if !text.is_empty() {
        return text;
    }
    let usual = "As usual".to_owned();
    let passed = way(&session.tracks, shown).find_map(|t| {
        let sample = session.tracks[t].at(time)?;
        let router = session.tracks[t].label();
        sample.insight.passed.then(|| match sample.result {
            Ok(_) => format!("{usual}. {router} was slow to answer, but pings got past it"),
            Err(_) => format!("{usual}. {router} didn’t answer, but pings got past it"),
        })
    });
    plain(&passed.unwrap_or(usual))
}

/// Between which routers a ping got lost that nobody behind them answered.
fn lost_at(session: &Session, time: f64) -> Option<String> {
    let mut after = None;
    let mut before = None;
    for t in session.near_to_far() {
        let track = &session.tracks[t];
        let (Some(hop), Some(sample)) = (track.hop, track.at(time)) else {
            continue;
        };
        match &sample.result {
            Ok(_) => (after, before) = (Some(hop), None),
            Err(missing) if missing.is_lost() => before = before.or(Some(hop)),
            Err(_) => {}
        }
    }
    match (after, before) {
        (None, None) => None,
        (None, Some(hop)) => Some(format!("before hop {hop}")),
        (Some(after), None) => Some(format!("beyond hop {after}")),
        (Some(after), Some(hop)) => Some(format!("between hop {after} and hop {hop}")),
    }
}

/// People press late, so what they felt was within this many seconds.
const LATE: f64 = 30.0;

/// What a lost ping counts for, compared to a delay in ms.
const LOSS: f32 = 1000.0;

/// What was wrong shortly before a mark: the worst delay or loss of any host.
pub fn answer(session: &Session, mark: &Mark) -> Text {
    let quiet = |text: &str| (text.to_owned(), Tone::Quiet);
    // With long intervals there would be no ping to look at.
    let late = LATE.max(2.0 * session.interval.as_secs_f64());
    let of = |track: &Track| {
        let at = |time: f64| track.samples.partition_point(|s| s.sent <= time);
        at(mark.at - late)..at(mark.at)
    };
    let hosts = (0..session.tracks.len()).filter(|t| session.tracks[*t].hop.is_none());
    let mut tracks: Vec<_> = hosts.collect();
    if tracks.is_empty() {
        // A log can be about routers only.
        tracks.push(session.shown());
    }
    let mut worst: Option<(f32, usize, usize)> = None;
    for &t in &tracks {
        let samples = &session.tracks[t].samples;
        let range = of(&session.tracks[t]);
        for spike in spikes(samples, range.clone()) {
            let is_lost = |s: &&Sample| s.result.as_ref().is_err_and(Missing::is_lost);
            let weight = if spike.lost {
                let lost = samples[spike.first..range.end].iter().take_while(is_lost);
                LOSS * lost.count() as f32
            } else {
                let insight = &samples[spike.peak].insight;
                let cause = insight.cause.map(|cause| &session.tracks[cause]);
                let cause = cause.and_then(|track| track.at(samples[spike.peak].sent));
                let stretch = cause.and_then(|sample| sample.insight.stretch);
                stretch.map_or(0.0, |stretch| stretch.extra)
            };
            if worst.is_none_or(|(most, ..)| weight > most) {
                worst = Some((weight, t, spike.peak));
            }
        }
    }
    if let Some((_, t, index)) = worst {
        let mut text = explain_ping(session, t, index, false);
        let before = mark.at - session.tracks[t].samples[index].sent;
        text.push(match before.round() {
            0.0 => quiet(", at that moment"),
            seconds => quiet(&format!(", {seconds} s earlier")),
        });
        return text;
    }
    let host = |t: &usize| &session.tracks[*t];
    let pings = || tracks.iter().flat_map(|t| &host(t).samples[of(host(t))]);
    let not_sent = pings().any(|s| s.result.is_err());
    let text = if not_sent {
        "This computer couldn’t send pings then"
    } else if tracks.iter().any(|t| host(t).is_waiting(mark.at)) {
        "Waiting for the last ping…"
    } else if pings().next().is_none() {
        "There were no pings just before"
    } else {
        let text = "The connection looked normal".to_owned();
        let rest = quiet(". It may be the game, its server or this computer");
        return vec![(text, Tone::Plain), rest];
    };
    vec![(text.to_owned(), Tone::Plain)]
}

/// Where the delays in a range of pings were, in full and in short. `None` if
/// there are none.
pub fn summarize(session: &Session, range: Range<usize>) -> Option<(String, String)> {
    let spikes = spikes(&session.samples, range);
    let mut places: Vec<(usize, Option<u8>, String, usize)> = Vec::new();
    let mut count = 0;
    for spike in spikes.iter().filter(|s| !s.lost) {
        count += 1;
        let peak = &session.samples[spike.peak];
        let Some(t) = peak.insight.cause else {
            continue;
        };
        let track = &session.tracks[t];
        let stretch = track.at(peak.sent).and_then(|s| s.insight.stretch);
        let Some(stretch) = stretch else { continue };
        let Some(place) = place(stretch.after, track) else {
            continue;
        };
        match places.iter_mut().find(|p| p.2 == place) {
            Some(known) => known.3 += 1,
            None => places.push((t, track.hop, place, 1)),
        }
    }
    let spikes = match count {
        0 => return None,
        1 => "1 spike in view".to_owned(),
        n => format!("{n} spikes in view"),
    };
    // From near to far.
    places.sort_by_key(|(_, hop, ..)| (hop.is_none(), *hop));
    let most = places.iter().max_by_key(|p| p.3);
    Some(match (&places[..], most) {
        ([], _) | (_, None) => (spikes.clone(), spikes),
        ([(_, _, place, _)], _) => {
            let all = if count > 1 { "all " } else { "" };
            let text = format!("{spikes}, {all}{place}");
            (text.clone(), text)
        }
        (_, Some((_, _, place, most))) => {
            let each: Vec<_> = places.iter().map(|p| format!("{} {}", p.3, p.2)).collect();
            let short = if most * 2 > count {
                format!("{spikes}, mostly {place}")
            } else {
                format!("{spikes} in different places")
            };
            (format!("{spikes}: {}", each.join(", ")), short)
        }
    })
}

/// What stands out between two moments, in full and in short: the last outage
/// and the delays. `None` if nothing does.
pub fn overview(
    session: &Session,
    range: Range<usize>,
    (from, to): (f64, f64),
) -> Option<(Text, Text)> {
    let describe = |start: f64, text: String| {
        let time = session.clock(start).strftime("%H:%M:%S");
        vec![(format!("{time} · "), Tone::Quiet), (text, Tone::Plain)]
    };
    let mut faults = session.faults();
    // It takes a few seconds to be sure that no late reply will come.
    let unplaced = session.recent_outage().filter(|(start, end)| {
        !faults.any(|(a, b, fault)| fault.shared && a <= *end && b >= *start)
    });
    let outage = match unplaced {
        Some((start, _)) => Some(describe(start, "Outage, finding out where…".to_owned())),
        None => session
            .faults()
            .rfind(|(a, b, _)| *a <= to && *b >= from)
            .map(|(start, end, fault)| describe(start, fault.text(end - start))),
    };
    let quiet = |text: String| vec![(text, Tone::Quiet)];
    match (outage, summarize(session, range)) {
        (None, None) => None,
        (Some(outage), None) => Some((outage.clone(), outage)),
        (None, Some((full, short))) => Some((quiet(full), quiet(short))),
        (Some(outage), Some((_, short))) => {
            let mut full = outage.clone();
            full.push((format!(" · {short}"), Tone::Quiet));
            Some((full, outage))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lagtective_core::Target;

    /// 20 calm pings to two routers and two hosts, and then these.
    fn session(last: &[[Option<f32>; 4]]) -> Session {
        let targets = [
            Target::new("1.1.1.1", "1.1.1.1".parse().unwrap()),
            Target::new("8.8.8.8", "8.8.8.8".parse().unwrap()),
            Target::hop(1, "192.168.1.1".parse().unwrap()),
            Target::hop(2, "203.0.113.1".parse().unwrap()),
        ];
        let calm = [[Some(7.0), Some(8.0), Some(2.0), Some(4.0)]; 20];
        let all = [&calm, last].concat();
        let results = targets.into_iter().enumerate().map(|(t, target)| {
            let own = all.iter().map(|moment| moment[t]).collect();
            (target, own)
        });
        Session::recorded_all(&results.collect::<Vec<_>>())
    }

    fn explained(moment: [Option<f32>; 4]) -> String {
        let text = explain(&session(&[moment]), 20, false);
        text.into_iter().map(|(text, _)| text).collect()
    }

    #[test]
    fn a_delay_belongs_to_one_stretch() {
        let ms = |a, b, c, d| [Some(a), Some(b), Some(c), Some(d)];
        let at = |moment| explained(moment);
        assert_eq!(at(ms(27.0, 28.0, 22.0, 24.0)), "+20 ms before hop 1");
        assert_eq!(
            at(ms(27.0, 28.0, 2.0, 24.0)),
            "+20 ms between hop 1 and hop 2"
        );
        assert_eq!(at(ms(27.0, 28.0, 2.0, 4.0)), "+20 ms beyond hop 2");
        assert_eq!(
            at(ms(27.0, 8.0, 2.0, 4.0)),
            "+20 ms beyond hop 2, but only to 1.1.1.1"
        );
        assert_eq!(
            at(ms(67.0, 68.0, 22.0, 24.0)),
            "+20 ms before hop 1 and +40 ms beyond hop 2"
        );
        assert_eq!(at(ms(8.0, 9.0, 3.0, 5.0)), "As usual");
    }

    #[test]
    fn a_mark_gets_an_answer() {
        let calm = [Some(7.0), Some(8.0), Some(2.0), Some(4.0)];
        let slow = |ms: f32| calm.map(|own| own.map(|own| own + ms));
        let answered = |last: &[[Option<f32>; 4]], at: f64| {
            let mut session = session(last);
            session.mark_at(at);
            plain(&answer(&session, &session.marks[0]))
        };
        let normal = "The connection looked normal";
        assert!(answered(&[calm; 5], 24.2).starts_with(normal));
        // The worst one counts, not the last.
        let last = [slow(85.0), calm, calm, slow(40.0), calm];
        assert_eq!(answered(&last, 24.0), "+85 ms before hop 1, 4 s earlier");
        assert_eq!(answered(&last, 20.1), "+85 ms before hop 1, at that moment");
        // A loss is worse, also if only one of the hosts has it.
        let lost = [calm[0], None, calm[2], calm[3]];
        let text = answered(&[slow(85.0), lost, calm], 22.5);
        assert!(
            text.contains("8.8.8.8") && text.ends_with(", 2 s earlier"),
            "{text}"
        );
        // What came later or long before has nothing to do with it.
        assert!(answered(&[calm, slow(85.0)], 20.5).starts_with(normal));
        let long = [&[slow(85.0)][..], &[calm; 40]].concat();
        assert!(answered(&long, 55.0).starts_with(normal));
        // There is always one of the two that explain nothing.
        assert_eq!(answered(&[calm], 90.0), "There were no pings just before");
    }

    #[test]
    fn a_short_text_tells_the_main_cause() {
        let session = session(&[[Some(67.0), Some(68.0), Some(22.0), Some(24.0)]]);
        let text = explain(&session, 20, true)
            .into_iter()
            .map(|(text, _)| text);
        assert_eq!(text.collect::<String>(), "Mostly +40 ms beyond hop 2");
    }

    /// While pinging only the last pings are looked at again.
    #[test]
    fn it_does_not_matter_when_it_was_worked_out() {
        let noise = |i: usize, k: f32| ((i as f32 * (12.9 + k)).sin() * 43_758.5).fract().abs();
        let moments: Vec<_> = (0..200)
            .map(|i| {
                let slow = |k: f32| if noise(i, 9.0 + k) > 0.95 { 30.0 } else { 0.0 };
                let (a, b) = (slow(0.0), slow(1.0));
                let got = |ms: f32, k: f32| (noise(i, k) < 0.97).then(|| ms + 3.0 * noise(i, k));
                [
                    got(7.0 + a + b, 1.0),
                    got(9.0 + a + b, 2.0),
                    got(1.0 + a, 3.0),
                    got(4.0 + a, 4.0),
                ]
            })
            .collect();
        let mut session = session(&moments);
        let insights = |session: &Session| -> Vec<_> {
            let samples = session.tracks.iter().flat_map(|t| &t.samples);
            let insights = samples.map(|s| &s.insight);
            insights.map(|i| (i.stretch, i.cause, i.passed)).collect()
        };
        let whole = insights(&session);
        assert!(whole.iter().filter(|i| i.1.is_some()).count() > 10);
        for track in &mut session.tracks {
            for sample in &mut track.samples {
                sample.insight = Insight::default();
            }
        }
        let count = session.tracks[0].samples.len();
        settle_up_to(&mut session, 40);
        for end in 41..=count {
            settle_up_to(&mut session, end);
        }
        assert_eq!(insights(&session), whole);
    }

    /// Work out the insights as if only so many moments had passed.
    fn settle_up_to(session: &mut Session, end: usize) {
        let tracks = &mut session.tracks;
        let rest: Vec<_> = tracks
            .iter_mut()
            .map(|t| t.samples.split_off(end))
            .collect();
        let from = if end <= 40 {
            f64::MIN
        } else {
            end as f64 - 11.5
        };
        settle(tracks, from);
        for (track, rest) in tracks.iter_mut().zip(rest) {
            track.samples.extend(rest);
        }
    }

    #[test]
    fn routers_that_answer_slowly_are_not_to_blame() {
        let slow = [Some(7.0), Some(8.0), Some(2.0), Some(90.0)];
        assert_eq!(
            explained(slow),
            "As usual. Hop 2 was slow to answer, but pings got past it"
        );
        let silent = [Some(7.0), Some(8.0), None, Some(4.0)];
        assert_eq!(
            explained(silent),
            "As usual. Hop 1 didn’t answer, but pings got past it"
        );
        // Whatever is behind a silent router begins at the one before it.
        let session = session(&[[Some(27.0), Some(28.0), Some(2.0), None]]);
        let stretch = session.tracks[0].samples[20].insight.stretch.unwrap();
        assert_eq!((stretch.after, stretch.added), (Some(1), 25.0));
        assert!(session.tracks[3].samples[20].insight.stretch.is_none());
    }

    #[test]
    fn a_lost_ping_tells_how_far_it_got() {
        assert_eq!(
            explained([None, None, Some(2.0), None]),
            "Lost between hop 1 and hop 2"
        );
        assert_eq!(explained([None, None, None, None]), "Lost before hop 1");
        assert_eq!(
            explained([None, Some(8.0), Some(2.0), Some(4.0)]),
            "Only 1.1.1.1 didn’t reply"
        );
    }

    #[test]
    fn what_is_usual_depends_on_the_connection() {
        // A distant host that always varies by 40 ms.
        let target = Target::new("far.example", "203.0.113.9".parse().unwrap());
        let mut results: Vec<_> = (0..100)
            .map(|i| Some(200.0 + 10.0 * (i % 5) as f32))
            .collect();
        results.push(Some(245.0));
        results.push(Some(300.0));
        let session = Session::recorded_all(&[(target, results)]);
        let found = spikes(&session.samples, 0..session.samples.len());
        let peaks: Vec<_> = found.iter().map(|s| s.peak).collect();
        assert_eq!(peaks, [101]);
        let text = explain(&session, 101, false);
        assert_eq!(text[0].0, "+80 ms more than usual");
    }

    #[test]
    fn spikes_in_a_row_count_once() {
        let calm = [Some(7.0), Some(8.0), Some(2.0), Some(4.0)];
        let near = |ms: f32| {
            [
                Some(7.0 + ms),
                Some(8.0 + ms),
                Some(2.0 + ms),
                Some(4.0 + ms),
            ]
        };
        let far = [Some(37.0), Some(38.0), Some(2.0), Some(4.0)];
        let lost = [None, None, Some(2.0), None];
        let session = session(&[
            near(9.0),
            near(30.0),
            calm,
            far,
            calm,
            far,
            calm,
            lost,
            lost,
        ]);
        let all = 0..session.samples.len();
        let found: Vec<_> = spikes(&session.samples, all.clone())
            .iter()
            .map(|s| (s.first, s.peak, s.lost))
            .collect();
        assert_eq!(
            found,
            [
                (20, 21, false),
                (23, 23, false),
                (25, 25, false),
                (27, 27, true)
            ]
        );
        let (full, short) = summarize(&session, all).unwrap();
        assert_eq!(full, "3 spikes in view: 1 before hop 1, 2 beyond hop 2");
        assert_eq!(short, "3 spikes in view, mostly beyond hop 2");
        assert!(summarize(&session, 0..20).is_none());
    }
}
