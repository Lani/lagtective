//! Log files: CSV with the same columns on every line, so that a spreadsheet
//! can filter and count them.

use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::net::IpAddr;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use csv::StringRecord;
use jiff::Timestamp;

use crate::Target;
use crate::analysis::Log;
use crate::conditions::Conditions;
use crate::record::{Entry, Probe, ProbeResult, Start};

const COLUMNS: [&str; 9] = [
    "time_utc",
    "host",
    "address",
    "seq",
    "result",
    "latency_ms",
    "reply_ttl",
    "from",
    "detail",
];
const HEADER: &str = "time_utc,host,address,seq,result,latency_ms,reply_ttl,from,detail\n";

/// Spreadsheets recognise this as a date. The column says that it is UTC.
const TIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S.%3f";

/// How often to make sure that the lines are on the disk and survive a power
/// cut. A crash of the program alone loses nothing that was written.
const SYNC_INTERVAL: Duration = Duration::from_secs(5);

const UNCERTAIN: &str = "stopped while a late reply could still come";

/// Writes entries to a file on a thread of its own, as a slow disk must not
/// disturb the measurements.
pub struct LogFile {
    lines: Option<Sender<Vec<u8>>>,
    thread: Option<JoinHandle<()>>,
    problem: Arc<Mutex<Option<String>>>,
}

impl LogFile {
    /// Start a new file, replacing one that exists.
    pub fn create(path: &Path) -> io::Result<Self> {
        let mut file = File::create(path)?;
        file.write_all(HEADER.as_bytes())?;
        Ok(Self::write_to(file))
    }

    /// Continue a log, or start one if there is no such file. A file that is
    /// something else is left alone.
    pub fn append(path: &Path) -> io::Result<Self> {
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(path)?;
        let length = file.metadata()?.len();
        if length == 0 {
            file.write_all(HEADER.as_bytes())?;
        } else {
            let mut start = Vec::new();
            (&file).take(HEADER.len() as u64).read_to_end(&mut start)?;
            if start != HEADER.as_bytes() {
                return Err(not_a_log());
            }
            file.seek(SeekFrom::End(-1))?;
            let mut end = [0];
            file.read_exact(&mut end)?;
            if end != *b"\n" {
                // The last line was cut off. Do not add to it.
                file.write_all(b"\n")?;
            }
        }
        Ok(Self::write_to(file))
    }

    fn write_to(file: File) -> Self {
        let (tx, rx) = channel();
        let problem = Arc::new(Mutex::new(None));
        let shared = problem.clone();
        let thread = thread::spawn(move || {
            if let Err(e) = write_lines(file, &rx) {
                *shared.lock().unwrap_or_else(PoisonError::into_inner) = Some(e.to_string());
            }
        });
        Self {
            lines: Some(tx),
            thread: Some(thread),
            problem,
        }
    }

    /// Add entries that are about `target`.
    pub fn write(&self, target: &Target, entries: &[Entry]) {
        let mut writer = csv::Writer::from_writer(Vec::new());
        for entry in entries {
            let written = writer.write_record(to_fields(entry, target));
            debug_assert!(written.is_ok(), "memory takes any line");
        }
        if let (Ok(lines), Some(tx)) = (writer.into_inner(), &self.lines)
            && !lines.is_empty()
        {
            // This fails once writing did, which `problem` reports.
            _ = tx.send(lines);
        }
    }

    /// Why writing has stopped, if it has.
    pub fn problem(&self) -> Option<String> {
        self.problem
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Wait until everything is on the disk.
    pub fn close(mut self) -> Result<(), String> {
        self.finish();
        self.problem().map_or(Ok(()), Err)
    }

    fn finish(&mut self) {
        self.lines = None;
        if let Some(thread) = self.thread.take() {
            _ = thread.join();
        }
    }
}

impl Drop for LogFile {
    fn drop(&mut self) {
        self.finish();
    }
}

fn write_lines(mut file: File, lines: &Receiver<Vec<u8>>) -> io::Result<()> {
    let mut unsynced: Option<Instant> = None;
    loop {
        let wait = unsynced.map_or(Duration::MAX, |since| {
            SYNC_INTERVAL.saturating_sub(since.elapsed())
        });
        match lines.recv_timeout(wait) {
            Ok(lines) => {
                file.write_all(&lines)?;
                unsynced.get_or_insert_with(Instant::now);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return file.sync_all(),
        }
        if unsynced.is_some_and(|since| since.elapsed() >= SYNC_INTERVAL) {
            file.sync_data()?;
            unsynced = None;
        }
    }
}

fn to_fields(entry: &Entry, target: &Target) -> [String; 9] {
    let mut fields = <[String; 9]>::default();
    let [time, host, address, seq, result, latency, ttl, from, detail] = &mut fields;
    host.clone_from(&target.host);
    *address = target.address.to_string();
    let ip = |ip: &Option<IpAddr>| ip.map_or(String::new(), |ip| ip.to_string());
    let (at, kind) = match entry {
        Entry::Start(start) => {
            detail.clone_from(&start.settings);
            (start.time, "start")
        }
        Entry::Skipped { time, probes } => {
            *detail = format!("probes={probes}; the computer slept or was too busy");
            (*time, "skipped")
        }
        Entry::ClockChange { time, seconds } => {
            *detail = format!("seconds={seconds:.3}; the computer slept or the clock was set");
            (*time, "clock_change")
        }
        Entry::Mark { time } => {
            *detail = "the user felt lag".to_owned();
            (*time, "mark")
        }
        Entry::Conditions { time, conditions } => {
            *detail = conditions.to_string();
            (*time, "connection")
        }
        Entry::Stop { time, summary } => {
            detail.clone_from(summary);
            (*time, "stop")
        }
        Entry::Probe(probe) => {
            *seq = probe.seq.to_string();
            let kind = match &probe.result {
                ProbeResult::Reply {
                    from: sender,
                    rtt,
                    ttl: hops,
                    late,
                } => {
                    *latency = format!("{:.3}", rtt.as_secs_f64() * 1000.0);
                    *ttl = hops.map_or(String::new(), |t| t.to_string());
                    *from = sender.to_string();
                    if *late { "late" } else { "reply" }
                }
                ProbeResult::Lost { certain } => {
                    if !certain {
                        *detail = UNCERTAIN.to_owned();
                    }
                    "lost"
                }
                ProbeResult::Unreachable {
                    from: sender,
                    reason,
                } => {
                    *from = ip(sender);
                    detail.clone_from(reason);
                    "unreachable"
                }
                ProbeResult::TtlExpired { from: sender } => {
                    *from = ip(sender);
                    "ttl_expired"
                }
                ProbeResult::NotSent { reason } => {
                    detail.clone_from(reason);
                    "not_sent"
                }
                ProbeResult::Unfinished => {
                    *detail = "stopped before the timeout".to_owned();
                    "unfinished"
                }
            };
            (probe.time, kind)
        }
    };
    *time = at.strftime(TIME_FORMAT).to_string();
    *result = kind.to_owned();
    fields
}

/// Read a log file. Lines that make no sense, such as one cut off by a power
/// cut, are counted and left out.
pub fn read_log(path: &Path) -> io::Result<Log> {
    let mut log = Log::default();
    log.unreadable = read_entries(path, |target, entry| log.add(&target, entry))?;
    Ok(log)
}

/// Hand each entry of a log file to `add`, with what it is about. Returns how
/// many lines make no sense.
pub fn read_entries(path: &Path, add: impl FnMut(Target, Entry)) -> io::Result<usize> {
    read(BufReader::new(File::open(path)?), add)
}

fn read(input: impl Read, mut add: impl FnMut(Target, Entry)) -> io::Result<usize> {
    let mut reader = csv::ReaderBuilder::new().flexible(true).from_reader(input);
    match reader.byte_headers() {
        Ok(header) if header.iter().eq(COLUMNS.map(str::as_bytes)) => {}
        Err(e) if e.is_io_error() => return Err(e.into()),
        _ => return Err(not_a_log()),
    }
    let mut unreadable = 0;
    for line in reader.records() {
        match line {
            Ok(line) => match from_fields(&line) {
                Some((entry, target)) => add(target, entry),
                None => unreadable += 1,
            },
            Err(e) if e.is_io_error() => return Err(e.into()),
            Err(_) => unreadable += 1,
        }
    }
    Ok(unreadable)
}

fn not_a_log() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "not a log from Lagtective, or changed by another program",
    )
}

/// An entry and what it is about.
fn from_fields(line: &StringRecord) -> Option<(Entry, Target)> {
    if line.len() != COLUMNS.len() {
        return None;
    }
    let [time, host, address, seq, result, latency, ttl, from, detail] =
        std::array::from_fn(|i| &line[i]);
    let time = Timestamp::strptime("%Y-%m-%d %H:%M:%S%.f%z", format!("{time}+0000")).ok()?;
    let target = Target::new(host, address.parse().ok()?);
    // Where a report came from is optional, but must make sense if given.
    let sender: Option<IpAddr> = match from {
        "" => None,
        ip => Some(ip.parse().ok()?),
    };
    let millis = |name| Some(milliseconds(setting(detail, name)?.parse().ok()?)).flatten();
    let result = match result {
        "start" => {
            let start = Start {
                time,
                target: target.clone(),
                interval: millis("interval_ms")?,
                timeout: millis("timeout_ms")?,
                settings: detail.to_owned(),
            };
            return Some((Entry::Start(start), target));
        }
        "skipped" => {
            let probes = setting(detail, "probes")?.parse().ok()?;
            return Some((Entry::Skipped { time, probes }, target));
        }
        "clock_change" => {
            let seconds = setting(detail, "seconds")?.parse().ok()?;
            return Some((Entry::ClockChange { time, seconds }, target));
        }
        "connection" => {
            let conditions = Conditions::read(|name| setting(detail, name));
            return Some((Entry::Conditions { time, conditions }, target));
        }
        "mark" => return Some((Entry::Mark { time }, target)),
        "stop" => {
            let summary = detail.to_owned();
            return Some((Entry::Stop { time, summary }, target));
        }
        "reply" | "late" => ProbeResult::Reply {
            from: sender?,
            rtt: milliseconds(latency.parse().ok()?)?,
            ttl: match ttl {
                "" => None,
                ttl => Some(ttl.parse().ok()?),
            },
            late: result == "late",
        },
        "lost" => ProbeResult::Lost {
            certain: detail.is_empty(),
        },
        "unreachable" => ProbeResult::Unreachable {
            from: sender,
            reason: detail.to_owned(),
        },
        "ttl_expired" => ProbeResult::TtlExpired { from: sender },
        "not_sent" => ProbeResult::NotSent {
            reason: detail.to_owned(),
        },
        "unfinished" => ProbeResult::Unfinished,
        _ => return None,
    };
    let seq = seq.parse().ok()?;
    Some((Entry::Probe(Probe { seq, time, result }), target))
}

fn setting<'a>(settings: &'a str, name: &str) -> Option<&'a str> {
    let mut pairs = settings.split("; ").filter_map(|s| s.split_once('='));
    pairs.find(|(key, _)| *key == name).map(|(_, value)| value)
}

fn milliseconds(ms: f64) -> Option<Duration> {
    Duration::try_from_secs_f64(ms / 1000.0).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, Link, Recorder, Stats};
    use std::fs;
    use std::path::PathBuf;

    /// A file that is removed afterwards.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let name = format!("lagtective-{}-{name}.csv", std::process::id());
            let path = std::env::temp_dir().join(name);
            _ = fs::remove_file(&path);
            Self(path)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            _ = fs::remove_file(&self.0);
        }
    }

    fn results() -> Vec<ProbeResult> {
        let router = Some("10.0.0.1".parse().unwrap());
        vec![
            ProbeResult::Reply {
                from: "93.184.215.14".parse().unwrap(),
                rtt: Duration::from_micros(7123),
                ttl: Some(54),
                late: false,
            },
            ProbeResult::Reply {
                from: "2001:db8::1".parse().unwrap(),
                rtt: Duration::from_millis(1200),
                ttl: None,
                late: true,
            },
            ProbeResult::Lost { certain: true },
            ProbeResult::Lost { certain: false },
            ProbeResult::Unreachable {
                from: router,
                reason: "a \"quoted\", odd\nreason".into(),
            },
            ProbeResult::TtlExpired { from: router },
            ProbeResult::TtlExpired { from: None },
            ProbeResult::NotSent {
                reason: "Nätverket kan inte nås".into(),
            },
            ProbeResult::Unfinished,
        ]
    }

    fn target() -> Target {
        Target::new("example.com", "93.184.215.14".parse().unwrap())
    }

    fn conditions() -> Conditions {
        Conditions {
            link: Some(Link::Wifi { signal: Some(71) }),
            gateway: Some("192.168.1.1".parse().unwrap()),
            received: Some(12_500),
            sent: Some(300),
        }
    }

    fn entries() -> Vec<Entry> {
        let time = Timestamp::from_millisecond(1_782_671_400_123).unwrap();
        let (recorder, start) = Recorder::start(&target(), &Config::default());
        let mut entries = vec![start];
        for (i, result) in results().into_iter().enumerate() {
            let seq = i as u64 + 1;
            entries.push(Entry::Probe(Probe { seq, time, result }));
        }
        entries.push(Entry::Skipped { time, probes: 57 });
        let seconds = -3600.5;
        entries.push(Entry::ClockChange { time, seconds });
        entries.push(Entry::Mark { time });
        entries.push(Entry::Conditions {
            time,
            conditions: conditions(),
        });
        entries.extend(recorder.finish(&Stats::default(), "stopped"));
        entries
    }

    #[test]
    fn what_was_written_can_be_read() {
        let file = Temp::new("round-trip");
        let log = LogFile::create(&file.0).unwrap();
        log.write(&target(), &entries());
        log.close().unwrap();

        let log = read_log(&file.0).unwrap();
        assert_eq!((log.runs.len(), log.unreadable), (1, 0));
        let run = &log.runs[0];
        assert_eq!(run.start.target, target());
        assert_eq!(run.start.interval, Duration::from_secs(1));
        let read: Vec<_> = run.probes.iter().map(|p| p.result.clone()).collect();
        assert_eq!(read, results());
        assert_eq!(run.probes[0].time.as_millisecond(), 1_782_671_400_123);
        assert_eq!((run.skipped, run.clock_changes), (57, 1));
        assert_eq!(log.marks, [run.probes[0].time]);
        assert_eq!(log.conditions, [(run.probes[0].time, conditions())]);
        assert!(run.ended.is_some());
    }

    #[test]
    fn every_line_has_the_same_columns() {
        assert_eq!(HEADER.trim_end(), COLUMNS.join(","));
        for entry in entries() {
            let fields = to_fields(&entry, &target());
            assert!(!fields[0].is_empty() && !fields[4].is_empty(), "{fields:?}");
        }
    }

    #[test]
    fn a_log_is_continued_even_after_a_power_cut() {
        let file = Temp::new("append");
        for _ in 0..2 {
            let log = LogFile::append(&file.0).unwrap();
            log.write(&target(), &entries());
            log.close().unwrap();
            let whole = fs::read(&file.0).unwrap();
            fs::write(&file.0, &whole[..whole.len() - 110]).unwrap();
        }
        let log = read_log(&file.0).unwrap();
        assert_eq!((log.runs.len(), log.unreadable), (2, 2));
        assert!(log.runs.iter().all(|r| r.ended.is_none()));
        assert_eq!(log.runs[1].probes.len(), results().len());
    }

    #[test]
    fn other_files_are_left_alone() {
        let file = Temp::new("other");
        fs::write(&file.0, "name;age\nsomeone;42\n").unwrap();
        assert!(LogFile::append(&file.0).is_err());
        assert!(read_log(&file.0).is_err());
        assert_eq!(fs::read(&file.0).unwrap(), b"name;age\nsomeone;42\n");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_disk_is_reported() {
        let full = OpenOptions::new().write(true).open("/dev/full").unwrap();
        let log = LogFile::write_to(full);
        log.write(&target(), &entries());
        assert!(log.close().is_err());
    }
}
