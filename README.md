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

Add `-- example.com` to start pinging right away. Use `--release`: a debug
build is noticeably less smooth.

- The graph and the log are linked: point at one and the other follows.
- Drag the graph to look back, scroll to zoom.
- Losses are red bands with a cross. Otherwise colour shows latency, from teal
  (fast) to orange (slow).
- Enter starts, Esc stops, Ctrl+L goes to the host field.
- The theme follows the system unless you pick one, and so does reduced motion.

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
```

| Option | Meaning | Default |
|---|---|---|
| `-c`, `--count` | Stop after this many probes | until Ctrl+C |
| `-i`, `--interval` | Seconds between probes | 1 |
| `-W`, `--timeout` | Seconds to wait for each reply | 1 |
| `-s`, `--size` | Payload size in bytes | 56 |
| `-t`, `--ttl` | Outgoing TTL / hop limit | 64 |
| `-4`, `-6` | Use IPv4 or IPv6 only | either |

Exit codes: 0 = got replies, 1 = no replies, 2 = error.

Over IPv6, Windows does not report the reply TTL.

## Licenses

The app embeds a modified copy of Google Sans Flex (fewer axes, fixed-width
digits) under the [SIL Open Font License](crates/ping-gui/assets/GoogleSansFlex-OFL.txt).
