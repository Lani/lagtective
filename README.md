# ping-tool

Proof of concept of a cross-platform ping tool in Rust. It sends ICMP echo
requests itself, without admin or root rights and without running the system
`ping` command.

| Platform | Method |
|---|---|
| Linux | Unprivileged ICMP datagram sockets |
| Windows | ICMP helper API (`iphlpapi.dll`) |

## Layout

- `crates/ping-core`: the library, shared by any front end
- `crates/ping-cli`: the command-line tool, `ping-tool`
- `crates/ping-gui`: the desktop app, `ping-gui`

New to the project? [PRD.md](PRD.md) covers what it is for, what is done, why it
was built this way and what is still open.

## Desktop app

```
cargo run --release -p ping-gui
```

Add `-- example.com` to start pinging right away, or `-- log.csv` to open a log. Use `--release`: a debug
build is noticeably less smooth.

- The graph and the log are linked: point at one and the other follows.
- Drag the graph to look back, scroll to zoom.
- Losses are red bands with a cross. Otherwise colour shows latency, from teal
  (fast) to orange (slow).
- Grey bands with a dash are pings that this computer could not send. They do not
  count as lost.
- The save icon above the log writes it to a file, and keeps adding to it while
  pinging. The icon next to it copies the log as text.
- Scrolled back in the log, the arrow button returns to the newest ping.
- The folder button, Ctrl+O or dropping a file on the window shows a saved log.
- Enter starts, Esc stops, Ctrl+L goes to the host field.
- The theme follows the system unless you pick one, and so does reduced motion.

The dialogs for files need a desktop portal on Linux, which most desktops have.

On Linux it needs Wayland or X11 and a graphics driver. A bare WSL install has
neither. On Fedora:

```bash
sudo dnf install libwayland-client libxkbcommon libxkbcommon-x11 \
  mesa-libEGL mesa-dri-drivers mesa-vulkan-drivers libX11-xcb libXcursor libXi
```

## Test and run

The Rust version is pinned in `rust-toolchain.toml`, which both rustup and
[proto](https://moonrepo.dev/proto) read.

### Linux (including WSL)

```bash
cargo test
cargo run -p ping-cli -- -c 3 1.1.1.1
```

Your group must be within the range in `net.ipv4.ping_group_range`
(check with `sysctl net.ipv4.ping_group_range`).

### Windows (PowerShell)

Building needs the Visual Studio Build Tools with the "Desktop development with
C++" workload, which provides the MSVC linker.

```powershell
cargo test
cargo run -p ping-cli -- -c 3 1.1.1.1
```

### Windows, building from a WSL checkout

There is no need to copy the project. Change to its network path (run
`wslpath -w .` in WSL to get it) and keep the build output on the Windows disk:

```powershell
cd \\wsl.localhost\<distro>\home\<user>\code\ping-tool
$env:CARGO_TARGET_DIR = "$env:TEMP\ping-tool-target"
```

Then run the `cargo` commands above.

## Usage

```
ping-tool [OPTIONS] <HOST>
ping-tool --analyze <FILE>
```

| Option | Meaning | Default |
|---|---|---|
| `-c`, `--count` | Stop after this many probes | until Ctrl+C |
| `-i`, `--interval` | Seconds between probes | 1 |
| `-W`, `--timeout` | Seconds a reply may take | 1 |
| `-s`, `--size` | Payload size in bytes | 56 |
| `-t`, `--ttl` | Outgoing TTL / hop limit | 64 |
| `-4`, `-6` | Use IPv4 or IPv6 only | either |
| `-l`, `--log` | Also write every result to this file | no log |
| `-a`, `--analyze` | Show what a log says, instead of pinging | |

Every line starts with the local time at which the probe was sent.

Exit codes: 0 = got replies in time, 1 = did not, 2 = error, also if nothing
could be sent.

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

## Logs

```bash
ping-tool --log connection.csv 1.1.1.1
ping-tool --analyze connection.csv
```

The analysis shows the loss, the latencies, and when each outage began and how
long it lasted. The app opens the same files.

A log is a CSV file with one line per probe:

| Column | Contents |
|---|---|
| `time_utc` | When the probe was sent, in UTC |
| `host`, `address` | What was pinged |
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

## Licenses

The app embeds a modified copy of Google Sans Flex (fewer axes, fixed-width
digits) under the [SIL Open Font License](crates/ping-gui/assets/GoogleSansFlex-OFL.txt).
