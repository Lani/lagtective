# Lagtective

<img src="crates/lagtective-gui/assets/icon/lagtective.svg" alt="" width="96" align="right">

**Is it your own network, your internet provider, or the game?** Lagtective
pings the routers on the way along with the host, and shows where a delay or a
lost ping came from. It runs on Windows and Linux, and needs no admin or root
rights.

![The app, with a graph of the latency and a row of bars for each part of the way](docs/screenshot.png)

## Download

Get the newest version from
[Releases](https://github.com/Lani/lagtective/releases). There is none yet; until
then, [build it from source](#building-from-source).

| System | File | |
|---|---|---|
| Windows | `lagtective-<version>-windows-x86_64.zip` | Unpack it and start `lagtective.exe` |
| Linux | `lagtective-<version>-linux-x86_64.tar.gz` | Unpack it and start `./lagtective` |

`SHA256SUMS` lists their checksums. The programs are not signed yet, so Windows
may warn before starting one. What is new is in the
[release notes](CHANGELOG.md).

## Desktop app

Type a host and press Enter. To start right away, give it on the command line,
as in `lagtective example.com`, or give the file of a log to open it.

- Below the graph is a row for each part of the way: to the nearest routers,
  which are found by themselves, and on to each host. The bars show the delay
  that this part added. Orange is more than usual, so the row with the orange bar
  is where a spike came from. Red is a loss. A hollow block is a router that
  ignored pings while others got past it, so that is no fault.
- Point at a moment to see it in all rows at once, with the exact values at the
  right and in words above: "+30 ms between hop 1 and hop 2". Click to pin it.
- The arrows with a spike go to the previous and next spike or loss, and the dot
  with waves goes back to live. Left and Right go from ping to ping, and with
  Shift from spike to spike.
- One spike is only a hint, as each router and host gets a ping of its own. Look
  for a place that keeps coming back.
- Click the name of a row to see that host or router in the graph and the log.
- Type several hosts with spaces between them to compare them, such as
  `1.1.1.1 8.8.8.8`. That also tells an outage of one host from one of your
  connection.
- The graph and the log are linked: point at one and the other follows.
- Drag the graph to look back, scroll to zoom.
- Losses are red bands with a cross. Otherwise colour shows latency, from teal
  (fast) to orange (slow).
- Grey bands with a dash are pings that this computer could not send. They do not
  count as lost.
- The save icon above the log writes it to a file, and keeps adding to it while
  pinging. The file has the pings of all hosts and routers. The icon next to it copies the
  log that is shown as text.
- Scrolled back in the log, the arrow button returns to the newest ping.
- The folder button, Ctrl+O or dropping a file on the window shows a saved log.
- Enter starts, Esc goes back to live and then stops, Ctrl+L goes to the host
  field.
- The theme follows the system unless you pick one, and so does reduced motion.

The dialogs for files need a desktop portal on Linux, which most desktops have.

On Linux it needs Wayland or X11 and a graphics driver. A bare WSL install has
neither. On Fedora:

```bash
sudo dnf install libwayland-client libxkbcommon libxkbcommon-x11 \
  mesa-libEGL mesa-dri-drivers mesa-vulkan-drivers libX11-xcb libXcursor libXi
```

## Command line

`lagtective-cli` does the same without a window.

```
lagtective-cli [OPTIONS] <HOST>...
lagtective-cli --path [HOST]...
lagtective-cli --analyze <FILE>
```

| Option | Meaning | Default |
|---|---|---|
| `-c`, `--count` | Stop after this many probes | until Ctrl+C |
| `-i`, `--interval` | Seconds between probes | 1 |
| `-W`, `--timeout` | Seconds a reply may take | 1 |
| `-s`, `--size` | Payload size in bytes | 56 |
| `-t`, `--ttl` | Outgoing TTL / hop limit | 64 |
| `-p`, `--path` | Also ping the nearest routers on the way to the first host | off |
| `-4`, `-6` | Use IPv4 or IPv6 only | either |
| `-l`, `--log` | Also write every result to this file | no log |
| `-a`, `--analyze` | Show what a log says, instead of pinging | |

Every line starts with the local time at which the probe was sent.

Exit codes: 0 = got replies in time, 1 = did not, 2 = error, also if nothing
could be sent. With several hosts, one that replied is enough; routers do not
count.

What the results mean:

| Result | Meaning | Counts as loss |
|---|---|---|
| Reply | Came within the timeout | No |
| Late reply | Came up to 4 seconds after the timeout | No, listed as late |
| Timed out | No reply, unless a late one follows | Yes |
| Unreachable, TTL expired | The network reported a problem | Yes |
| Not sent | A problem on this computer, such as no network | No, listed apart |

Probes leave on schedule whether or not earlier ones were answered. After the
last one it waits up to 4 seconds past the timeout for late replies. Ctrl+C ends
it at once and leaves out probes that have no result yet.

Over IPv6, Windows does not report the reply TTL.

## Finding where the fault is

Pinging one host only shows that something along the way failed. To see where,
ping the routers on the way as well:

```bash
lagtective-cli --path --log connection.csv
```

This looks up which routers the pings pass, from your own up to the first one of
your internet provider, and pings them together with 1.1.1.1 and 8.8.8.8. Name
other hosts to use those instead. The results are shown side by side, and at the
end, or later with `--analyze`, it lists each outage and its place:

```
Outages of all hosts at once: 1
  2026-12-25 20:55:30       3.0 s  between hop 1 (192.168.1.1) and hop 2 (62.0.1.1)
```

- "Hop 2" is the second router on the way. The first is usually your own.
  Addresses that start with 10, 192.168 or 172.16 to 172.31 are mostly in your
  own network, but some providers use them too.
- "Beyond hop 2" means that hop 2 still answered but none of the hosts did.
- If only one of the hosts failed, your connection worked. Those outages are
  listed apart.
- Routers may limit or ignore pings. Loss at a hop proves nothing if the hosts
  behind it answered. Routers that never answer pings are left out.
- In WSL the first hop is Windows, and Windows or your router comes after it.
- The routers are looked up once, at the start.

Several hosts can also be compared without `--path`:
`lagtective-cli 1.1.1.1 example.com`.

## Logs

```bash
lagtective-cli --log connection.csv 1.1.1.1
lagtective-cli --analyze connection.csv
```

The analysis shows the loss, the latencies, and when each outage began and how
long it lasted. The app opens the same files.

A log is a CSV file with one line per probe. If several hosts were pinged, their
lines are mixed:

| Column | Contents |
|---|---|
| `time_utc` | When the probe was sent, in UTC |
| `host`, `address` | What was pinged. `host` is `hop 2` for the second router on the way |
| `seq` | Number of the probe, from 1 |
| `result` | See below |
| `latency_ms` | For `reply` and `late` |
| `reply_ttl` | TTL of the reply, if the system reports it |
| `from` | Who replied, or who reported the problem |
| `detail` | Settings, reasons and explanations |

| `result` | Meaning |
|---|---|
| `reply`, `late` | Answered within the timeout, or after it |
| `lost` | No answer |
| `unreachable`, `ttl_expired` | The network reported a problem; counts as loss |
| `not_sent` | A problem on this computer; does not count as loss |
| `unfinished` | Stopped before the timeout; does not count |
| `start`, `stop` | Begin and end of a run, with its settings and totals |
| `skipped`, `clock_change` | The computer slept, was too busy, or its clock was set |

- A lost probe is written once no late reply can come any more, 4 seconds after
  the timeout, and what follows it waits until then.
- An existing log is added to. Other files are left alone.
- If a spreadsheet shows everything in one column, or latencies as dates, it
  expects other separators. In Excel, use Data > From Text/CSV and choose comma
  as the delimiter and English as the locale. Do not save over the original:
  the result may no longer open here.

## Building from source

It sends ICMP echo requests itself, without running the system `ping` command:
through unprivileged ICMP datagram sockets on Linux, and the ICMP helper API
(`iphlpapi.dll`) on Windows.

```bash
cargo run --release -p lagtective-gui
```

Use `--release`: a debug build is noticeably less smooth.

The Rust version is pinned in `rust-toolchain.toml`, which both rustup and
[proto](https://moonrepo.dev/proto) read.

### Linux (including WSL)

```bash
cargo test
cargo run -p lagtective-cli -- -c 3 1.1.1.1
```

Your group must be within the range in `net.ipv4.ping_group_range`
(check with `sysctl net.ipv4.ping_group_range`).

### Windows (PowerShell)

Building needs the Visual Studio Build Tools with the "Desktop development with
C++" workload, which provides the MSVC linker.

```powershell
cargo test
cargo run -p lagtective-cli -- -c 3 1.1.1.1
```

### Windows, building from a WSL checkout

There is no need to copy the project. Change to its network path (run
`wslpath -w .` in WSL to get it) and keep the build output on the Windows disk:

```powershell
cd \\wsl.localhost\<distro>\home\<user>\code\ping-tool
$env:CARGO_TARGET_DIR = "$env:TEMP\lagtective-target"
```

Then run the `cargo` commands above.

## Layout

- `crates/lagtective-core`: the library, shared by any front end
- `crates/lagtective-cli`: the command-line tool, `lagtective-cli`
- `crates/lagtective-gui`: the desktop app, `lagtective`

New to the project? [PRD.md](PRD.md) covers what it is for, what is done, why it
was built this way and what is still open. [PLAN.md](PLAN.md) lists what comes
next.

## License

Copyright © 2026 Niklas Lagergren.

Lagtective is free software under the
[GNU Affero General Public License, version 3](LICENSE). Anyone may use, change
and share it. Whoever passes on a changed version, or lets others use one over a
network, has to share its source under the same license.

The app embeds a modified copy of Google Sans Flex (fewer axes, fixed-width
digits) under the [SIL Open Font License](crates/lagtective-gui/assets/GoogleSansFlex-OFL.txt).
Downloads come with the licenses of all the software that is in them.
