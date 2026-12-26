use std::fmt;
use std::io::{self, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use clap::Parser;
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use lagtective_core::{
    Config, Entry, Event, Family, Log, LogFile, MAX_PAYLOAD, Outcome, Recorder, Stats, Step, Target,
};

/// Print a line. If nobody reads the output any more, stop pinging.
macro_rules! say {
    ($($arg:tt)*) => { crate::print(format_args!($($arg)*)) };
}

mod report;
mod table;

/// What to ping with `--path` if no host is given. Two providers, as one of
/// them can have a problem of its own.
const HOSTS_V4: [&str; 2] = ["1.1.1.1", "8.8.8.8"];
const HOSTS_V6: [&str; 2] = ["2606:4700:4700::1111", "2001:4860:4860::8888"];

/// Ping hosts over ICMP, without admin rights or the system ping tool.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Host names or IP addresses. Several are pinged at the same time
    #[arg(value_name = "HOST", required_unless_present_any = ["analyze", "path"])]
    hosts: Vec<String>,

    /// Also ping the nearest routers on the way, to show where a fault is.
    /// Without a host, this uses 1.1.1.1 and 8.8.8.8
    #[arg(short, long)]
    path: bool,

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

fn print(line: fmt::Arguments) {
    if writeln!(io::stdout(), "{line}").is_err() {
        STOP.store(true, Ordering::Relaxed);
    }
}

/// Exit codes follow Linux ping: 0 = got replies in time, 1 = did not,
/// 2 = error, also if nothing could be sent.
fn main() -> ExitCode {
    let args = Args::parse();
    let result = match &args.analyze {
        Some(file) => report::analyze(file).map(|()| ExitCode::SUCCESS),
        None => ping(&args).map(|stats| match stats {
            _ if stats.received > 0 => ExitCode::SUCCESS,
            _ if stats.sent == 0 && stats.not_sent > 0 => ExitCode::from(2),
            _ => ExitCode::from(1),
        }),
    };
    result.unwrap_or_else(|message| {
        eprintln!("lagtective-cli: {message}");
        ExitCode::from(2)
    })
}

/// Returns the statistics of the hosts, without those of the routers.
fn ping(args: &Args) -> Result<Stats, String> {
    let family = match (args.ipv4, args.ipv6) {
        (true, _) => Family::V4,
        (_, true) => Family::V6,
        _ => Family::Any,
    };
    let mut hosts: Vec<_> = args.hosts.iter().map(String::as_str).collect();
    if hosts.is_empty() {
        hosts.extend(if args.ipv6 { HOSTS_V6 } else { HOSTS_V4 });
    }
    let mut targets: Vec<(Target, SocketAddr)> = Vec::new();
    for host in hosts {
        let address = lagtective_core::resolve(host, family).map_err(|e| format!("{host}: {e}"))?;
        // Names can lead to the same host.
        if targets.iter().all(|(_, known)| *known != address) {
            targets.push((Target::new(host, address.ip()), address));
        }
    }
    let config = Config {
        count: args.count,
        interval: args.interval,
        timeout: args.timeout,
        payload_size: args.size.into(),
        ttl: args.ttl,
        ..Config::default()
    };
    let log = match &args.log {
        Some(path) => Some(LogFile::append(path).map_err(|e| in_file(path, e))?),
        None => None,
    };

    ctrlc::set_handler(|| STOP.store(true, Ordering::Relaxed)).map_err(|e| e.to_string())?;

    if args.path {
        let (target, address) = &targets[0];
        say!("Looking for the routers on the way to {target}");
        let hops = lagtective_core::find_path(*address, &STOP);
        if STOP.load(Ordering::Relaxed) {
            return Ok(Stats::default());
        }
        if hops.is_empty() {
            say!("None of them answers pings");
        }
        targets.retain(|(target, _)| hops.iter().all(|hop| hop.address != target.address));
        let hops = hops.into_iter().map(|hop| {
            let address = (hop.address, 0).into();
            (hop, address)
        });
        targets.splice(..0, hops);
    }
    let mut log = Output { log, warned: false };
    let result = match &targets[..] {
        [(target, address)] => ping_one(target, *address, &config, &mut log),
        _ => ping_many(&targets, &config, &mut log),
    };
    if let Some(log) = log.log
        && let Err(problem) = log.close()
    {
        return Err(format!("the log is not complete: {problem}"));
    }
    result
}

/// The log file, if there is one.
struct Output {
    log: Option<LogFile>,
    warned: bool,
}

impl Output {
    fn write(&mut self, target: &Target, entries: &[Entry]) {
        let Some(log) = &self.log else { return };
        log.write(target, entries);
        if !self.warned
            && let Some(problem) = log.problem()
        {
            eprintln!("lagtective-cli: the log is no longer written: {problem}");
            self.warned = true;
        }
    }
}

fn why_ended(result: &io::Result<Stats>) -> String {
    match result {
        Err(e) => format!("error: {e}"),
        Ok(_) if STOP.load(Ordering::Relaxed) => "stopped".to_owned(),
        Ok(_) => "count reached".to_owned(),
    }
}

fn ping_one(
    target: &Target,
    address: SocketAddr,
    config: &Config,
    log: &mut Output,
) -> Result<Stats, String> {
    let (mut recorder, start) = Recorder::start(target, config);
    log.write(target, &[start]);
    let (host, ip, size) = (&target.host, target.address, config.payload_size);
    say!("Pinging {host} ({ip}) with {size} bytes of data");
    let result = lagtective_core::run(address, config, &STOP, |event| {
        print_event(&event);
        log.write(target, &recorder.event(&event));
    });
    let stats = result.as_ref().ok().cloned().unwrap_or_default();
    log.write(target, &recorder.finish(&stats, &why_ended(&result)));
    result.map_err(|e| e.to_string())?;
    say!("\n--- {host} ---");
    report::print_stats(&stats);
    Ok(stats)
}

/// Ping several targets at the same time, and compare them at the end.
fn ping_many(
    targets: &[(Target, SocketAddr)],
    config: &Config,
    log: &mut Output,
) -> Result<Stats, String> {
    let (names, addresses): (Vec<_>, Vec<_>) =
        targets.iter().map(|(t, a)| (t.host.clone(), *a)).unzip();
    let size = config.payload_size;
    say!(
        "Pinging {} targets with {size} bytes of data",
        targets.len()
    );
    for (target, _) in targets {
        say!("  {target}");
    }
    let mut table = table::Table::new(names, config.interval);
    say!("\n{}", table.header());

    // The comparison needs all results, not only the totals.
    let mut results = Log::default();
    let mut record = |target: &Target, entries: Vec<Entry>| {
        log.write(target, &entries);
        for entry in entries {
            results.add(target, entry);
        }
    };
    let mut recorders = Vec::new();
    for (target, _) in targets {
        let (recorder, start) = Recorder::start(target, config);
        record(target, vec![start]);
        recorders.push(Some(recorder));
    }
    let mut total = Stats::default();
    let mut errors = Vec::new();
    lagtective_core::run_many(&addresses, config, &STOP, |i, step| {
        let target = &targets[i].0;
        let lines = match step {
            Step::Event(event) => {
                if let Some(recorder) = &mut recorders[i] {
                    record(target, recorder.event(&event));
                }
                table.event(i, &event)
            }
            Step::Ended(result) => {
                let stats = result.as_ref().ok().cloned().unwrap_or_default();
                if let Some(recorder) = recorders[i].take() {
                    record(target, recorder.finish(&stats, &why_ended(&result)));
                }
                if target.hop_number().is_none() {
                    total.sent += stats.sent;
                    total.received += stats.received;
                    total.not_sent += stats.not_sent;
                }
                if let Err(e) = result {
                    eprintln!("lagtective-cli: {target} is no longer pinged: {e}");
                    errors.push(e.to_string());
                }
                table.end(i)
            }
        };
        for line in lines {
            say!("{line}");
        }
    });
    if errors.len() == targets.len() {
        return Err(errors.swap_remove(0));
    }
    for group in results.groups() {
        say!("");
        report::print_comparison(&group);
    }
    Ok(total)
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
            say!("{time} {}", reason_skipped(*probes));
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

fn reason_skipped(probes: u64) -> String {
    format!("{probes} probes skipped: the computer slept or was too busy")
}

fn ms(d: Duration) -> String {
    format!("{:.3} ms", d.as_secs_f64() * 1000.0)
}
