use std::io;
use std::net::IpAddr;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use clap::Parser;
use ping_core::{Config, Event, Family, MAX_PAYLOAD, Outcome, Stats};

/// Ping a host over ICMP, without admin rights or the system ping tool.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Host name or IP address
    host: String,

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
}

fn seconds(text: &str) -> Result<Duration, String> {
    let secs: f64 = text.parse().map_err(|_| "not a number".to_owned())?;
    if !(0.001..=86_400.0).contains(&secs) {
        return Err("must be between 0.001 and 86400".to_owned());
    }
    Ok(Duration::from_secs_f64(secs))
}

static STOP: AtomicBool = AtomicBool::new(false);

/// Exit codes follow Linux ping: 0 = got replies in time, 1 = did not,
/// 2 = error, also if nothing could be sent.
fn main() -> ExitCode {
    match ping(Args::parse()) {
        Ok(stats) if stats.received > 0 => ExitCode::SUCCESS,
        Ok(stats) if stats.sent == 0 && stats.not_sent > 0 => ExitCode::from(2),
        Ok(_) => ExitCode::from(1),
        Err(message) => {
            eprintln!("ping-tool: {message}");
            ExitCode::from(2)
        }
    }
}

fn ping(args: Args) -> Result<Stats, String> {
    let family = match (args.ipv4, args.ipv6) {
        (true, _) => Family::V4,
        (_, true) => Family::V6,
        _ => Family::Any,
    };
    let target =
        ping_core::resolve(&args.host, family).map_err(|e| format!("{}: {e}", args.host))?;
    let config = Config {
        count: args.count,
        interval: args.interval,
        timeout: args.timeout,
        payload_size: args.size.into(),
        ttl: args.ttl,
        ..Config::default()
    };

    ctrlc::set_handler(|| STOP.store(true, Ordering::Relaxed)).map_err(|e| e.to_string())?;

    println!(
        "Pinging {} ({}) with {} bytes of data",
        args.host,
        target.ip(),
        args.size
    );
    let stats = ping_core::run(target, &config, &STOP, |event| match event {
        Event::Sent { .. } => {}
        Event::Done { seq, result } => print_probe(seq, result),
        Event::Late { seq, from, rtt } => {
            println!("seq={seq} late reply from {from} time={}", ms(rtt));
        }
    })
    .map_err(|e| e.to_string())?;
    print_summary(&args.host, &stats);
    Ok(stats)
}

fn print_probe(seq: u64, result: &io::Result<Outcome>) {
    let sender = |from: &Option<IpAddr>| from.map_or(String::new(), |ip| format!(" from {ip}"));
    match result {
        Ok(Outcome::Reply {
            from,
            rtt,
            ttl,
            bytes,
        }) => {
            let ttl = ttl.map_or(String::new(), |t| format!(" ttl={t}"));
            println!(
                "{bytes} bytes from {from}: seq={seq}{ttl} time={}",
                ms(*rtt)
            );
        }
        Ok(Outcome::TimedOut) => println!("seq={seq} timed out"),
        Ok(Outcome::Unreachable { from, reason }) => {
            println!("seq={seq} {reason}{}", sender(from));
        }
        Ok(Outcome::TtlExpired { from }) => println!("seq={seq} TTL expired{}", sender(from)),
        Err(e) => println!("seq={seq} not sent: {e}"),
    }
}

fn print_summary(host: &str, stats: &Stats) {
    println!("\n--- {host} ---");
    let mut totals = format!("{} sent, {} received", stats.sent, stats.received);
    if stats.late > 0 {
        totals += &format!(", {} late", stats.late);
    }
    if stats.sent > 0 {
        totals += &format!(", {:.1}% loss", stats.loss_percent());
    }
    println!("{totals}");
    if stats.not_sent > 0 {
        println!(
            "{} not sent because of a problem on this computer, not counted as loss",
            stats.not_sent
        );
    }
    if let (Some(min), Some(avg), Some(max), Some(dev)) =
        (stats.min(), stats.avg(), stats.max(), stats.std_dev())
    {
        println!(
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
