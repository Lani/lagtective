//! Finds the routers between this computer and a host, the way traceroute
//! does: a probe that may only pass N routers makes the Nth one report it.

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::AtomicBool;
use std::thread;
use std::time::Duration;

use crate::{Config, Event, Outcome, Step, Target, run, run_many};

/// The provider's first router is only a few hops away.
const MAX_HOPS: u8 = 8;

/// The routers to ping along with `target` to tell where a fault is: those
/// close to this computer, up to the first one of the internet provider.
///
/// Routers that do not answer pings are left out. Takes up to 3 seconds.
pub fn find_path(target: SocketAddr, stop: &AtomicBool) -> Vec<Target> {
    let config = Config {
        count: Some(2),
        interval: Duration::from_millis(300),
        late_window: Duration::ZERO,
        ..Config::default()
    };
    let hops = trace(target, &config, stop);

    let addresses: Vec<_> = hops.iter().flatten().map(|&ip| (ip, 0).into()).collect();
    let mut answering = Vec::new();
    run_many(&addresses, &config, stop, |i, step| {
        if let Step::Event(Event::Done {
            result: Ok(Outcome::Reply { .. }),
            ..
        }) = step
        {
            answering.push(addresses[i].ip());
        }
    });
    choose(&hops, &answering)
}

/// The address of each router on the way, as far as they made themselves known.
fn trace(target: SocketAddr, config: &Config, stop: &AtomicBool) -> Vec<Option<IpAddr>> {
    let probe = |ttl| {
        let (mut router, mut arrived) = (None, false);
        let config = Config {
            ttl,
            ..config.clone()
        };
        // If this fails, pinging the host itself will too, and report it.
        _ = run(target, &config, stop, |event| {
            if let Event::Done { result, .. } = event {
                match result {
                    Ok(Outcome::TtlExpired { from }) => router = router.or(*from),
                    Ok(Outcome::Reply { .. }) => arrived = true,
                    _ => {}
                }
            }
        });
        (router, arrived)
    };
    thread::scope(|scope| {
        let probes: Vec<_> = (1..=MAX_HOPS)
            .map(|ttl| scope.spawn(move || probe(ttl)))
            .collect();
        let results = probes.into_iter().filter_map(|p| p.join().ok());
        results
            .take_while(|(_, arrived)| !arrived)
            .map(|(router, _)| router)
            .collect()
    })
}

fn choose(hops: &[Option<IpAddr>], answering: &[IpAddr]) -> Vec<Target> {
    let mut chosen: Vec<Target> = Vec::new();
    let mut public = 0;
    for (number, hop) in (1..).zip(hops) {
        let Some(address) = *hop else { continue };
        if !answering.contains(&address) || chosen.iter().any(|t| t.address == address) {
            continue;
        }
        chosen.push(Target::hop(number, address));
        public += usize::from(is_public(address));
        // Over IPv6 the user's own router has a public address too.
        if public > usize::from(address.is_ipv6()) {
            break;
        }
    }
    chosen
}

/// Whether the address is not one for networks at home or at work. Addresses
/// that providers share between customers (100.64.0.0/10) count as public.
pub(crate) fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => !(ip.is_private() || ip.is_link_local() || ip.is_loopback()),
        IpAddr::V6(ip) => !(ip.is_unique_local() || ip.is_unicast_link_local() || ip.is_loopback()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Routers by hop: "-" did not report, and "!" does not answer pings.
    fn chosen(hops: &str) -> Vec<String> {
        let (mut all, mut answering) = (Vec::new(), Vec::new());
        for hop in hops.split(' ') {
            let address = hop.trim_end_matches('!').parse().ok();
            all.push(address);
            answering.extend(address.filter(|_| !hop.ends_with('!')));
        }
        let chosen = choose(&all, &answering);
        chosen.iter().map(Target::to_string).collect()
    }

    #[test]
    fn stops_at_the_first_router_of_the_provider() {
        assert_eq!(
            chosen("192.168.1.1 203.0.113.1 203.0.113.9"),
            ["hop 1 (192.168.1.1)", "hop 2 (203.0.113.1)"]
        );
        assert_eq!(
            chosen("172.23.128.1 10.0.0.1 100.64.0.1 203.0.113.1"),
            [
                "hop 1 (172.23.128.1)",
                "hop 2 (10.0.0.1)",
                "hop 3 (100.64.0.1)"
            ]
        );
        assert_eq!(
            chosen("2001:db8:1::1 2001:db8:2::1 2001:db8:3::1"),
            ["hop 1 (2001:db8:1::1)", "hop 2 (2001:db8:2::1)"]
        );
    }

    #[test]
    fn silent_routers_are_passed_over() {
        assert_eq!(
            chosen("192.168.1.1 - 203.0.113.1! 203.0.113.9"),
            ["hop 1 (192.168.1.1)", "hop 4 (203.0.113.9)"]
        );
        assert!(chosen("- -").is_empty());
    }
}
