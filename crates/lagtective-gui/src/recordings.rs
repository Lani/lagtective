//! What is recorded by itself: where it is, what is in it, and how long it is
//! kept.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

use jiff::{SignedDuration, Timestamp, ZonedDateTime};
use lagtective_core::read_log;
use serde::{Deserialize, Serialize};

use crate::APP_ID;

/// Others are removed after this many days.
pub const DAYS: i64 = 30;

/// Those that are kept are in a folder of their own, so that nobody has to
/// remember which they are.
const KEPT: &str = "kept";
/// What was found out about the files, as reading them all takes a while.
const INDEX: &str = "index.ron";

/// Where everything is that belongs to this user. Set `LAGTECTIVE_DATA` to try
/// something without touching it.
pub fn data_dir() -> Option<PathBuf> {
    let dir = match std::env::var_os("LAGTECTIVE_DATA") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        // Not where the settings are, as that can be copied over the network.
        _ if cfg!(windows) => PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(APP_ID),
        _ => eframe::storage_dir(APP_ID)?,
    };
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Where the recordings are, unless the user chose another folder.
pub fn dir() -> Option<PathBuf> {
    Some(data_dir()?.join("recordings"))
}

/// Where they go if the user chooses `folder`. They get one of their own in it,
/// as old ones are removed, and that must never happen to other files.
pub fn dir_in(folder: PathBuf) -> PathBuf {
    const NAME: &str = "Lagtective recordings";
    if folder.file_name().is_some_and(|name| name == NAME) {
        folder
    } else {
        folder.join(NAME)
    }
}

/// A name for a new one, that no other has.
pub fn new_path(dir: &Path, hosts: &str, started: &ZonedDateTime) -> PathBuf {
    // Not every system allows a colon in a name, and long ones are cut off.
    let hosts: String = hosts
        .replace([':', '/', '\\'], "-")
        .chars()
        .take(80)
        .collect();
    let name = format!("{} {hosts}", started.strftime("%Y-%m-%d %H.%M.%S"));
    let mut path = dir.join(format!("{name}.csv"));
    let mut number = 1;
    while path.exists() {
        number += 1;
        path = dir.join(format!("{name} ({number}).csv"));
    }
    path
}

/// One recording, as it is listed.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub path: PathBuf,
    pub kept: bool,
    pub about: About,
}

/// What is in one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct About {
    /// In bytes. If this is another, the rest has to be found out again.
    size: u64,
    /// The hosts, with a space between them.
    pub hosts: String,
    pub start: Timestamp,
    pub end: Timestamp,
    pub marks: usize,
    /// Of the connection, not of one host only.
    pub outages: usize,
}

impl Recording {
    /// When it will be removed, unless it is kept.
    pub fn removed_on(&self) -> Timestamp {
        self.about.end + SignedDuration::from_hours(24 * DAYS)
    }

    /// Keep it, or no longer.
    pub fn keep(&mut self, keep: bool) -> std::io::Result<()> {
        let name = self.path.file_name().unwrap_or_default().to_owned();
        let Some(dir) = self.path.parent() else {
            return Ok(());
        };
        let to = match (keep, self.kept) {
            (true, false) => dir.join(KEPT),
            (false, true) => dir.parent().unwrap_or(dir).to_owned(),
            _ => return Ok(()),
        };
        fs::create_dir_all(&to)?;
        let to = to.join(name);
        // Renaming would replace what is there.
        if to.exists() {
            return Err(std::io::Error::other("there is another one with this name"));
        }
        fs::rename(&self.path, &to)?;
        self.path = to;
        self.kept = keep;
        Ok(())
    }
}

/// Remove what is too old, and list the rest, newest first. This can take a
/// while, so do it on a thread of its own.
pub fn list(dir: &Path, now: Timestamp) -> Vec<Recording> {
    let index = dir.join(INDEX);
    let known = fs::read_to_string(&index).ok();
    let known: HashMap<String, About> = known
        .and_then(|text| ron::from_str(&text).ok())
        .unwrap_or_default();
    let mut found = HashMap::new();
    let mut recordings = Vec::new();
    for (folder, kept) in [(dir.to_owned(), false), (dir.join(KEPT), true)] {
        let files = fs::read_dir(folder).into_iter().flatten().flatten();
        for file in files {
            let path = file.path();
            let size = file.metadata().map_or(0, |data| data.len());
            if path.extension().is_none_or(|end| end != "csv") {
                continue;
            }
            let name = file.file_name().to_string_lossy().into_owned();
            let about = known.get(&name).filter(|about| about.size == size);
            // One that is no recording is not ours to list or to remove.
            let Some(about) = about.cloned().or_else(|| look_at(&path, size)) else {
                continue;
            };
            let recording = Recording { path, kept, about };
            if !kept && recording.removed_on() < now && is_old(&recording.path, now) {
                _ = fs::remove_file(&recording.path);
                continue;
            }
            found.insert(name, recording.about.clone());
            recordings.push(recording);
        }
    }
    if found != known
        && let Ok(text) = ron::to_string(&found)
    {
        _ = fs::write(index, text);
    }
    recordings.sort_by_key(|recording| std::cmp::Reverse(recording.about.start));
    recordings
}

/// Whether nobody has written to a file for as long. The times in it come from
/// a clock that may have been wrong.
fn is_old(path: &Path, now: Timestamp) -> bool {
    let written = fs::metadata(path).and_then(|data| data.modified()).ok();
    let written = written.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    written.is_some_and(|time| now.as_second() - time.as_secs() as i64 > DAYS * 24 * 3600)
}

/// `None` if it is no log, or has no pings.
fn look_at(path: &Path, size: u64) -> Option<About> {
    let log = read_log(path).ok()?;
    let mut hosts: Vec<&str> = Vec::new();
    for run in &log.runs {
        let target = &run.start.target;
        if target.hop_number().is_none() && !hosts.contains(&&*target.host) {
            hosts.push(&target.host);
        }
    }
    let probes = || log.runs.iter().flat_map(|run| &run.probes);
    let groups = log.groups();
    Some(About {
        size,
        hosts: hosts.join(" "),
        start: probes().map(|probe| probe.time).min()?,
        end: probes().map(|probe| probe.time).max()?,
        marks: log.marks.len(),
        outages: groups
            .iter()
            .map(|group| group.compare().shared.len())
            .sum(),
    })
}

/// Show them in the file manager.
pub fn show_folder(dir: &Path) {
    _ = fs::create_dir_all(dir);
    let program = if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    run(Command::new(program).arg(dir));
}

fn run(command: &mut Command) {
    if let Ok(mut child) = command.spawn() {
        std::thread::spawn(move || child.wait());
    }
}

/// Show one file in the file manager, selected if that is possible.
pub fn show_file(path: &Path) {
    let path = std::path::absolute(path).unwrap_or(path.to_owned());
    if !path.exists() {
        if let Some(dir) = path.parent() {
            show_folder(dir);
        }
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // It wants quotes around the path only.
        let select = format!("/select,\"{}\"", path.display());
        run(Command::new("explorer").raw_arg(select));
    }
    #[cfg(not(windows))]
    std::thread::spawn(move || {
        if futures_lite::future::block_on(select(&path)).is_err()
            && let Some(dir) = path.parent()
        {
            show_folder(dir);
        }
    });
}

/// Most file managers on Linux listen to this.
#[cfg(not(windows))]
async fn select(path: &Path) -> ashpd::zbus::Result<()> {
    const NAME: &str = "org.freedesktop.FileManager1";
    let connection = ashpd::zbus::Connection::session().await?;
    connection
        .call_method(
            Some(NAME),
            "/org/freedesktop/FileManager1",
            Some(NAME),
            "ShowItems",
            &(vec![uri(path)], ""),
        )
        .await?;
    Ok(())
}

#[cfg(not(windows))]
fn uri(path: &Path) -> String {
    let mut uri = "file://".to_owned();
    for byte in path.as_os_str().as_encoded_bytes() {
        match byte {
            b'/' | b'-' | b'.' | b'_' | b'~' => uri.push(char::from(*byte)),
            _ if byte.is_ascii_alphanumeric() => uri.push(char::from(*byte)),
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;
    use lagtective_core::{Config, Entry, LogFile, Probe, ProbeResult, Recorder, Target};

    /// A folder that is removed afterwards.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let name = format!("lagtective-recordings-{}-{name}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Ten pings from `start` on, of which some got lost, and a mark.
    fn record(dir: &Path, name: &str, start: Timestamp) -> PathBuf {
        let target = Target::new("example.com", "93.184.215.14".parse().unwrap());
        let (_, mut first) = Recorder::start(&target, &Config::default());
        if let Entry::Start(first) = &mut first {
            first.time = start;
        }
        let time = |i: i64| start + SignedDuration::from_secs(i);
        let probe = |i: i64| {
            let result = match i {
                4..7 => ProbeResult::Lost { certain: true },
                _ => ProbeResult::Reply {
                    from: target.address,
                    rtt: std::time::Duration::from_millis(9),
                    ttl: None,
                    late: false,
                },
            };
            let (seq, time) = (i as u64 + 1, time(i));
            Entry::Probe(Probe { seq, time, result })
        };
        let mut entries = vec![first];
        entries.extend((0..10).map(probe));
        entries.push(Entry::Mark { time: time(8) });
        let path = dir.join(name);
        let file = LogFile::create(&path).unwrap();
        file.write(&target, &entries);
        file.close().unwrap();
        path
    }

    fn make_old(path: &Path, days: u64) {
        let time = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400);
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    fn names(recordings: &[Recording]) -> Vec<String> {
        let names = recordings.iter().map(|r| r.path.file_stem().unwrap());
        names
            .map(|name| name.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn old_ones_go_unless_they_are_kept() {
        let dir = Temp::new("old");
        let now = Timestamp::now();
        let ago = |days: i64| now - SignedDuration::from_hours(24 * days);
        for (name, days) in [("old.csv", 31), ("older.csv", 45), ("recent.csv", 29)] {
            make_old(&record(&dir.0, name, ago(days)), days as u64);
        }
        // Its clock was wrong, but it was written just now.
        record(&dir.0, "wrong.csv", ago(5000));
        // Not a recording.
        let other = dir.0.join("other.csv");
        fs::write(&other, "name;age\n").unwrap();
        make_old(&other, 400);

        // 20 days ago nothing was too old yet.
        let mut all = list(&dir.0, ago(20));
        assert_eq!(names(&all), ["recent", "old", "older", "wrong"]);
        let mut older = all.swap_remove(2);
        older.keep(true).unwrap();
        assert!(older.path.ends_with("kept/older.csv") && older.path.exists());

        let all = list(&dir.0, now);
        assert_eq!(names(&all), ["recent", "older", "wrong"]);
        assert_eq!(
            all.iter().map(|r| r.kept).collect::<Vec<_>>(),
            [false, true, false]
        );
        assert!(other.exists() && !dir.0.join("old.csv").exists());

        // And back, which is where it started.
        older.keep(false).unwrap();
        assert_eq!(names(&list(&dir.0, now)), ["recent", "wrong"]);
    }

    #[test]
    fn they_tell_what_is_in_them() {
        let dir = Temp::new("about");
        let start = Timestamp::from_second(1_782_640_800).unwrap();
        let path = record(&dir.0, "a.csv", start);
        let look = || list(&dir.0, start).pop().unwrap().about;
        let about = look();
        assert_eq!(
            (&*about.hosts, about.marks, about.outages),
            ("example.com", 1, 1)
        );
        assert_eq!(about.end.duration_since(about.start).as_secs(), 9);
        // The second time from the index.
        assert!(dir.0.join(INDEX).exists());
        assert_eq!(look(), about);
        // Until there is more in it.
        let file = LogFile::append(&path).unwrap();
        let target = Target::new("example.com", "93.184.215.14".parse().unwrap());
        let time = start + SignedDuration::from_secs(9);
        file.write(&target, &[Entry::Mark { time }]);
        file.close().unwrap();
        assert_eq!(look().marks, 2);
    }

    /// Old files are removed there, so it must not be a folder with others.
    #[test]
    fn a_chosen_folder_gets_one_for_recordings() {
        let own = Path::new("Documents").join("Lagtective recordings");
        assert_eq!(dir_in("Documents".into()), own);
        assert_eq!(dir_in(own.clone()), own);
    }

    #[cfg(not(windows))]
    #[test]
    fn paths_become_addresses() {
        let path = Path::new("/home/å b/2026-12-25 21.14.03 2001-db8--1 (2).csv");
        let expected = "file:///home/%C3%A5%20b/2026-12-25%2021.14.03%202001-db8--1%20%282%29.csv";
        assert_eq!(uri(path), expected);
    }

    #[test]
    fn names_are_never_used_twice() {
        let dir = Temp::new("names");
        let start: ZonedDateTime = "2026-12-25T21:14:03+01:00[Europe/Stockholm]"
            .parse()
            .unwrap();
        for name in ["", " (2)", " (3)"] {
            let path = new_path(&dir.0, "2001:db8::1", &start);
            let expected = format!("2026-12-25 21.14.03 2001-db8--1{name}.csv");
            assert_eq!(path.file_name().unwrap().to_str(), Some(&*expected));
            fs::write(path, "").unwrap();
        }
    }
}
