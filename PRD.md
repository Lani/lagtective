# ping-tool: product requirements and status

What the product is for, what has been built, why it was built that way, and
what is still open. Last updated 2026-12-25, at version 0.1.0.

| For | Read |
|---|---|
| Building, testing, command-line options | [README.md](README.md) |
| How the app looks, moves and words things | [crates/ping-gui/DESIGN.md](crates/ping-gui/DESIGN.md) |
| Rules for coding agents | [CLAUDE.md](CLAUDE.md) |

## Summary

ping-tool shows whether a host answers, how fast, and how that changes over
time. It is a proof of concept with a command-line tool and a desktop app on
top of one shared library. It runs on Linux and Windows without admin rights.

The first version of both is done and works. There is no release, installer or
CI yet, and no agreed plan for what comes next.

## Requirements

### Both front ends

| Requirement | Status |
|---|---|
| Works on Linux and Windows | Done |
| Needs no admin or root rights | Done; Linux depends on a system setting, see the README |
| Sends ICMP itself instead of running the system `ping` | Done |
| IPv4 and IPv6 | Done |
| Tells a timeout, an unreachable host and an expired TTL apart | Done |

### Command line (`ping-tool`)

| Requirement | Status |
|---|---|
| Set count, interval, timeout, size, TTL and IP version | Done |
| Summary at the end, also after Ctrl+C | Done |
| Exit codes that scripts can use | Done |

### Desktop app (`ping-gui`)

The brief was to limit the first version to the basics, a ping log and a graph,
and make those stand out. It should look professional and ahead of its time, be
easy to understand, and never make the user wait for an animation.

| Requirement | Status |
|---|---|
| Live latency graph that can be panned and zoomed (15 seconds to 24 hours) | Done |
| Log of every ping, newest first, that can be copied as text | Done |
| Pointing at a ping in the graph shows it in the log, and the reverse | Done |
| Current latency, average, fastest, slowest and share lost | Done |
| Light and dark theme that follows the system, with a manual choice | Done |
| Fast, physics-based motion that respects the reduced motion setting | Done |
| Start by typing, pasting a web address, or picking a recent host | Done |
| Remembers the theme and the last four hosts | Done |

## Not included

These were left out to keep the first version small. None has been ruled out,
so check with the owner before building one.

- Settings in the app. It always sends 56 bytes once a second and waits one
  second for each reply; only the command line can change this.
- More than one host at a time.
- Saving or exporting results, other than copying the log. Closing the app or
  starting a new ping discards them.
- Alerts, traceroute and running in the background.
- macOS. `ping-core` refuses to compile on anything but Linux and Windows.
- Installers, signed builds, automatic updates and CI.

## How it fits together

```
ping-cli ──┐
           ├── ping-core ──┬── linux.rs    ICMP datagram sockets
ping-gui ──┘               └── windows.rs  iphlpapi.dll
```

- `ping_core::run` sends probes one after another and blocks until it is done or
  told to stop. It reports `Event::Sent` and `Event::Done` for each probe.
- The app calls it on a background thread (`session.rs`), which passes results
  to the window over a channel. The app needs `Sent` to draw a ping that is
  still waiting for its reply.
- Network code belongs in `ping-core`, so both front ends get it.

## Decisions and why

| Decision | Why |
|---|---|
| Rust with a shared core library | One implementation of the network code for every front end |
| A separate backend for each system | Neither system's way of pinging without admin rights exists on the other |
| egui for the app | One Rust codebase, no web view to bundle, and suited to data that changes constantly. Iced, Slint, Tauri and GTK were considered |
| Controls drawn by the app itself | Stock egui controls look like a developer tool |
| Direct3D 12 on Windows | Vulkan, which would be picked first, crashed inside Intel's driver. Set `WGPU_BACKEND` to try another |
| `mundy` for system preferences | egui does not report the theme on Linux, or reduced motion everywhere |
| Google Sans Flex, embedded and modified | Looks the same on every system, and digits of equal width do not jitter |
| MSVC only on Windows | Supporting the GNU toolchain held dependencies back on old versions |
| Latest stable Rust and dependencies | The project is new and has no older platform to support |
| `rust-toolchain.toml`, not `.prototools` | rustup picks the compiler and ignores `.prototools`; proto reads both |

## Known limits

- Probes do not overlap. If a reply takes longer than the interval, the next
  probe goes out late, so an interval shorter than the latency is not kept.
- A host name is looked up once, at the start. The first address is used, and
  the app has no way to choose between IPv4 and IPv6.
- Windows does not report the reply TTL over IPv6.
- The app keeps every result in memory until the next start.
- The app used about 15% of one core and 320 MB of memory in a release build on
  one Windows machine. Nobody has tried to lower this.

## How well it is tested

Automated tests cover the statistics, real pings over loopback, reading a host
from pasted text, and the app's screens at several window sizes and in both
themes. They must be run on Linux and Windows separately.

Timeouts, expired TTLs, unknown host names and missing routes were tried by hand
with the command-line tool on both systems, and Ctrl+C on Linux.

Not checked:

- A normal Linux desktop. On Linux the app has only been run under WSL.
- A router reporting that a host is unreachable.
- IPv6 beyond loopback, because the development machine has no IPv6 connection.
- Ctrl+C in the command-line tool on Windows.

## Open questions for the owner

1. Is this meant to be released, or to stay a proof of concept? Releasing needs
   installers, CI and a license for the code; today only the font has one.
2. Who is it for: people checking their own connection, or network
   professionals? That decides whether settings and several hosts come first.
3. Is macOS wanted?

## Keeping this up to date

Update this file in the same change when a requirement is added or finished, a
decision is reversed, or an open question is answered. Leave commands to the
README and visual rules to DESIGN.md.
