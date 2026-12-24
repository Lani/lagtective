# ping-tool

Proof of concept cross-platform ping tool (Rust). See @README.md for layout,
usage and how to test.

## Verifying changes

Test on both Linux and Windows: each has its own backend (`linux.rs`,
`windows.rs`), so a passing run on one says nothing about the other.

On this machine Windows can be driven from WSL with `powershell.exe`:

```bash
cd /mnt/c && powershell.exe -NoProfile -Command '$env:CARGO_TARGET_DIR="$env:TEMP\ping-tool-target"; Set-Location "'"$(wslpath -w /home/lani/code/ping-tool)"'"; cargo test --locked'
```

The Rust version is pinned in `rust-toolchain.toml`.

## Versions

Keep Rust, the edition and dependencies on their latest stable releases; there
is no older toolchain or platform to support. Windows is built with MSVC only.
When Rust is updated, change `rust-toolchain.toml` and `rust-version` in
`Cargo.toml` together.
