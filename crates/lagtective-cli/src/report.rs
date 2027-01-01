//! What a log says about the connection.

use std::collections::BTreeSet;
use std::path::Path;

use jiff::Timestamp;
use lagtective_core::{Comparison, Group, Judge, Log, Run, Stats, Target, format_span};

use crate::{in_file, local, ms, reason_skipped};

pub fn analyze(path: &Path) -> Result<(), String> {
    let log = lagtective_core::read_log(path).map_err(|e| in_file(path, e))?;
    for (i, group) in log.groups().iter().enumerate() {
        if i > 0 {
            say!("");
        }
        match group.runs[..] {
            [run] => print_run(run),
            _ => print_group(group),
        }
    }
    if log.runs.is_empty() {
        say!("The log is empty");
    }
    if !log.marks.is_empty() {
        say!("\nMoments marked as lag: {}", log.marks.len());
        for mark in &log.marks {
            say!("  {}", date(*mark));
        }
    }
    print_verdict(&log);
    if log.unreadable > 0 {
        say!("\n{} lines could not be read", log.unreadable);
    }
    Ok(())
}

/// Where the trouble is, in the same words as in the app.
pub fn print_verdict(log: &Log) {
    if log.runs.iter().all(|run| run.probes.is_empty()) {
        return;
    }
    let verdict = Judge::read(log);
    say!("\nVerdict: {}", verdict.headline(false));
    say!("  {}", verdict.reason(false));
    let too_few = || "too few pings".to_owned();
    let rows = verdict.rows().into_iter();
    let mut lines: Vec<_> = rows.map(|(name, f)| (name, f.text())).collect();
    let lost = verdict.loss_text().unwrap_or_else(too_few);
    lines.push(("Lost pings".to_owned(), lost));
    let jitter = verdict.jitter.map(|ms| format!("{ms:.1} ms"));
    lines.push(("Jitter".to_owned(), jitter.unwrap_or_else(too_few)));
    let link = verdict.link.map(|link| link.to_string());
    let link = link.unwrap_or("not recorded".to_owned());
    lines.push(("Connection".to_owned(), link));
    let width = lines.iter().map(|(name, _)| name.chars().count()).max();
    for (name, text) in &lines {
        say!("  {name:width$}  {text}", width = width.unwrap_or(0));
    }
}

fn print_run(run: &Run) {
    say!("--- {} ---", run.start.target);
    print_circumstances(&[run], run.start.time, run.end());
    print_stats(&run.stats());
    if let [half, most, nearly_all] = run.percentiles(&[50.0, 95.0, 99.0])[..] {
        let (half, most, nearly_all) = (ms(half), ms(most), ms(nearly_all));
        say!("rtt median/95%/99% = {half} / {most} / {nearly_all}");
    }

    let outages = run.outages();
    let in_outages: usize = outages.iter().map(|o| o.lost).sum();
    say!(
        "{} outages (2 or more lost in a row), {} single losses",
        outages.len(),
        run.stats().lost() as usize - in_outages
    );
    for outage in &outages {
        let (start, span) = (date(outage.start), format_span(outage.duration));
        say!("  {start}  {span}, {} lost", outage.lost);
    }
}

/// When it was, how it was set up, and what went wrong on this computer.
fn print_circumstances(runs: &[&Run], start: Timestamp, end: Timestamp) {
    say!(
        "{} to {} ({})",
        date(start),
        local(end).strftime("%Y-%m-%d %H:%M:%S %:z"),
        format_span(end.duration_since(start).unsigned_abs())
    );
    let settings: BTreeSet<_> = runs.iter().map(|run| &run.start.settings).collect();
    for settings in settings.iter().filter(|s| !s.is_empty()) {
        say!("{settings}");
    }
    if runs.iter().any(|run| run.ended.is_none()) {
        say!("The log breaks off here: the program did not end normally, or still runs");
    }
    // These affect all targets alike.
    let skipped = runs.iter().map(|run| run.skipped).max();
    if let Some(n @ 1..) = skipped {
        say!("{}", reason_skipped(n));
    }
    let clock_changes = runs.iter().map(|run| run.clock_changes).max();
    if let Some(n @ 1..) = clock_changes {
        say!("{n} jumps of the clock: the computer slept or the clock was set");
    }
}

fn print_group(group: &Group) {
    say!("--- {} targets ---", group.runs.len());
    print_circumstances(&group.runs, group.start(), group.end());
    say!("");
    print_comparison(group);
}

/// The totals of each target, and where the outages were.
pub fn print_comparison(group: &Group) {
    let names: Vec<_> = group
        .runs
        .iter()
        .map(|r| r.start.target.to_string())
        .collect();
    let width = names.iter().map(|n| n.chars().count()).max().unwrap_or(0);
    say!(
        "{:width$}  {:>7}  {:>7}  {:>6}  {:>6}  {:>10}  {:>10}  {:>7}",
        "",
        "sent",
        "lost",
        "loss",
        "late",
        "median",
        "95%",
        "outages"
    );
    let mut not_sent = 0;
    for (run, name) in group.runs.iter().zip(&names) {
        let stats = run.stats();
        not_sent = not_sent.max(stats.not_sent);
        let loss = match stats.sent {
            0 => "-".to_owned(),
            _ => format!("{:.1}%", stats.loss_percent()),
        };
        let times = run.percentiles(&[50.0, 95.0]);
        let time = |i| times.get(i).map_or("-".to_owned(), |&t| ms(t));
        say!(
            "{name:width$}  {:>7}  {:>7}  {loss:>6}  {:>6}  {:>10}  {:>10}  {:>7}",
            stats.sent,
            stats.lost(),
            stats.late,
            time(0),
            time(1),
            run.outages().len()
        );
    }
    if not_sent > 0 {
        say!("\nUp to {not_sent} per target {NOT_SENT}");
    }
    print_outages(group, &group.compare());
}

fn print_outages(group: &Group, found: &Comparison) {
    let hops = group
        .runs
        .iter()
        .filter(|r| is_hop(&r.start.target))
        .count();
    match (found.shared.len(), group.runs.len() - hops) {
        (0, _) => say!("\nNo outages of the connection"),
        (n, 1) => say!("\nOutages: {n}"),
        (n, _) => say!("\nOutages of all hosts at once: {n}"),
    }
    for outage in &found.shared {
        let place = match hops {
            0 => String::new(),
            _ => {
                let place = outage.place(Target::to_string);
                format!("  {}", place.unwrap_or("place unclear".to_owned()))
            }
        };
        say!(
            "  {}  {:>10}{place}",
            date(outage.start),
            format_span(outage.duration)
        );
    }
    if !found.partial.is_empty() {
        let n = found.partial.len();
        say!("\nOutages of one host while another answered: {n}");
        for (target, outage) in &found.partial {
            let (start, span) = (date(outage.start), format_span(outage.duration));
            say!("  {start}  {span:>10}  {target}");
        }
    }
    if !found.silent.is_empty() || !found.unreliable.is_empty() || hops > 0 {
        say!("");
    }
    if !found.silent.is_empty() {
        say!("Never answered: {}", list(&found.silent));
    }
    if !found.unreliable.is_empty() {
        say!(
            "Often did not answer while the connection worked, so not used to find the place: {}",
            list(&found.unreliable)
        );
    }
    if hops > 0 {
        say!(
            "Routers (hops) may limit or ignore pings. Loss at a hop proves nothing if the\n\
             hosts behind it answered."
        );
    }
}

fn is_hop(target: &Target) -> bool {
    target.hop_number().is_some()
}

fn list(targets: &[&Target]) -> String {
    let names: Vec<_> = targets.iter().map(|t| t.to_string()).collect();
    names.join(", ")
}

fn date(time: Timestamp) -> String {
    local(time).strftime("%Y-%m-%d %H:%M:%S").to_string()
}

const NOT_SENT: &str = "not sent because of a problem on this computer, not counted as loss";

pub fn print_stats(stats: &Stats) {
    let mut totals = format!("{} sent, {} received", stats.sent, stats.received);
    if stats.late > 0 {
        totals += &format!(", {} late", stats.late);
    }
    if stats.sent > 0 {
        totals += &format!(", {:.1}% loss", stats.loss_percent());
    }
    say!("{totals}");
    if stats.not_sent > 0 {
        say!("{} {NOT_SENT}", stats.not_sent);
    }
    if let (Some(min), Some(avg), Some(max), Some(dev)) =
        (stats.min(), stats.avg(), stats.max(), stats.std_dev())
    {
        say!(
            "rtt min/avg/max/stddev = {} / {} / {} / {}",
            ms(min),
            ms(avg),
            ms(max),
            ms(dev)
        );
    }
}
