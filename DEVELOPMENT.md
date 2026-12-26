# Developing Lagtective

[README.md](README.md) covers what it does and how to use it.
[PRD.md](PRD.md) covers what it is for, what is done, why it was built this way
and what is still open. [PLAN.md](PLAN.md) lists what comes next. The look of
the app is described in
[crates/lagtective-gui/DESIGN.md](crates/lagtective-gui/DESIGN.md).

## Layout

- `crates/lagtective-core`: the library, shared by any front end
- `crates/lagtective-cli`: the command-line tool, `lagtective-cli`
- `crates/lagtective-gui`: the desktop app, `lagtective`

It sends ICMP echo requests itself, without running the system `ping` command:
through unprivileged ICMP datagram sockets on Linux, and the ICMP helper API
(`iphlpapi.dll`) on Windows.

## Building from source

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
(check with `sysctl net.ipv4.ping_group_range`). Running the app also needs what
[the README lists for Linux](README.md#what-linux-needs).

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
