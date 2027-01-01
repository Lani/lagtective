# Plan

**Goal:** home users find out whether lag comes from their own network, their
provider or the game, and can prove it to themselves and to the provider.

Size is S, M or L. The steps are in
the suggested order: first what blocks a release, then what makes the app worth
telling others about. Tick off what is finished, and move decisions with
their reasons to [PRD.md](PRD.md).

## Decisions

All settled. The reasons are in the [PRD](PRD.md#decisions-and-why).

- The name is **Lagtective**, the license **AGPL-3.0**, and the home page
  **apps.lani78.com/lagtective**.
- **The repository becomes public** in step 1, once the name and the license are in.
- **Recordings are saved by themselves** and removed after 30 days, unless kept. A
  setting turns it off, and another one chooses the folder.
- **Addresses** that the app links to, so they must not change:
  `https://apps.lani78.com/lagtective/` for the website, with `releases/` below
  it for the release notes and `licenses/` for the licenses. The source is at
  `https://github.com/Lani/lagtective`.

## Step 1: Name, icon and first release (M)

- [x] Rename the project and the crates to Lagtective. The programs become
      `lagtective` for the app and `lagtective-cli`. Nothing has to keep working
      under the old names, as the project was private so far. Check trademarks
      and app stores for the name first. The repository on GitHub is already
      `Lani/lagtective`
- [x] **A new icon** that is flashy and fits the name: a magnifying glass whose
      lens shows a ping line with one spike, in the teal and orange of the app
- [x] Use it for the window, the program file, the website and the README. Add
      version details to the Windows program file
- [x] Add `LICENSE`, and collect the licenses of all dependencies into the
      download, as most require that (`cargo-about`). Check them with `cargo-deny`
- [x] **CI for pull requests:** format, clippy and all tests on Linux and
      Windows. The UI tests need a software graphics driver on the runners. Tests
      that need the internet stay manual, as runners may block pings
- [x] Set from the start what is awkward to change later, as every package format
      builds on it:
  - The app ID `com.lani78.Lagtective` (done)
  - One pattern for download names, such as `lagtective-0.2.0-linux-x86_64.tar.gz`
    (done)
  - The version number in one place, `Cargo.toml` (done)
  - The icon in all sizes, a Linux desktop file and an app description (done)
- [x] **Release workflow:** pushing a tag `v0.2.0` tests, builds and creates a
      draft release on GitHub, to look at before publishing. With checksums
- [x] **Downloads:** a zip for Windows and a tar.gz for Linux, each with the app
      and the command-line tool. Built on the oldest supported Ubuntu, so that it
      runs on older systems too
- [x] Release notes in `CHANGELOG.md`, written for users. The workflow copies the
      section of the version to the release
- [x] README for users first: picture, download, what it answers. Move building
      from source further down
- [x] Make the repository public, as the last thing before the release. Read
      through the history first, as it becomes public too

We write the release workflow ourselves, and add each package format as a step
of its own when it is wanted (step 7).
[dist](https://github.com/axodotdev/cargo-dist) would not save work, as it builds
neither deb, rpm nor Flatpak.

GitHub's normal runners are
[free for public repositories](https://docs.github.com/en/billing/concepts/product-billing/github-actions);
private ones have a monthly allowance, and only members can download releases.

## Step 2: Website (M)

The first version is up, for what 0.2.0 can do. How to work on it is in
[DEVELOPMENT.md](DEVELOPMENT.md#website).

On GitHub Pages, which is
[free for public repositories](https://docs.github.com/en/pages/getting-started-with-github-pages/about-github-pages).

- [x] **apps.lani78.com**, in a repository of its own called `lani.github.io`: the
      page "Apps by Lani" with a card for each app. In the DNS at WordPress.com it
      takes one CNAME record, `apps` → `lani.github.io`. Every project then
      [gets its page below it](https://docs.github.com/en/pages/configuring-a-custom-domain-for-your-github-pages-site/about-custom-domains-and-github-pages)
- [x] **An "Apps by Lani" logo** for the website and the about screens of all
      apps: a small line of text with a mark, that stays in the background. As
      SVG, in light, dark and one colour, kept in that repository
- [ ] **apps.lani78.com/lagtective**, in this repository so that it changes along
      with the app:
  - [x] Landing page: what it answers in one sentence, a moving picture of the
        app, and one button that offers the download for the visitor's system
  - [ ] Features, each with a picture: where the lag is, the verdict and running
        in the background (done), the report
  - [x] Downloads, with checksums and older versions, taken from the releases
  - [x] Release notes, made from `CHANGELOG.md`, so they are written once
  - [x] Manual: first start, reading the graph and the rows, logs, the command
        line, settings, the verdict, running in the background
  - [ ] Knowledge base, one question per page, as people search for them: "Is it
        my Wi-Fi or my provider?", "What is a hop?", "How sure is the result?",
        "How do I complain to my provider?", "Which host is near my game?"
  - [x] Privacy: nothing is collected. That goes for the website too, so no
        cookies or trackers
  - [x] Licenses, taken from the newest download
- [x] At the bottom of every page: "Made with Claude & (sign of the horns)", with the
      links described under About below
- [x] Built from Markdown with [Zola](https://www.getzola.org), one program
      without dependencies, and published by a workflow with each release
- [x] Look: colours and font of the app, light and dark, readable on a phone and
      without JavaScript

The rest grows with the app: a feature is finished when the manual describes it.
The website goes live with each release, so a page about a new feature is merged
together with it.

## Step 3: Easier to start, settings and about (M)

- [x] **Several hosts:** change the hint in the field to "Hosts or IP addresses",
      which is shorter than today, and make `1.1.1.1  8.8.8.8` the first
      suggestion below it. An example teaches this better than a longer text,
      which would be cut off in small windows
- [x] **Remove a recent host:** a cross at the right of the entry when it is
      pointed at or has the focus, and the Delete key. The entry keeps its size,
      and the others close the gap. The built-in suggestions have no cross
- [x] **Settings**, the first dialog, behind a gear next to the theme switch:
  - Interval, timeout, packet size, TTL, IPv4 or IPv6, stop after a number of
    pings, and whether to look for routers, as in the command line
  - Later also the shortcut, and whether and where recordings are kept
  - Changes apply to the next start. One button restores the defaults
- [x] **About**, opened from the settings: icon, version, links to the website, the
      source, the release notes and the licenses, and the "Apps by Lani" logo.
      The AGPL wants the copyright, the license and where to get the source shown
  - At the bottom: "Made with Claude & (sign of the horns)". "Claude" is text and
    links to [claude.ai](https://claude.ai), the horns are an icon and link to the
    band [Orbit Culture](https://www.orbitculture.com)
  - The horns are drawn for this, in the style of the other icons, as the font of
    the app has no emoji
  - No Claude logo, as Anthropic's logos
    [need approval](https://www.anthropic.com/legal/trademark-guidelines)
  - No splash screen: the app starts at once, and it would only be in the way.
    The logo fits there in an app that needs time to load
- [x] The app assumes one ping per second in a few places, such as what counts as
      a recent outage. Take the interval from the session there

## Step 4: Run in background and "I had lag now" (L)

The core of the idea: play, press a key when it lags, and look afterwards.

**Cost.** The command-line tool used 0.08 s of processor time in 40 seconds, 0.2%
of one core, and 8 MB of memory with four targets and a log. So pinging is almost
free, and the window is what costs. Running in the background must close it, not hide it.

- [x] Try first: close the window but keep the program and the pings running, then
      open it again. That works, but the graphics driver keeps over 100 MB. So
      it is a process of its own then: 0.2% of one core, and 28 MB on Windows
      or 13 MB on Linux, of which 4 MB and 2 MB are its own
- [x] **Run in background,** a button (called "Game mode" at first): the window closes, an icon in the tray stays with
      Open, Mark lag and Stop. Always writes to disk
- [x] **Shortcut** that marks the moment, everywhere and whenever it pings, with a short sound as
      confirmation. Can be changed, as no key is free in every game
  - Windows: the normal system function. Nothing is injected into the game or
    drawn over it, so anti-cheat has little reason to react
  - Linux: through the desktop portal on Wayland, whose support differs between
    desktops. The tray icon needs an extension on GNOME
  - [ ] Test with a few games, also ones that run as administrator
  - [ ] Test on GNOME and KDE, as only stand-ins for them were tried
- [x] **Marks in the log:** a new kind of line, `mark`. Shown as flags in the graph
      and the log; the buttons for previous and next stop at them too
- [x] **An answer for each mark.** People press late, so look at the 30 seconds
      before: "Lag at 21:14:03: +85 ms before hop 1, 4 s earlier". Or "The
      connection looked normal", which points to the game, its server or the
      computer. Just as useful to know
- [x] **Recordings:** kept by themselves, listed on the start screen with date,
      length, marks and outages. Old ones are removed after 30 days, unless kept.
      A button on the log stops and starts them, another shows the file, and a
      setting chooses the folder

One ping per second can miss a hiccup of a few tenths. Consider two per second in
the background, after checking that routers do not start to ignore them.

## Step 5: A report for the provider (M)

Comes after the first half of step 6, as the report needs the verdict: its first
page is the conclusion. Before it, also do "Look for a new route" and "Choose the
hops" of step 6, which the evidence depends on.

- [ ] One button that makes a PDF, plus the CSV log for those who want to check it.
      PDF opens everywhere and can be attached to a support case; HTML files are
      often blocked
- [ ] **First page, for the first person who reads it:** the conclusion in one or
      two sentences, the period, share lost, and the outages with time, length and
      place
- [ ] **Then the evidence:** the graph with rows for the whole period and for the
      worst moments, the user's marks, when in the day it happens, figures for
      every target
- [ ] **How it was measured**, with settings, time zone, and the known limits. Say
      when the data is too thin for a conclusion, and when the fault seems to be
      at home. A report that oversells is easy to dismiss
- [ ] Preview before saving, with the choice to leave out addresses. It is a file
      only; nothing is uploaded
- [ ] The same from the command line: `--report file.pdf`

## Step 6: Better answers (M each, pick in this order)

What [PingPlotter](https://www.pingplotter.com/products/) and similar tools have,
and what home users would gain most from:

- [x] **Wi-Fi or cable, and signal strength** over time. Wi-Fi is a common cause
      at home, and "before hop 1" alone does not tell people that. It is in the
      verdict and the log; there is no graph of it yet
- [ ] **Choose the hops to watch.** The app picks the nearest routers, up to the
      provider's first one. That stays the default, as it suits most people. But
      "beyond hop 2" covers all the rest of the way, and a router further on can
      split that up
  - A quiet "Edit hops" below the rows opens the whole way as a list, as
    traceroute shows it: number, address, latency, and a tick for those that are
    watched. Click to add or remove, also while pinging
  - The app suggests the ones that tell most: where the latency makes a jump, and
    the last that answers. Routers that ignore pings are shown but cannot be
    added, with the reason
  - A cross on the name of a row removes it, as with recent hosts. The rows
    around it then become one stretch: "Hop 1 to hop 4"
  - Look up the way to each host separately. Further out the ways part, and a
    router on the way to 1.1.1.1 says nothing about 8.8.8.8. Today all hosts are
    assumed to share the watched routers, which only holds close to home
  - The log says when a hop was added or removed. At most 8 rows, as now
- [x] **Say how sure it is.** A spike that all targets behind a point show at the
      same moment is almost certain; one that a single ping shows is a guess. The
      text could say "probably", and a verdict should count only the certain ones
- [ ] **Reach routers that ignore pings** by sending pings to the host that expire
      at that router, as traceroute does. They also take the same way as pings to
      the host. Try beside today's method, and compare
- [x] **Your own traffic**, read from the network card. Shows when lag comes from
      a download on this computer that fills the line. It cannot see other devices
      in the home. It is in the log and in what the verdict says
- [ ] Show that traffic as a quiet line below the graph
- [x] **A plain verdict**, live and for a log: your home network, the line to your
      provider, or beyond. Only say "your own network" if the system's own settings
      confirm it
- [ ] **Names of the networks** on the way, such as "Telia", from reverse lookups
- [x] **Jitter** as a figure, with a word and a colour for how good it is. Games suffer from uneven latency, not only from high
- [ ] **Look for a new route** during long recordings, and mark when it changes
- [ ] **Test under load:** latency while the line is full, to find
      [bufferbloat](https://en.wikipedia.org/wiki/Bufferbloat). Needs a server to
      download from, so decide on that first
- [ ] Name lookup times, as slow DNS feels like a slow connection

**Left out on purpose:** voice quality scores, web interface, agents on other
computers, alerts by email, cloud storage. Those are for companies.

**Game servers** often do not answer pings, and the app cannot easily see which
one a game uses. Documentation should say how to find a nearby host instead.

## Step 7: Easier to install and trust (M)

- [ ] Windows installer (MSI) with a Start menu entry, using
      [cargo-wix](https://github.com/volks73/cargo-wix). Its upgrade code is made
      once and never changed. Then `winget`, which points to the installer
- [ ] Linux packages: deb with [cargo-deb](https://github.com/kornelski/cargo-deb)
      and rpm with [cargo-generate-rpm](https://github.com/cat-in-136/cargo-generate-rpm)
- [ ] **Signing for Windows.** Without it, SmartScreen warns about the download
  - [SignPath Foundation](https://signpath.org/terms): free for open source, and
    shown as the publisher. Apply once there are releases
  - [Microsoft's service](https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart):
    from $9.99 a month, but individuals only in the US and Canada
  - Either way, [warnings go away gradually](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation)
    as people install it
- [ ] Tell about new versions, but only if the user turned that on, as it contacts
      GitHub

## Step 8: Sounds (S)

Hear it without looking away from the game. Builds on the settings (step 3) and
running in the background (step 4).

- [ ] **Slow ping:** a sound when a ping takes longer than a number of
      milliseconds that the user sets. Off until turned on
  - Sound as soon as the limit has passed, without waiting for the reply. A lost
    ping counts too, as it is worse than a slow one
  - Only for hosts. A router may answer slowly without anything being wrong
  - One sound for a spell of lag, not one for every ping in it, and one for all
    hosts together
- [ ] **Lag marked:** a sound that confirms that "I had lag now" was registered
      (step 4). It must be easy to tell from the slow ping
- [ ] **Configurable** in the settings, each sound by itself: on or off, a few
      built-in sounds or a file of your own, the volume, and a button to hear it
- [ ] Work in the background, with the window closed, without taking the focus from
      the game. Check that they can be heard over one, and that they fit within
      the cost goals of step 4
- [ ] Make the built-in sounds for the app, or take ones whose license allows it.
      Playing sound on Linux may add to what the app needs, so update the README

## Smaller things

- [ ] State clearly in the app that nothing is sent anywhere except the pings and
      lookups
- [ ] Templates for bug reports and a short `CONTRIBUTING.md`
- [ ] Measure and lower what the window costs: PRD lists 15% of a core and 320 MB
- [ ] A list of the outages in the app, as the command line has
- [x] Tips for each verdict: "before hop 1" on Wi-Fi → try a cable

## Not planned

Flathub, for now. Its [rules](https://docs.flathub.org/docs/for-app-authors/requirements)
let reviewers reject an app with AI-generated code, which this has much of, and
want a history of releases and use first. The manifest would have to be written
without AI.

Signing logs or proving that they were not edited. A provider will compare a log
with its own measurements rather than trust it as evidence.
