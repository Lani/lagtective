# Lagtective: product requirements and status

What the product is for, what has been built, why it was built that way, and
what is still open. Last updated 2027-01-01, after version 0.2.0.

| For | Read |
|---|---|
| Using it, command-line options | [README.md](README.md) |
| Layout, building, testing, the website | [DEVELOPMENT.md](DEVELOPMENT.md) |
| What to build next | [PLAN.md](PLAN.md) |
| How the app looks, moves and words things | [crates/lagtective-gui/DESIGN.md](crates/lagtective-gui/DESIGN.md) |
| Rules for coding agents | [CLAUDE.md](CLAUDE.md) |

## Summary

Lagtective shows whether a host answers, how fast, and how that changes over
time. It is a command-line tool and a desktop app on top of one shared library. It runs on Linux and Windows without admin rights.

The newest release is
[0.2.0](https://github.com/Lani/lagtective/releases/tag/v0.2.0), of December
2026. What comes next is in [PLAN.md](PLAN.md).

## Requirements

### Both front ends

| Requirement | Status |
|---|---|
| Works on Linux and Windows | Done |
| Needs no admin or root rights | Done; Linux depends on a system setting, see the README |
| Sends ICMP itself instead of running the system `ping` | Done |
| IPv4 and IPv6 | Done |
| Tells a timeout, an unreachable host and an expired TTL apart | Done |
| Loss covers only what the network lost, not late replies or faults on this computer | Done |
| Sends on a fixed schedule, also while replies are missing | Done |

### Command line (`lagtective-cli`)

| Requirement | Status |
|---|---|
| Set count, interval, timeout, size, TTL and IP version | Done |
| Summary at the end, also after Ctrl+C | Done |
| Exit codes that scripts can use | Done |
| Write every result to a log file | Done |
| Analyse a log: loss, latencies, and when outages began and how long they lasted | Done |
| Ping several hosts at once, in one log | Done |
| Find the nearest routers and tell between which of them an outage was | Done |
| Say where the trouble is and how sure that is, after pinging several hosts and for a log | Done |

### Desktop app (`lagtective`)

The brief was to limit the first version to the basics, a ping log and a graph,
and make those stand out. It should look professional and ahead of its time, be
easy to understand, and never make the user wait for an animation.

| Requirement | Status |
|---|---|
| Live latency graph that can be panned and zoomed (15 seconds to 24 hours) | Done |
| Log of every ping, newest first, that can be copied as text | Done |
| Pointing at a ping in the graph shows it in the log, and the reverse | Done |
| One button back to the newest ping after scrolling in the log | Done |
| Copy, record and show in folder are icons with tooltips; the record icon shows each write | Done |
| Current latency, average, fastest, slowest and share lost | Done |
| Light and dark theme that follows the system, with a manual choice | Done |
| Fast, physics-based motion that respects the reduced motion setting | Done |
| Start by typing, pasting a web address, or picking a recent host | Done |
| Remembers the theme and the last four hosts | Done |
| Stop and start recording while pinging goes on, and show the file in its folder | Done |
| Ping several hosts at once, typed with spaces between them | Done |
| Find the nearest routers without being asked, and show how far pings got | Done |
| Show on which part of the way a delay was added, in a row for each and in words | Done |
| Point at or pin a moment to compare it for all hosts and routers | Done |
| Go to the previous or next spike or loss, and back to live, with a button or key | Done |
| Say in words where each outage was | Done |
| A verdict that follows the pings: where the trouble is, how sure that is, what it is based on, and what needs more pings. Also for an opened log | Done |
| Go from a finding of the verdict to its moments in the graph | Done |
| Show lost pings, jitter, and Wi-Fi with its signal or cable | Done |
| Save Wi-Fi signal and traffic of this computer in the log, without the name of the network | Done |
| Show any host or router in the graph and the log by clicking its name | Done |
| Open a log, with the graph, the totals and a summary of the outages | Done |
| Set what the command line can: interval, timeout, size, TTL, IP version, count, and whether to look for routers | Done |
| Settings are remembered, apply to the next start, and can be restored | Done |
| Show by example that several hosts can be pinged | Done |
| Remove a recent host | Done |
| Mark a moment of lag with a button, or with a shortcut in any program while pinging, with or without a window | Done |
| Say where the app went when it goes to the background, and which keys mark lag | Done |
| Only one at a time: starting it again brings back the window, also from the background, and shows the host or log that was given | Done |
| Confirm a mark with a sound, and let the user change the shortcut | Done |
| Show marks in the graph and the log, and go to them like to spikes | Done |
| Say for each mark what was wrong in the 30 seconds before, or that the connection looked normal | Done |
| Run in background: no window, only an icon in the tray, below 0.5% of one core and 30 MB | Done |
| Record by itself, list the recordings, remove them after 30 days unless kept, and let the user turn it off or choose the folder | Done |
| Show the version, the copyright, the license and where to get the source | Done |

### Website ([apps.lani78.com/lagtective](https://apps.lani78.com/lagtective/))

| Requirement | Status |
|---|---|
| Start page that says what the app answers, with a film of it and the downloads | Done |
| Downloads with checksums and older versions, taken from the releases | Done |
| Release notes, licenses and privacy | Done |
| Manual for what is released | Done |
| Light and dark, readable on a phone and without JavaScript | Done |
| No cookies or trackers, and nothing loaded from other sites | Done |
| Published by itself on a change to `main` and on a release | Done |
| Knowledge base | Not started |

## Not included

These were left out to keep the first version small. None has been ruled out,
so check with the owner before building one.

- Deleting a recording in the app. It opens their folder for that.
- A list of outages in the app. It shows how many there were and the longest; the
  command line lists them all.
- Alerts, a full traceroute, and starting with the computer.
- macOS. `lagtective-core` refuses to compile on anything but Linux and Windows.
- Installers, signed builds and automatic updates.

## How it fits together

```
lagtective-cli ──┐
           ├── lagtective-core ──┬── linux.rs    ICMP datagram sockets
lagtective-gui ──┘               └── windows.rs  iphlpapi.dll
```

- `lagtective_core::run` blocks until it is done or told to stop. It reports
  `Event::Sent` and `Event::Done` for each probe, and `Event::Late` if a reply
  comes after the timeout. Probes overlap, so their events can be interleaved.
- `engine.rs` decides when to send and what counts as lost. The backends only
  send and collect, so the rules are the same on both systems and can be tested
  with a simulated clock.
- `record.rs` turns those events into log entries with final results,
  `logfile.rs` writes and reads them, and `analysis.rs` finds the outages. Both
  front ends use all three.
- `run_many` runs one `run` per target, each on its own thread, and `path.rs`
  finds the routers. `analysis/compare.rs` compares runs that overlap in time and
  places the outages. Both front ends use these.
- `verdict.rs` follows a log while it grows and says where the trouble is. Both
  front ends show what it says. `conditions.rs` reads the network card, with a
  backend for each system, and its entries go into the same log.
- The app calls these on background threads (`session.rs`), which pass results
  to the window over a channel. Each target is a `Track`, and a `Session` reads
  like the one that is shown. The app needs `Sent` to draw a ping that is
  still waiting for its reply.
- Running in the background is a second process of the app, started with `--tray`, and the window
  that comes back is a third, with `--resume` (`background.rs`). A new process says
  `ready` once it can take over. Then the old one stops, closes the files and
  writes one line to it, the `Handover`. The results are not in that line but in
  the recording, which the new one reads and adds to.
- Only one process is there at a time (`instance.rs`): it listens on a named pipe on
  Windows and a socket on Linux, which the next one gets when it goes to the
  background or comes back. Starting the app again sends a `Request` there. Each data folder has its own.
- `instance.rs`, `keys.rs`, `tray.rs` and `sound.rs` have a backend for each system, like
  the core.
- Network code belongs in `lagtective-core`, so both front ends get it.

## Decisions and why

| Decision | Why |
|---|---|
| Rust with a shared core library | One implementation of the network code for every front end |
| A separate backend for each system | Neither system's way of pinging without admin rights exists on the other |
| Probes overlap | Waiting for each reply before sending the next made an outage slow down sending, and so understated the loss |
| Replies are recognised for 4 seconds after the timeout | To an ISP, slow and lost are different faults. The timeout is still reported right away and corrected if a reply comes |
| Probes that could not be sent are left out of the loss | They say nothing about the network |
| Expired TTLs and unreachable hosts count as loss | The probe was sent and did not arrive |
| Missed probes are skipped, and marked in the log, when more than one interval behind | Otherwise a computer waking from sleep would send a burst |
| Windows requests are asynchronous, and the timeout is applied in `engine.rs` | Windows rounds short timeouts to about half a second |
| Logs are CSV | Support staff can open it in a spreadsheet. JSON Lines would be easier to extend, but few can read it |
| One line per probe, held back until the result is final | A second line for a late reply would make counting lines give a wrong loss |
| Settings, gaps and totals are lines with the same columns | Comments or a second table would break filters and other tools |
| Times in the log are UTC, with the time zone at the start | Can be compared with the logs of an ISP, whatever its time zone |
| A log is written on a thread of its own | A slow disk would add to the latencies |
| An outage is two or more probes in a row lost | A single loss is common and rarely noticed. It ends when the next answered probe was sent |
| An outage of the connection is when all hosts are out at once | One host can fail by itself. Two providers are pinged by default for the same reason |
| The fault is placed after the furthest router that still answered | Routers often ignore pings, but an answer from further away proves that the nearer part worked |
| A router counts as answering or not only if at least two thirds of its results agree, and not at all if it also loses more than a third while the hosts answer | A wrong place would hurt a support case more than a vague one |
| Routers up to the first public address are watched, or the second over IPv6 | That is normally the first one of the provider. Over IPv6 the user's own router has a public address |
| Routers are called "hop 2", not "your router" or "your provider" | Addresses do not tell who owns a router: WSL adds one, and providers use private addresses too |
| Routers are pinged directly after they are found | Sending on with a low TTL would count as loss in the log, and needs explaining. The cost is that routers that report expired TTLs but ignore pings are left out |
| The app always looks for the routers | An outage cannot be repeated, so the way has to be watched before anyone knows it is needed. Hosts are pinged right away; the rows follow when the routers are found |
| Rows below the graph, not lines in it | Colour already stands for latency, so lines in one graph could not be told apart. A graph for each would take the room of the main one |
| The rows show the delay each part of the way added, not the latency of each target | A delay near by shows up at everything behind it, so all rows would light up and leave it to the user to find the first |
| A router never counts as slower than what lies behind it | Routers may answer pings late while they pass on others at full speed |
| A spike is more than 5 ms above what is usual for that part, and more than 4 times its usual deviation. Usual is the median of the 300 pings before | Most spikes are small, and a fixed limit in ms would miss them near by and find them all the time far away |
| The verdict only counts what at least two pings showed at the same moment | Routers answer late or not at all while they pass on others at full speed, and single pings are slow for many reasons |
| "Likely" needs a majority that is a coincidence in less than 1 of 100 cases, such as 7 of 7, or five moments in a row in one place | With the usual 5 of 100, two equally common faults were taken for one in 12% of simulated sessions, as every new ping is another chance for a coincidence. With 1 of 100 it is 5% |
| Words and counts instead of percentages | A figure such as "87% sure" would suggest a precision that the method does not have |
| Spikes below 20 ms are listed as small, and never lead to a verdict | That is a little more than one picture at 60 per second, so nobody can see it in a game |
| "No problems found", never "your connection is fine" | Trouble between two pings is missed. It takes 299 pings without a loss to rule out a loss of 1%, at 95% |
| "The line to your provider", never "your provider is at fault" | A line that is full at home delays pings in the same place. Only behind a router with a public address does it say "your provider or further on" |
| "Your own network" only if the first router is the gateway in the system's settings | An address does not tell whose router it is |
| What is slow for minutes is found by comparing the median of each 60 moments with the best one | Compared with the pings just before, it would soon count as usual |
| Jitter is the average change from one reply to the next, for the host that varies least | The same idea as in RFC 3550 and RFC 5481, and not raised by a single slow host |
| Jitter below 10 ms is steady, and from 30 ms on uneven | 30 ms is what [Microsoft calls poor for calls](https://learn.microsoft.com/en-us/previous-versions/skypeforbusiness/optimizing-your-network/media-quality-and-network-connectivity-performance), for the same average. 10 ms is a rule of thumb. For games there is no proven limit: in [a study with a shooter](https://doi.org/10.1145/3611027), changes of up to 50 ms made no clear difference. So it says "maybe games" |
| On Windows only the signal strength is asked for, not the connection | The connection has the name of the network, for which Windows asks for access to the location |
| The verdict and the log share a panel, with the verdict in front | Both at once would fill the window. The log is for looking up details |
| "Run in background" is at the top right, left of the other buttons, and not above the graph | It is about the whole window. Above the graph are the controls of the view |
| "Mark lag" is an icon, "Run in background" has its text | Two texts cluttered the window. Marking is mostly done with the keys, and an icon alone would not tell where the window goes |
| It is called "Run in background", and not "Game mode" as at first | It says what happens, and is as useful during a call. Windows has a Game Mode of its own, which gives games more of the computer. "Minimize" is what the button of every window does, which stays in the taskbar |
| rfd for file dialogs | The system's own dialogs on Linux and Windows. Without GTK, as it uses the desktop portal |
| egui for the app | One Rust codebase, no web view to bundle, and suited to data that changes constantly. Iced, Slint, Tauri and GTK were considered |
| Controls drawn by the app itself | Stock egui controls look like a developer tool |
| Direct3D 12 on Windows | Vulkan, which would be picked first, crashed inside Intel's driver. Set `WGPU_BACKEND` to try another |
| `mundy` for system preferences | egui does not report the theme on Linux, or reduced motion everywhere |
| Settings are a dialog, and apply to the next start | They are rarely needed, and there is no room for them in the window. Results with different settings in one graph would be hard to compare |
| Settings have to be saved, instead of taking effect while typing | Half a number is a number too, and one can change one's mind |
| The core checks the settings for both front ends | The same limits everywhere, and one place to change them |
| A comma is a decimal separator too | Half of Europe types 0,5. Nothing here needs a separator for thousands |
| With a count, the routers stop at the same ping as the hosts | Their last results would otherwise be missing, just when the run is looked at |
| The example of two hosts is always the first suggestion | It teaches that several can be given, which a longer hint in the field would not |
| The logo and the horns are drawn from the SVG files as shapes and text | They stay sharp at any scale and follow the theme. A library for SVG would be much larger than the 200 lines this takes |
| Google Sans Flex, embedded and modified | Looks the same on every system, and digits of equal width do not jitter |
| MSVC only on Windows | Supporting the GNU toolchain held dependencies back on old versions |
| Latest stable Rust and dependencies | The project is new and has no older platform to support |
| The name is Lagtective | Lag + detective: it finds out who did it, and gamers get it at once. On 26 December 2026 it was free as .com, .app, crate and GitHub repository. LagWitness, Sherlag, Pingquisition and others were considered |
| AGPL-3.0 | Anyone may use it, and whoever passes on a changed version or runs it as a service must share the source. Forbidding companies to earn money would not be open source, and rule out free code signing |
| The app records by itself, and removes recordings after 30 days unless kept | People only know afterwards that they needed one. Before, it saved only when asked. Files that are not recordings are never removed |
| One file for each session: the button on the log stops and starts the recording, and does not save a second file | Two files with the same pings were confusing, and a button to save suggested that nothing was saved otherwise. After a stop the same file gets what it missed, so that it never has a hole |
| Recordings are in the app's own folder, not in Documents | Documents is often synchronized by OneDrive. Uploading a file that grows all the time can cause lag, and puts addresses in the cloud. Windows can also forbid unknown programs to write there |
| A folder that the user chooses gets one named `Lagtective recordings` in it | Old recordings are removed, and that must not happen to logs that were put there by hand |
| Kept recordings are in a folder of their own, `kept` | There is no list that can get lost or out of step with the files |
| Only one Lagtective at a time, and a host given on the command line replaces what is pinged | Two cannot both have the shortcut, and would write the same settings. What was pinged is in the recordings |
| A named pipe and a socket, no network port | Only the same user can reach them, no firewall asks, and both end with the process |
| If the one that is there does not answer for 10 seconds, a second window opens | It hangs, and a second one is better than none |
| Running in the background is a process of its own | Closing the window works, but the graphics driver stays loaded: 107 to 145 MB on both systems, and on Linux 19 MB more each time |
| Two processes hand over through the recording | It has to be written anyway, and the way back is the same as opening a log. Between the two, about 20 ms pass |
| It pings as often as set in the background, not twice per second | A graph with two intervals would be hard to compare. Two per second did not make the routers of one connection drop pings, so whoever wants that can set it |
| A notification of the system each time it goes to the background: the one of the tray icon on Windows, `org.freedesktop.Notifications` on Linux | The window is gone all of a sudden. It waits up to 3 seconds to know whether the keys work, so that it never promises keys that do nothing. It makes no sound, and Windows leaves it out if the user does not want to be disturbed |
| The shortcut is Ctrl+F8 | While it pings, no other program gets these keys, so they have to be rare. Letters and digits need Ctrl or Alt. Ctrl+Alt+F8 switches to a text console on Linux. Ctrl+Alt+L locks the screen on several Linux desktops, and on many keyboards Ctrl+Alt is the same as AltGr. |
| `RegisterHotKey` on Windows, the desktop portal on Wayland, and a key grab on X11 | The normal way on each. Nothing is put into the game or drawn over it, which anti-cheat could take for a cheat |
| The sound is made in the code, and played by what the system has | No file and no license for it, and no audio library |
| A mark looks at the 30 seconds before, and tells the worst of them | People press late. A lost ping counts as much as a second of delay |
| A mark is a line in the log, about the first host | Every line has a host, and the file stays one table |
| The website is apps.lani78.com/lagtective, on GitHub Pages | Free, and one subdomain serves all apps. A .com for each free app would add up |
| The website is made with Zola from `site/`, in this repository | One program without dependencies, and the manual changes together with the app |
| Releases, checksums, licenses and drawings are collected when the website is built | Nothing is written twice, and the pages need no JavaScript to show them |
| The website leaves out what `CHANGELOG.md` says about versions that are not released | It describes what people can download |
| The website is published with each release, as it is at the tag. Corrections in between are published by hand | It went live with each change on `main`, so text about a new feature had to wait for the right moment. Publishing stops if `CHANGELOG.md` has a version that is not released |
| A release starts the website workflow again on `main`, and tells it to take the files of the tag | GitHub only lets the default branch publish, unless a setting is changed |
| A content security policy on every page allows only files of the site itself | A tracker or font from elsewhere would not load, even if one got in by mistake |
| The film on the website is a video of the real app with invented pings | An animated image is larger and cannot be paused. No real addresses are shown |
| Releases are built by a workflow of our own, when a version tag is pushed | Formats can be added one at a time. `dist` builds neither deb, rpm nor Flatpak |
| No Flatpak on Flathub for now | Flathub may reject apps with AI-generated code, and wants a history of releases first. Linux gets a tar.gz, and later deb and rpm |
| `rust-toolchain.toml`, not `.prototools` | rustup picks the compiler and ignores `.prototools`; proto reads both |

## Known limits

- At most 4096 probes are tracked at once. Beyond that, late replies are given up
  on early, and with a very long timeout and short interval sending slows down.
- Reply times are taken when the program handles the reply, not when the network
  card receives it, so a very busy computer can add to them.
- A power cut can lose up to about 10 seconds of a log, or longer if the timeout
  is longer. A crash loses about 5: lost probes that still wait for a late reply,
  and what came after them.
- The app shows at most 8 rows, and takes at most 4 hosts. For a log with more
  it says how many are missing.
- In a low window there is no room for the rows, only for the text. The other
  targets can then not be shown.
- Each router and host gets a ping of its own, a moment apart. So a single spike
  can be placed wrongly, for example when it only hit one of them. The app says
  so in a tooltip.
- In the rows and the graph, a connection that gets slow and stays that way counts
  as usual after about 150 pings, which is a few minutes with one per second. The
  verdict does find it, if it lasts for a minute or more and was faster at another
  time.
- The verdict cannot tell the way there from the way back, which can be another
  one, and all hosts are assumed to share the watched routers.
- The traffic is that of this computer. What other devices at home do is not known,
  and the verdict says so.
- A VPN or a virtual computer, such as WSL, shows as "Virtual". Whether there is
  Wi-Fi behind it is not known.
- The rows of the routers start at the next ping after they are found. With a
  long interval that takes a while.
- The app reports an outage at the second lost ping, but names its place only
  about 6 seconds after it began, as a late reply can still come until then.
- With several hosts, the command line keeps every result in memory until the
  end, about 80 bytes each.
- Routers are looked up once, though the app tries again while nothing answers.
  If the way changes during a long run, the old ones
  are still pinged.
- An outage that hits each host for fewer than two probes in a row is not listed.
- If writing a log fails, for example because the disk is full, it is reported
  and not tried again.
- A probe that is under way when the computer goes to sleep may count as lost.
- A host name is looked up once, at the start. The first address is used that has
  the IP version that was asked for.
- Windows does not report the reply TTL over IPv6.
- Windows drops pings if hundreds are under way at the same moment. To the computer
  itself, about 256 can wait, of all programs together; more fail as "not sent", and
  a few count as lost. From another computer, 339 of 1000 replies were dropped that
  had arrived at once, and none of 100. A normal session has one per target at a time,
  at most 8 in the app, so it is far from that: 8 targets twice per second, and 2
  targets 100 times per second, lost none.
- The shortcut may not reach the app while a program that runs as administrator
  is in front. That has not been tried.
- On GNOME the tray icon, and so running in the background, needs an extension. The app says so.
- On Wayland without a portal for shortcuts, they only work in X11 programs, which
  many games are. The settings say so.
- On Wayland, no program can bring its own window to the front or back from being
  minimized. Starting the app again then only marks the window in the taskbar, as far
  as the desktop does that. A window that comes back from the background is a new one.
- Starting the app in the few milliseconds in which one process hands over to the
  other can open a second window.
- In the background it does not look for the routers again. If it goes there before they were
  found, it finds them itself.
- An outage that is under way when it goes to the background or comes back is listed as two.
- The app keeps every result of every target in memory until the next start, but
  not in the background.
- The app used about 15% of one core and 320 MB of memory in a release build on
  one Windows machine. Nobody has tried to lower this.

## How well it is tested

Automated tests cover the schedule and what counts as lost on a simulated
network, the statistics, real pings over loopback, reading a host from pasted
text, writing, continuing and reading logs, finding outages and their place, where delays
were added, the table of the command line, the limits of the settings, and the
app's screens and dialogs at several window sizes, in both themes and by
keyboard. They must be run on Linux and Windows
separately.

The verdict was tried on 2000 simulated sessions of 15 minutes for each kind of
fault, with routers that answer late or ignore pings, and with single pings that
are slow or lost for no reason. `cargo test --release -p lagtective-core how_often
-- --ignored --nocapture` prints the figures:

| Fault | "Likely" and right | "Likely" and wrong at the end | "Likely" and wrong at any minute | Left open |
|---|---|---|---|---|
| None | | 0 | 0 | 2000 |
| Spikes | 944 | 0 | 0 | 1056 |
| Losses | 1029 | 0 | 0 | 971 |
| An outage of 12 s | 1748 | 0 | 0 | 252 |
| Slow for 5 minutes | 1745 | 0 | 8 | 255 |
| Spikes in two places, equally often | | 67 | 107 | 1933 |

"Left open" includes "Possibly". If a router is left out because it ignores pings,
the longer stretch counts as right. Real connections can behave in ways that the
simulation does not have.

Timeouts, expired TTLs, unreachable hosts reported by a router, unknown host
names and missing routes were tried by hand with the command-line tool on both
systems, and Ctrl+C on Linux. So were late replies, by setting a timeout shorter
than the latency.

Logs were also tried by hand with the command-line tool: an outage, killing the
program, a closed pipe and SIGTERM on Linux, and late replies on both systems.

The place of an outage was tried on a simulated network with three routers on
Linux, by stopping the traffic at each one, at one host, and by letting a router
ignore pings. Finding the routers was tried on both systems on a real connection.
The app has tests for that too, which only run when asked, as they need internet:
`cargo test -p lagtective-gui -- --ignored`.

Running in the background was tried with the real app on both systems: to the tray and back while
pinging, Ctrl+F8 before, during and after with another program in front, and the
cost. On Linux that was a virtual X server and stand-ins for the tray and the
portal. Stop in the tray was tried on Linux only. Windows was tried with a
build by the GNU toolchain, not with the one that is released.

Not checked:

- The signal of a real Wi-Fi card, on either system, and that Windows does not ask
  for access to the location then. It was only tried with a cable and in WSL.
- The verdict on a connection with a known real fault.
- The shortcut in real games, in full screen, with anti-cheat, or in programs that
  run as administrator.
- The tray icon, the notification and the shortcut on a real GNOME or KDE. The
  notification was only compared with the standard. Windows reported that it was shown.
- Whether the sound can be heard. It was only tried that it does no harm.

- A normal Linux desktop. On Linux the app has only been run under WSL.
- IPv6 beyond loopback, including finding routers, because the development machine has no IPv6 connection.
- Ctrl+C in the command-line tool on Windows.
- The app's file dialogs, and dropping a file on the window.
- Opening a link from the app in a real browser. Tests only check the address.
- The dialogs with a screen reader. Tests check their roles and names.
- A log across real sleep. Tests only imitate it.
- Opening a log in Excel.
- The website in Firefox, Safari and with a screen reader. It was looked at in
  Chromium, in both themes and at the width of a phone, also without JavaScript
  and with reduced motion.

## Open questions for the owner

Answered: it will be released for free, for home users and gamers who want to know
whether lag is their own network or their provider, and to prove it.

1. Is macOS wanted?

## Keeping this up to date

Update this file in the same change when a requirement is added or finished, a
decision is reversed, or an open question is answered. Leave commands to the
DEVELOPMENT.md, and visual rules to DESIGN.md.
