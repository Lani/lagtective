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
- `site`: the website, see [below](#website)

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

Set `LAGTECTIVE_DATA` to a folder to try something without touching your own
settings and recordings.

"Run in background" starts another process of the same program, see
[How it fits together](PRD.md#how-it-fits-together). Without a tray it can be tried
with `lagtective --tray`, which says `ready` or what is missing, and then waits for
a line on its standard input.

### Linux (including WSL)

```bash
cargo test
cargo run -p lagtective-cli -- -c 3 1.1.1.1
```

Your group must be within the range in `net.ipv4.ping_group_range`
(check with `sysctl net.ipv4.ping_group_range`). Running the app also needs what
[the README lists for Linux](README.md#what-linux-needs).

If the tests of the app crash in a graphics driver under WSL, use the one that draws
without a graphics card:

```bash
export WGPU_BACKEND=vulkan VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json
```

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

## Releasing

Pushing a tag such as `v0.2.0` starts `.github/workflows/release.yml`, which makes
a draft release. Nothing is offered for download until the draft is published.

1. Set `version` in `Cargo.toml`, and build once so that `Cargo.lock` follows.
   Write the section `## <version>` in `CHANGELOG.md`, for users: it becomes the
   text of the release. Get both into `main`.
2. Tag a commit that has passed CI, as the release runs the tests but not the
   format check, Clippy or `cargo deny`:

   ```bash
   git switch main
   git pull --ff-only
   git tag v0.2.0
   git push origin v0.2.0
   ```

3. The workflow tests and builds on Ubuntu 22.04, so that the programs run on
   older systems, and on Windows. It makes the draft with both downloads,
   `SHA256SUMS` and the section of `CHANGELOG.md`. It fails if the tag is not the
   version in `Cargo.toml`, if `CHANGELOG.md` has nothing about that version, or
   if a Windows program needs the Visual C++ Redistributable.
4. Look at the draft under
   [Releases](https://github.com/Lani/lagtective/releases): download the files,
   check them against `SHA256SUMS` and start the programs. Then publish it.
5. Publishing the release also publishes the [website](#website) as it is at the tag,
   with the new downloads, release notes and licenses.

If something is wrong before publishing, delete the draft, if there is one, and
the tag. Then fix it on `main` and tag again:

```bash
git push --delete origin v0.2.0
git tag -d v0.2.0
```

A published version stays as it is: fix it in a new one.

## Website

[apps.lani78.com/lagtective](https://apps.lani78.com/lagtective/) is made from
`site` with [Zola](https://www.getzola.org) 0.23. The page above it,
[apps.lani78.com](https://apps.lani78.com/), is in
[Lani/lani.github.io](https://github.com/Lani/lani.github.io).

### Preview

It needs [Zola](https://github.com/getzola/zola/releases), Python 3 and `gh`, logged in.

```bash
site/prepare.py            # collect releases, licenses and drawings
zola --root site serve     # then open the address that it prints
```

Run `prepare.py` again after a change to `CHANGELOG.md` or the drawings, or after
a release. What it makes is not in git.

### Publish

`.github/workflows/site.yml` builds the website for pull requests, and publishes it
with each release. A change that gets to `main` waits for the next release, so text
about a new feature can be merged together with the feature.

To publish a correction without a release:

- **If `main` has nothing new since the release**, merge the correction and publish
  `main`, here or with the button "Run workflow" under Actions > Website:

  ```bash
  gh workflow run site.yml
  ```

- **If `main` is ahead**, it says that `CHANGELOG.md` has a version that is not
  released, and publishes nothing. Put the correction on a branch from the release,
  and publish that:

  ```bash
  git switch -c site-fix v0.2.0
  # correct and commit
  git push origin site-fix
  gh workflow run site.yml -f from=site-fix
  ```

  Get the same correction into `main` too, or the next release undoes it:
  `git cherry-pick site-fix` on a branch for `main`.

The check only sees what `CHANGELOG.md` says, so add a new feature there in the same
change.

Under Settings > Pages of this repository, the source has to be "GitHub Actions".
The domain is set in `lani.github.io`, so leave it empty here.

### Change it

- The text is in `site/content`, as Markdown. Change it together with the app. The
  release notes come from `CHANGELOG.md`; a version shows up once it is released.
- The app links to `/lagtective/`, `/lagtective/releases/` and
  `/lagtective/licenses/`, so these addresses must stay.
- The look is that of the app: `site/static/style.css` has the colours of
  `theme.rs`, and colour is only for data. Look at a change in both themes and at
  the width of a phone.
- Everything must work without JavaScript. Nothing may be loaded from other sites;
  the pages forbid it (`Content-Security-Policy` in `templates/base.html`).
- The font is `GoogleSansFlex-tabular.ttf` of the app, compressed. After a change to it:
  `fonttools ttLib.woff2 compress`.
- `site/pictures/make.sh` makes the pictures, the film and the picture of the README again, from the real app
  with invented pings. Do that when the app looks different, after a release.
