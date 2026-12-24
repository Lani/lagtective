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

## Test and run

### Linux (including WSL)

```bash
cargo test
cargo run -p ping-cli -- -c 3 1.1.1.1
```

Your group must be within the range in `net.ipv4.ping_group_range`
(check with `sysctl net.ipv4.ping_group_range`).

### Windows (PowerShell)

```powershell
cargo test
cargo run -p ping-cli -- -c 3 1.1.1.1
```

If the build fails with ``linker `link.exe` not found``, either install the
Visual Studio C++ Build Tools or use the GNU toolchain:

```powershell
cargo +stable-x86_64-pc-windows-gnu test
cargo +stable-x86_64-pc-windows-gnu run -p ping-cli -- -c 3 1.1.1.1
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
