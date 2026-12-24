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

## GUI

`ping-gui` uses egui but draws its own controls (`widgets.rs`).

- Controls are monochrome; colour is only for data (`theme.rs`).
- Animate with `Spring` (`motion.rs`), never with fixed-length animations, and
  never make input wait for motion. This also gives reduced motion for free.
- Look at the result after visual changes. The UI tests save images if
  `PING_GUI_SHOTS` is set to a folder. This needs a GPU driver, so on this
  machine run them on Windows.

## Versions

Keep Rust, the edition and dependencies on their latest stable releases; there
is no older toolchain or platform to support. Windows is built with MSVC only.
When Rust is updated, change `rust-toolchain.toml` and `rust-version` in
`Cargo.toml` together.
