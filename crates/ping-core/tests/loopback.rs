//! Sends real ICMP packets over loopback, so it needs no network access.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ping_core::{Config, Event, Family, MAX_PAYLOAD, Outcome, Pinger, resolve, run};

fn assert_replies(host: &str, payload_size: usize) {
    let target = resolve(host, Family::Any).unwrap();
    let config = Config {
        payload_size,
        ..Config::default()
    };
    let mut pinger = Pinger::new(target, &config).unwrap();
    for seq in [1, 2, u16::MAX, 0] {
        match pinger.ping(seq).unwrap() {
            Outcome::Reply {
                from, bytes, rtt, ..
            } => {
                assert_eq!(from, target.ip());
                assert_eq!(bytes, payload_size);
                assert!(rtt < config.timeout);
            }
            other => panic!("{host} seq {seq}: {other:?}"),
        }
    }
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
    assert!(Pinger::new(target, &config).is_err());
}

#[test]
fn run_honours_count_and_stop() {
    let target = resolve("127.0.0.1", Family::V4).unwrap();
    let mut config = Config {
        count: Some(3),
        interval: Duration::from_millis(10),
        ..Config::default()
    };
    let stop = AtomicBool::new(false);
    let stats = run(target, &config, &stop, |_| {}).unwrap();
    assert_eq!((stats.sent, stats.received), (3, 3));

    config.count = None;
    let stats = run(target, &config, &stop, |event| {
        if let Event::Sent { seq: 2 } = event {
            stop.store(true, Ordering::Relaxed);
        }
    })
    .unwrap();
    assert_eq!(stats.sent, 2);
}

#[test]
fn resolve_rejects_wrong_family() {
    assert!(resolve("127.0.0.1", Family::V6).is_err());
}
