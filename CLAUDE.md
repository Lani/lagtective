# Lagtective

Cross-platform ping tool (Rust) that shows where lag comes from. See
@README.md for usage and @DEVELOPMENT.md for layout, building and testing. README.md is for users only;
anything about developing goes in DEVELOPMENT.md.

Before planning or adding a feature, read [PRD.md](PRD.md): requirements and their
status, what was left out, past decisions with reasons, and known limits. Update
it in the same change when any of that changes. [PLAN.md](PLAN.md) lists the
planned work; tick off what you finish.

## What goes with every change

A change that users can notice is only done once everything that describes or shows it
is right. Before you call it done, search all of these for what changed (also for the
old names of buttons and settings), and update them in the same change:

- [ ] `CHANGELOG.md`, for users
- [ ] `README.md`
- [ ] The website: the manual in `site/content/manual`, and the other pages in
      `site/content` and `site/templates`, such as `privacy.md` when what is saved, or
      where, changes
- [ ] Pictures and films, if what they show looks different: `site/static/pictures` and
      `docs/screenshot.png`, made with `site/pictures/make.sh`. Look at them, and
      check their `alt` texts
- [ ] `PRD.md`, `PLAN.md` and `DEVELOPMENT.md`
- [ ] `crates/lagtective-gui/DESIGN.md`, for anything visible
- [ ] `--help` and the texts in the app itself

Say at the end which of them changed, and which needed nothing.

## Verifying changes

Test on both Linux and Windows: each has its own backend (`linux.rs`,
`windows.rs`), so a passing run on one says nothing about the other.

On this machine Windows can be driven from WSL with `powershell.exe`:

```bash
cd /mnt/c && powershell.exe -NoProfile -Command '$env:CARGO_TARGET_DIR="$env:TEMP\lagtective-target"; Set-Location "'"$(wslpath -w /home/lani/code/ping-tool)"'"; cargo test --locked'
```

The Rust version is pinned in `rust-toolchain.toml`.

## GUI

**Before adding or changing anything visible, read
[crates/lagtective-gui/DESIGN.md](crates/lagtective-gui/DESIGN.md).** It covers the design
goals, colour, type, motion, controls, dialogs and wording. In short:

- `lagtective-gui` uses egui but draws its own controls (`widgets.rs`). Do not add
  stock egui buttons or checkboxes.
- Controls are monochrome; colour is only for data (`theme.rs`).
- Animate with `Spring` (`motion.rs`), and never make input wait for motion.
- Look at the result after visual changes. The UI tests save images if
  `LAGTECTIVE_SHOTS` is set to a folder. This needs a graphics driver; WSL here
  has Mesa's.

## Versions

Keep Rust, the edition and dependencies on their latest stable releases; there
is no older toolchain or platform to support. Windows is built with MSVC only.
When Rust is updated, change `rust-toolchain.toml` and `rust-version` in
`Cargo.toml` together.
