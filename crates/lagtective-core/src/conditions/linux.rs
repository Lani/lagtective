//! Linux: the files in `/proc/net` and `/sys/class/net`.

use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

use super::{Card, Link, signal_from_dbm};

const UP: u32 = 0x1;
const REJECT: u32 = 0x200;

pub struct System;

impl System {
    pub fn new() -> Self {
        Self
    }

    pub fn look(&mut self, target: IpAddr) -> Option<Card> {
        let (name, gateway) = match target {
            IpAddr::V4(ip) => way_v4(&fs::read_to_string("/proc/net/route").ok()?, ip)?,
            IpAddr::V6(ip) => way_v6(&fs::read_to_string("/proc/net/ipv6_route").ok()?, ip)?,
        };
        let card = Path::new("/sys/class/net").join(&name);
        let bytes = |file: &str| {
            let text = fs::read_to_string(card.join("statistics").join(file)).ok()?;
            text.trim().parse().ok()
        };
        let mut id = DefaultHasher::new();
        name.hash(&mut id);
        Some(Card {
            id: id.finish(),
            link: Some(link(&card, &name)),
            gateway,
            bytes: bytes("rx_bytes").zip(bytes("tx_bytes")),
        })
    }
}

fn link(card: &Path, name: &str) -> Link {
    if card.join("wireless").exists() || card.join("phy80211").exists() {
        let signals = fs::read_to_string("/proc/net/wireless").unwrap_or_default();
        let signal = wireless(&signals, name);
        return Link::Wifi { signal };
    }
    // A card of a virtual computer looks like one with a cable.
    let bus = fs::read_link(card.join("device/subsystem")).ok();
    let bus = bus
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|b| b.to_str());
    let ethernet = fs::read_to_string(card.join("type")).is_ok_and(|t| t.trim() == "1");
    match bus {
        Some("pci" | "usb" | "platform" | "sdio" | "mdio_bus") if ethernet => Link::Cable,
        _ => Link::Other,
    }
}

/// The signal of a card in `/proc/net/wireless`.
fn wireless(text: &str, name: &str) -> Option<u8> {
    let line = text
        .lines()
        .find_map(|l| l.trim().strip_prefix(name)?.strip_prefix(':'))?;
    let level: f32 = line.split_whitespace().nth(2)?.parse().ok()?;
    signal_from_dbm(level as i32)
}

/// The card and the router that pings to an address leave by: the most exact
/// entry, and then the one with the lowest cost.
fn way_v4(table: &str, target: Ipv4Addr) -> Option<(String, Option<IpAddr>)> {
    // The numbers are as they are in memory.
    let number = |hex| u32::from_str_radix(hex, 16).ok().map(u32::from_be);
    let entries = table.lines().skip(1).filter_map(|line| {
        let parts: Vec<_> = line.split_whitespace().collect();
        let [name, network, router, flags, _, _, cost, mask, ..] = parts[..] else {
            return None;
        };
        let flags = u32::from_str_radix(flags, 16).ok()?;
        let (network, mask) = (number(network)?, number(mask)?);
        let fits = flags & UP != 0 && flags & REJECT == 0 && target.to_bits() & mask == network;
        let router = Some(Ipv4Addr::from_bits(number(router)?)).filter(|ip| !ip.is_unspecified());
        let cost = cost.parse::<u32>().ok()?;
        fits.then_some((mask, std::cmp::Reverse(cost), name, router))
    });
    let (.., name, router) = entries.max_by_key(|(mask, cost, ..)| (*mask, *cost))?;
    Some((name.to_owned(), router.map(IpAddr::V4)))
}

fn way_v6(table: &str, target: Ipv6Addr) -> Option<(String, Option<IpAddr>)> {
    let number = |hex| u128::from_str_radix(hex, 16).ok();
    let entries = table.lines().filter_map(|line| {
        let parts: Vec<_> = line.split_whitespace().collect();
        let [network, length, _, _, router, cost, _, _, flags, name] = parts[..] else {
            return None;
        };
        let flags = u32::from_str_radix(flags, 16).ok()?;
        let length = u32::from_str_radix(length, 16).ok()?;
        let mask = u128::MAX.checked_shl(128 - length).unwrap_or(0);
        let fits = flags & UP != 0
            && flags & REJECT == 0
            && target.to_bits() & mask == number(network)? & mask;
        let router = Some(Ipv6Addr::from_bits(number(router)?)).filter(|ip| !ip.is_unspecified());
        let cost = u32::from_str_radix(cost, 16).ok()?;
        fits.then_some((length, std::cmp::Reverse(cost), name, router))
    });
    let (.., name, router) = entries.max_by_key(|(length, cost, ..)| (*length, *cost))?;
    Some((name.to_owned(), router.map(IpAddr::V6)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_exact_way_is_taken() {
        let table = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n\
            wlan0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n\
            eth0\t00000000\t0100000A\t0003\t0\t0\t100\t00000000\t0\t0\t0\n\
            wlan0\t0001A8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n";
        let way = |ip: &str| way_v4(table, ip.parse().unwrap()).unwrap();
        let router = "10.0.0.1".parse().ok();
        assert_eq!(way("1.1.1.1"), ("eth0".to_owned(), router));
        assert_eq!(way("192.168.1.7"), ("wlan0".to_owned(), None));
    }

    #[test]
    fn ipv6_works_too() {
        let zero = "00000000000000000000000000000000";
        let router = "fe800000000000000000000000000001";
        let network = "20010db8000000000000000000000000";
        let table = format!(
            "{zero} 00 {zero} 00 {router} 00000064 00000001 00000000 00000003 eth0\n\
             {network} 20 {zero} 00 {zero} 00000064 00000001 00000000 00000001 wlan0\n\
             {zero} 00 {zero} 00 {zero} ffffffff 00000001 00000000 00200200 lo\n"
        );
        let way = |ip: &str| way_v6(&table, ip.parse().unwrap()).unwrap();
        assert_eq!(way("2001:db8::1"), ("wlan0".to_owned(), None));
        let router = "fe80::1".parse().ok();
        assert_eq!(way("2606:4700::1111"), ("eth0".to_owned(), router));
    }

    #[test]
    fn the_signal_is_found() {
        let text = "Inter-| sta-|   Quality        |   Discarded packets\n \
            face | tus | link level noise |  nwid  crypt   frag\n \
            wlan0: 0000   54.  -56.  -256        0      0      0\n";
        assert_eq!(wireless(text, "wlan0"), Some(88));
        assert_eq!(wireless(text, "wlan1"), None);
    }
}
