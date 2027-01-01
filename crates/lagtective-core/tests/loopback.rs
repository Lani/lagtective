//! Sends real ICMP packets over loopback, so it needs no network access.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use lagtective_core::{
    Config, Event, Family, MAX_PAYLOAD, Outcome, Step, find_path, resolve, run, run_many,
};

fn assert_replies(host: &str, payload_size: usize) {
    let target = resolve(host, Family::Any).unwrap();
    let config = Config {
        count: Some(5),
        interval: Duration::from_millis(10),
        payload_size,
        ..Config::default()
    };
    let mut replies = Vec::new();
    let stats = run(target, &config, &AtomicBool::new(false), |event| {
        let Event::Done { seq, result, .. } = event else {
            return;
        };
        match result {
            Ok(Outcome::Reply {
                from, bytes, rtt, ..
            }) => {
                assert_eq!(*from, target.ip());
                assert_eq!(*bytes, payload_size);
                assert!(*rtt < config.timeout);
                replies.push(seq);
            }
            other => panic!("{host} seq {seq}: {other:?}"),
        }
    })
    .unwrap();
    replies.sort();
    assert_eq!(replies, [1, 2, 3, 4, 5]);
    assert_eq!((stats.sent, stats.received, stats.lost()), (5, 5, 0));
}

#[test]
fn ipv4_replies() {
    assert_replies("127.0.0.1", 56);
}

#[test]
fn ipv6_replies() {
    assert_replies("::1", 56);
}

#[test]
fn payload_size_limits() {
    assert_replies("127.0.0.1", 0);
    assert_replies("::1", 0);
    assert_replies("127.0.0.1", MAX_PAYLOAD);

    let config = Config {
        payload_size: MAX_PAYLOAD + 1,
        ..Config::default()
    };
    let target = resolve("127.0.0.1", Family::V4).unwrap();
    assert!(run(target, &config, &AtomicBool::new(false), |_| {}).is_err());
}

/// Windows lets about 256 pings to this computer wait at once, of all programs
/// together, and fails or loses the rest. See the known limits in PRD.md.
const AT_ONCE: u64 = if cfg!(windows) { 200 } else { 500 };

#[test]
fn many_probes_at_once() {
    let target = resolve("127.0.0.1", Family::V4).unwrap();
    let config = Config {
        count: Some(AT_ONCE),
        interval: Duration::ZERO,
        ..Config::default()
    };
    let stats = run(target, &config, &AtomicBool::new(false), |_| {}).unwrap();
    assert_eq!((stats.sent, stats.received), (AT_ONCE, AT_ONCE));
}

#[test]
fn stops_when_asked() {
    let target = resolve("127.0.0.1", Family::V4).unwrap();
    let config = Config {
        interval: Duration::from_millis(100),
        ..Config::default()
    };
    let stop = AtomicBool::new(false);
    let stats = run(target, &config, &stop, |event| {
        if let Event::Sent { seq: 3, .. } = event {
            stop.store(true, Ordering::Relaxed);
        }
    })
    .unwrap();
    // The third is left out if its reply was not in yet.
    assert!((2..=3).contains(&stats.sent), "{stats:?}");
    assert_eq!(stats.lost(), 0);
}

#[test]
fn resolve_rejects_wrong_family() {
    assert!(resolve("127.0.0.1", Family::V6).is_err());
}

#[test]
fn several_targets_at_once() {
    let targets = ["127.0.0.1", "::1"].map(|h| resolve(h, Family::Any).unwrap());
    let config = Config {
        count: Some(3),
        interval: Duration::from_millis(10),
        ..Config::default()
    };
    let mut received = [0, 0];
    run_many(
        &targets,
        &config,
        &AtomicBool::new(false),
        |i, step| match step {
            Step::Event(Event::Done { result, .. }) => {
                let Ok(Outcome::Reply { from, .. }) = result else {
                    panic!("{result:?}")
                };
                assert_eq!(*from, targets[i].ip());
            }
            Step::Ended(stats) => received[i] = stats.unwrap().received,
            Step::Event(_) => {}
        },
    );
    assert_eq!(received, [3, 3]);
}

#[test]
fn there_are_no_routers_on_the_way_to_this_computer() {
    let target = resolve("127.0.0.1", Family::V4).unwrap();
    assert!(find_path(target, &AtomicBool::new(false)).is_empty());
}
