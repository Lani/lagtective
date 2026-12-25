use std::fmt;
use std::io::{self, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use clap::Parser;
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use ping_core::{
    Config, Event, Family, LogFile, MAX_PAYLOAD, Outcome, Recorder, Run, Stats, format_span,
};

/// Ping a host over ICMP, without admin rights or the system ping tool.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Host name or IP address
    #[arg(required_unless_present = "analyze")]
    host: Option<String>,

    /// Stop after this many probes [default: run until Ctrl+C]
    #[arg(short, long, value_parser = clap::value_parser!(u64).range(1..))]
    count: Option<u64>,

    /// Seconds between probes
    #[arg(short, long, default_value = "1", value_parser = seconds)]
    interval: Duration,

    /// Seconds a reply may take; after that it is late, or lost if it never comes
    #[arg(short = 'W', long, default_value = "1", value_parser = seconds)]
    timeout: Duration,

    /// Payload size in bytes
    #[arg(short, long, default_value_t = 56, value_parser = clap::value_parser!(u16).range(..=MAX_PAYLOAD as i64))]
    size: u16,

    /// Outgoing TTL / hop limit
    #[arg(short, long, default_value_t = 64, value_parser = clap::value_parser!(u8).range(1..))]
    ttl: u8,

    /// Use IPv4 only
    #[arg(short = '4', long, conflicts_with = "ipv6")]
    ipv4: bool,

    /// Use IPv6 only
    #[arg(short = '6', long)]
    ipv6: bool,

    /// Also write every result to this CSV file, or add to it if it is a log
    #[arg(short, long, value_name = "FILE")]
    log: Option<PathBuf>,

    /// Show what a log says about the connection, instead of pinging
    #[arg(short, long, value_name = "FILE", exclusive = true)]
    analyze: Option<PathBuf>,
}

fn seconds(text: &str) -> Result<Duration, String> {
    let secs: f64 = text.parse().map_err(|_| "not a number".to_owned())?;
    if !(0.001..=86_400.0).contains(&secs) {
        return Err("must be between 0.001 and 86400".to_owned());
    }
    Ok(Duration::from_secs_f64(secs))
}

static STOP: AtomicBool = AtomicBool::new(false);

/// Print a line. If nobody reads the output any more, stop pinging.
fn print(line: fmt::Arguments) {
    if writeln!(io::stdout(), "{line}").is_err() {
        STOP.store(true, Ordering::Relaxed);
    }
}

macro_rules! say {
    ($($arg:tt)*) => { print(format_args!($($arg)*)) };
}

/// Exit codes follow Linux ping: 0 = got replies in time, 1 = did not,
/// 2 = error, also if nothing could be sent.
fn main() -> ExitCode {
    let args = Args::parse();
    let result = match (&args.analyze, &args.host) {
        (Some(file), _) => analyze(file).map(|()| ExitCode::SUCCESS),
        (None, Some(host)) => ping(host, &args).map(|stats| match stats {
            _ if stats.received > 0 => ExitCode::SUCCESS,
            _ if stats.sent == 0 && stats.not_sent > 0 => ExitCode::from(2),
            _ => ExitCode::from(1),
        }),
        // Clap has made sure that there is one.
        (None, None) => Err("no host given".to_owned()),
    };
    result.unwrap_or_else(|message| {
        eprintln!("ping-tool: {message}");
        ExitCode::from(2)
    })
}

fn ping(host: &str, args: &Args) -> Result<Stats, String> {
    let family = match (args.ipv4, args.ipv6) {
        (true, _) => Family::V4,
        (_, true) => Family::V6,
        _ => Family::Any,
    };
    let target = ping_core::resolve(host, family).map_err(|e| format!("{host}: {e}"))?;
    let config = Config {
        count: args.count,
        interval: args.interval,
        timeout: args.timeout,
        payload_size: args.size.into(),
        ttl: args.ttl,
        ..Config::default()
    };
    let mut log = match &args.log {
        Some(path) => Some(LogFile::append(path).map_err(|e| in_file(path, e))?),
        None => None,
    };

    ctrlc::set_handler(|| STOP.store(true, Ordering::Relaxed)).map_err(|e| e.to_string())?;

    let (mut recorder, start) = Recorder::start(host, target.ip(), &config);
    if let Some(log) = &mut log {
        log.write(&[start]);
    }
    say!(
        "Pinging {host} ({}) with {} bytes of data",
        target.ip(),
        args.size
    );
    let mut warned = false;
    let result = ping_core::run(target, &config, &STOP, |event| {
        print_event(&event);
        let entries = recorder.event(&event);
        if let Some(log) = &mut log {
            log.write(&entries);
            if !warned && let Some(problem) = log.problem() {
                eprintln!("ping-tool: the log is no longer written: {problem}");
                warned = true;
            }
        }
    });
    let stats = result.as_ref().ok().cloned().unwrap_or_default();
    if let Some(mut log) = log {
        let reason = match &result {
            Err(e) => format!("error: {e}"),
            Ok(_) if STOP.load(Ordering::Relaxed) => "stopped".to_owned(),
            Ok(_) => "count reached".to_owned(),
        };
        log.write(&recorder.finish(&stats, &reason));
        if let Err(problem) = log.close() {
            print_summary(host, &stats);
            return Err(format!("the log is not complete: {problem}"));
        }
    }
    result.map_err(|e| e.to_string())?;
    print_summary(host, &stats);
    Ok(stats)
}

fn in_file(path: &Path, e: io::Error) -> String {
    format!("{}: {e}", path.display())
}

/// Every line starts with the local time at which the probe was sent.
fn print_event(event: &Event) {
    match event {
        Event::Sent { .. } | Event::GaveUp { .. } => {}
        Event::Skipped { probes, time } => {
            let time = clock(*time);
            say!("{time} {probes} probes skipped: the computer slept or was too busy");
        }
        Event::Done { seq, sent, result } => print_probe(*seq, *sent, result),
        Event::Late {
            seq,
            sent,
            from,
            rtt,
            ..
        } => {
            let (sent, rtt) = (clock(*sent), ms(*rtt));
            say!("{sent} seq={seq} late reply from {from} time={rtt}");
        }
    }
}

fn print_probe(seq: u64, sent: SystemTime, result: &io::Result<Outcome>) {
    let sent = clock(sent);
    let sender = |from: &Option<IpAddr>| from.map_or(String::new(), |ip| format!(" from {ip}"));
    match result {
        Ok(Outcome::Reply {
            from,
            rtt,
            ttl,
            bytes,
        }) => {
            let ttl = ttl.map_or(String::new(), |t| format!(" ttl={t}"));
            let rtt = ms(*rtt);
            say!("{sent} {bytes} bytes from {from}: seq={seq}{ttl} time={rtt}");
        }
        Ok(Outcome::TimedOut) => say!("{sent} seq={seq} timed out"),
        Ok(Outcome::Unreachable { from, reason }) => {
            say!("{sent} seq={seq} {reason}{}", sender(from));
        }
        Ok(Outcome::TtlExpired { from }) => {
            say!("{sent} seq={seq} TTL expired{}", sender(from));
        }
        Err(e) => say!("{sent} seq={seq} not sent: {e}"),
    }
}

fn clock(time: SystemTime) -> String {
    let time = Timestamp::try_from(time).map(local);
    time.map_or(String::new(), |t| t.strftime("%H:%M:%S.%3f").to_string())
}

fn local(time: Timestamp) -> ZonedDateTime {
    time.to_zoned_datetime(TimeZone::system())
}

fn print_summary(host: &str, stats: &Stats) {
    say!("\n--- {host} ---");
    print_stats(stats);
}

fn print_stats(stats: &Stats) {
    let mut totals = format!("{} sent, {} received", stats.sent, stats.received);
    if stats.late > 0 {
        totals += &format!(", {} late", stats.late);
    }
    if stats.sent > 0 {
        totals += &format!(", {:.1}% loss", stats.loss_percent());
    }
    say!("{totals}");
    if stats.not_sent > 0 {
        say!(
            "{} not sent because of a problem on this computer, not counted as loss",
            stats.not_sent
        );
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

fn ms(d: Duration) -> String {
    format!("{:.3} ms", d.as_secs_f64() * 1000.0)
}

fn analyze(path: &Path) -> Result<(), String> {
    let log = ping_core::read_log(path).map_err(|e| in_file(path, e))?;
    for (i, run) in log.runs.iter().enumerate() {
        if i > 0 {
            say!("");
        }
        print_run(run);
    }
    if log.runs.is_empty() {
        say!("The log is empty");
    }
    if log.unreadable > 0 {
        say!("\n{} lines could not be read", log.unreadable);
    }
    Ok(())
}

fn print_run(run: &Run) {
    let (start, end) = (local(run.start.time), local(run.end()));
    say!("--- {} ({}) ---", run.start.host, run.start.address);
    say!(
        "{} to {} ({})",
        start.strftime("%Y-%m-%d %H:%M:%S"),
        end.strftime("%Y-%m-%d %H:%M:%S %:z"),
        format_span(run.end().duration_since(run.start.time).unsigned_abs())
    );
    if !run.start.settings.is_empty() {
        say!("{}", run.start.settings);
    }
    if run.ended.is_none() {
        say!("The log breaks off here: the program did not end normally, or still runs");
    }
    print_stats(&run.stats());
    if let [half, most, nearly_all] = run.percentiles(&[50.0, 95.0, 99.0])[..] {
        let (half, most, nearly_all) = (ms(half), ms(most), ms(nearly_all));
        say!("rtt median/95%/99% = {half} / {most} / {nearly_all}");
    }
    if run.skipped > 0 {
        let n = run.skipped;
        say!("{n} probes skipped: the computer slept or was too busy");
    }
    if run.clock_changes > 0 {
        let n = run.clock_changes;
        say!("{n} jumps of the clock: the computer slept or the clock was set");
    }

    let outages = run.outages();
    let in_outages: usize = outages.iter().map(|o| o.lost).sum();
    say!(
        "{} outages (2 or more lost in a row), {} single losses",
        outages.len(),
        run.stats().lost() as usize - in_outages
    );
    for outage in &outages {
        let start = local(outage.start)
            .strftime("%Y-%m-%d %H:%M:%S")
            .to_string();
        say!(
            "  {start}  {}, {} lost",
            format_span(outage.duration),
            outage.lost
        );
    }
}
