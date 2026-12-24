# ping-tool

Proof of concept cross-platform ping tool (Rust). See @README.md for layout,
usage and how to test.

## Verifying changes

Test on both Linux and Windows: each has its own backend (`linux.rs`,
`windows.rs`), so a passing run on one says nothing about the other.

On this machine Windows can be driven from WSL with `powershell.exe`:

```bash
cd /mnt/c && powershell.exe -NoProfile -Command '$env:CARGO_TARGET_DIR="$env:TEMP\ping-tool-target"; Set-Location "'"$(wslpath -w /home/lani/code/ping-tool)"'"; cargo +stable-x86_64-pc-windows-gnu test --locked'
```

- Use `+stable-x86_64-pc-windows-gnu`. The default MSVC toolchain has no
  `link.exe` here.
- Windows had Rust 1.82.0 (December 2026), while `.prototools` pins 1.100.1.
  Code must build on 1.82, the `rust-version` in `Cargo.toml`.

## Dependency constraint

`windows-sys` stays at 0.59: newer versions need `dlltool` and an assembler on
windows-gnu. `ctrlc` and the `clap` features are restricted for the same reason,
so check the Windows GNU build after updating dependencies.
