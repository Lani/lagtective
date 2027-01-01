# Lagtective

<img src="https://raw.githubusercontent.com/Lani/lagtective/main/crates/lagtective-gui/assets/icon/lagtective.png" alt="" width="96" align="right">

**Is it your own network, your internet provider, or the game?** Lagtective
pings the routers on the way along with the host, and shows where a delay or a
lost ping came from. It runs on Windows and Linux, and needs no admin or root
rights.

**[Website, with downloads and a manual](https://apps.lani78.com/lagtective/)**

![The app with a spike picked: +44 ms between hop 1 and hop 2. Below the graph is a row of bars for each part of the way, and beside it the verdict](https://raw.githubusercontent.com/Lani/lagtective/main/docs/screenshot.png)

## Download

Get the newest version from
[Releases](https://github.com/Lani/lagtective/releases/latest). Both downloads
are for 64-bit Intel and AMD computers (x86_64).

| System | File | |
|---|---|---|
| Windows | `lagtective-<version>-windows-x86_64.zip` | Unpack it and start `lagtective.exe` |
| Linux | `lagtective-<version>-linux-x86_64.tar.gz` | Unpack it and start `./lagtective` |

`SHA256SUMS` lists their checksums. The programs are not signed yet, so Windows
may warn before starting one. What is new is in the
[release notes](CHANGELOG.md).

### What Linux needs

- glibc 2.35 or newer, as in Ubuntu 22.04 and later.
- For the desktop app, Wayland or X11 and a graphics driver. A bare WSL install
  has neither. On Fedora:

  ```bash
  sudo dnf install libwayland-client libxkbcommon libxkbcommon-x11 \
    mesa-libEGL mesa-dri-drivers mesa-vulkan-drivers libX11-xcb libXcursor libXi
  ```

- For the file dialogs, and the shortcut on Wayland, a desktop portal, which most
  desktops have.
- To run in the background, a desktop with tray icons. GNOME needs the extension
  [AppIndicator](https://extensions.gnome.org/extension/615/appindicator-support/).
- For the sound of a mark, `pw-play`, `paplay` or `aplay`. Most desktops have one.
- Permission to ping without root, which most distributions give. If it says
  that it is not allowed to open an ICMP socket, this allows it for everyone:

  ```bash
  echo 'net.ipv4.ping_group_range = 0 2147483647' | sudo tee /etc/sysctl.d/99-ping.conf
  sudo sysctl --system
  ```

## Desktop app

Type a host and press Enter. To start right away, give it on the command line,
as in `lagtective example.com`, or give the file of a log to open it.

- Below the graph is a row for each part of the way: to the nearest routers,
  which are found by themselves, and on to each host. The bars show the delay
  that this part added. Orange is more than usual, so the row with the orange bar
  is where a spike came from. Red is a loss. A hollow block is a router that
  ignored pings while others got past it, so that is no fault.
- Point at a moment to see it in all rows at once, with the exact values at the
  right and in words above: "+30 ms between hop 1 and hop 2". Click to pin it.
- The arrows with a spike go to the previous and next spike or loss, and the dot
  with waves goes back to live. Left and Right go from ping to ping, and with
  Shift from spike to spike.
- One spike is only a hint, as each router and host gets a ping of its own. Look
  for a place that keeps coming back.
- **Verdict**, in the panel beside the graph, sums up all pings: where the trouble
  is, how sure that is, and what it is based on. See [The verdict](#the-verdict).
- Click the name of a row to see that host or router in the graph and the log.
- Type several hosts with spaces between them to compare them, such as
  `1.1.1.1 8.8.8.8`, the first suggestion on the start screen. That also tells an
  outage of one host from one of your connection.
- The hosts you used last are suggested too. The cross that appears when you point
  at one removes it, and so does the Delete key.
- **Log**, in the same panel, lists every ping. The graph and the log are linked: point at one and the other follows.
- Drag the graph to look back, scroll to zoom.
- Losses are red bands with a cross. Otherwise colour shows latency, from teal
  (fast) to orange (slow).
- Grey bands with a dash are pings that this computer could not send. They do not
  count as lost.
- The page above the log shows that every ping is [recorded](#recordings). Click it to
  stop that, and again to go on. The folder next to it shows the file, and the last icon
  copies the log that is shown as text.
- Scrolled back in the log, the arrow button returns to the newest ping.
- Only one Lagtective runs at a time. Starting it again brings its window to the front.
- The folder button, Ctrl+O or dropping a file on the window shows a saved log.
- The gear or Ctrl+comma opens the settings. In a narrow window the gear is only
  on the start screen, and the theme cannot be changed while pinging.
- Enter starts, Esc goes back to live, then stops and then goes to the start
  screen, Ctrl+L goes to the host field.
- The theme follows the system unless you pick one, and so does reduced motion.

### The verdict

| It says | Meaning |
|---|---|
| Likely … | Most problems were in this place, and that is hardly a coincidence |
| Possibly … | Most were there, but there are too few to be sure. Ping for longer |
| Problems in different places | No part of the way has most of them |
| Only on the way to a host | The other hosts worked at those moments, so your connection did too |
| Uneven latency | No single place stands out, but the jitter is high |
| No problems found | There were none in the pings. Hiccups between two pings can be missed |

- "Your own network" is the way to your router. On Wi-Fi, try a cable.
- "The line to your provider" can be slow because of your provider, or because
  something at home fills it, such as a download. The verdict says if this computer
  did that; it cannot see other devices.
- Click a place to see its worst moment in the graph, and again for the others.
- Ping two hosts or more. What only one ping shows is no proof.
- Lost pings needs about 300 pings, which is 5 minutes, to rule out that 1 in 100
  gets lost.
- Jitter is how much the latency changes from one ping to the next, on average. Below
  10 ms is steady (teal dot), up to 30 ms fairly steady (yellow), and above that uneven
  (orange): calls can suffer, and maybe games.

### While you play

1. Start pinging, and click "Run in background" at the top right, or press Ctrl+B. The window closes, and an
   icon in the tray stays. A notification says so, and which keys to press. It goes on
   pinging, and takes next to nothing from the game.
2. Press **Ctrl+F8** when it lags. A short sound confirms it. This works in every
   program, also with the window open, as long as it pings.
3. Afterwards, click the icon in the tray, or start Lagtective again. The window comes back with a flag for
   each mark. Point at one to see what was wrong in the 30 seconds before: "+85 ms
   before hop 1, 4 s earlier". If the connection looked normal, it may be the game,
   its server or your computer.

The menu of the icon has Open, Mark lag and Stop. The previous and next buttons
stop at marks too. Other programs do not get Ctrl+F8 while Lagtective pings; choose
other keys in the settings if you need them. On Windows, a game that runs as
administrator may keep the keys to itself.

One ping per second can miss a hiccup of a few tenths. Set the interval to 0.5 to
see more.

### Recordings

Everything you ping is recorded by itself. The start screen lists the recordings
with their length, marks and outages; click one to open it. They are removed after
30 days, unless you keep them with the bookmark. "Show in folder" opens the folder
with the files, which are normal [logs](#logs). To go back to the start screen,
stop, and then press Esc or click the house.

The **Log** tab shows a page that gets a new line for each ping that is written. Click
it to stop recording while the pings go on. Click again, also after the pings have
stopped, and the same file gets what it missed. The folder next to it shows the file, for
example to send it to your provider. If "Keep recordings" is off, nothing is recorded until
you click there, and then from the first ping on.

The files are in `%LOCALAPPDATA%\com.lani78.Lagtective\recordings` on Windows and
`~/.local/share/com.lani78.lagtective/recordings` on Linux. If you choose another folder
in the settings, they go to "Lagtective recordings" in it. Earlier ones stay where
they are, and are no longer listed or removed. Avoid a folder that is synchronized, such
as with OneDrive: a file that grows all the time would be uploaded again and again,
which can cause lag itself.

### Settings

They are remembered. Those about the pings apply the next time you start, and pings
that are under way go on as they are.

| Setting | Meaning | Default |
|---|---|---|
| Interval | Seconds between two pings | 1 |
| Timeout | Seconds a reply may take. After that it is late, or lost | 1 |
| Packet size | Bytes of data in each ping | 56 |
| Hop limit (TTL) | How many routers a ping may pass | 64 |
| Stop after | How many pings to send, or empty to go on until you stop | empty |
| IP version | IPv4, IPv6, or any | any |
| Look for routers | Also ping the nearest routers, which shows where lag comes from | on |
| Shortcut to mark lag | The keys that mark lag in any program | Ctrl+F8 |
| Keep recordings | Record everything by itself. It always does in the background | on |
| Folder for recordings | Where [recordings](#recordings) go | the app's own |

About, in the settings, has the version, the licenses and links.

## Command line

`lagtective-cli` does the same without a window. It is in the same download:
start it from a terminal in that folder, as `.\lagtective-cli` on Windows and
`./lagtective-cli` on Linux.

```
lagtective-cli [OPTIONS] <HOST>...
lagtective-cli --path [HOST]...
lagtective-cli --analyze <FILE>
```

| Option | Meaning | Default |
|---|---|---|
| `-c`, `--count` | Stop after this many probes | until Ctrl+C |
| `-i`, `--interval` | Seconds between probes | 1 |
| `-W`, `--timeout` | Seconds a reply may take | 1 |
| `-s`, `--size` | Payload size in bytes | 56 |
| `-t`, `--ttl` | Outgoing TTL / hop limit | 64 |
| `-p`, `--path` | Also ping the nearest routers on the way to the first host | off |
| `-4`, `-6` | Use IPv4 or IPv6 only | either |
| `-l`, `--log` | Also write every result to this file | no log |
| `-a`, `--analyze` | Show what a log says, instead of pinging | |

Every line starts with the local time at which the probe was sent.

Exit codes: 0 = got replies in time, 1 = did not, 2 = error, also if nothing
could be sent. With several hosts, one that replied is enough; routers do not
count.

What the results mean:

| Result | Meaning | Counts as loss |
|---|---|---|
| Reply | Came within the timeout | No |
| Late reply | Came up to 4 seconds after the timeout | No, listed as late |
| Timed out | No reply, unless a late one follows | Yes |
| Unreachable, TTL expired | The network reported a problem | Yes |
| Not sent | A problem on this computer, such as no network | No, listed apart |

Probes leave on schedule whether or not earlier ones were answered. After the
last one it waits up to 4 seconds past the timeout for late replies. Ctrl+C ends
it at once and leaves out probes that have no result yet.

Over IPv6, Windows does not report the reply TTL.

## Finding where the fault is

Pinging one host only shows that something along the way failed. To see where,
ping the routers on the way as well:

```bash
lagtective-cli --path --log connection.csv
```

This looks up which routers the pings pass, from your own up to the first one of
your internet provider, and pings them together with 1.1.1.1 and 8.8.8.8. Name
other hosts to use those instead. The results are shown side by side, and at the
end, or later with `--analyze`, it lists each outage and its place:

```
Outages of all hosts at once: 1
  2026-12-25 20:55:30       3.0 s  between hop 1 (192.168.1.1) and hop 2 (62.0.1.1)
```

- "Hop 2" is the second router on the way. The first is usually your own.
  Addresses that start with 10, 192.168 or 172.16 to 172.31 are mostly in your
  own network, but some providers use them too.
- "Beyond hop 2" means that hop 2 still answered but none of the hosts did.
- If only one of the hosts failed, your connection worked. Those outages are
  listed apart.
- Routers may limit or ignore pings. Loss at a hop proves nothing if the hosts
  behind it answered. Routers that never answer pings are left out.
- In WSL the first hop is Windows, and Windows or your router comes after it.
- The routers are looked up once, at the start.

Several hosts can also be compared without `--path`:
`lagtective-cli 1.1.1.1 example.com`.

## Logs

```bash
lagtective-cli --log connection.csv 1.1.1.1
lagtective-cli --analyze connection.csv
```

The analysis shows the loss, the latencies, when each outage began and how
long it lasted, the marks, and [the verdict](#the-verdict). The app opens the same files.

A log is a CSV file with one line per probe. If several hosts were pinged, their
lines are mixed:

| Column | Contents |
|---|---|
| `time_utc` | When the probe was sent, in UTC |
| `host`, `address` | What was pinged. `host` is `hop 2` for the second router on the way |
| `seq` | Number of the probe, from 1 |
| `result` | See below |
| `latency_ms` | For `reply` and `late` |
| `reply_ttl` | TTL of the reply, if the system reports it |
| `from` | Who replied, or who reported the problem |
| `detail` | Settings, reasons and explanations |

| `result` | Meaning |
|---|---|
| `reply`, `late` | Answered within the timeout, or after it |
| `lost` | No answer |
| `unreachable`, `ttl_expired` | The network reported a problem; counts as loss |
| `not_sent` | A problem on this computer; does not count as loss |
| `unfinished` | Stopped before the timeout; does not count |
| `mark` | The user felt lag at this moment |
| `connection` | Wi-Fi with its signal or cable, the router, and how much this computer received and sent. The name of the Wi-Fi is not saved |
| `start`, `stop` | Begin and end of a run, with its settings and totals |
| `skipped`, `clock_change` | The computer slept, was too busy, or its clock was set |

- A lost probe is written once no late reply can come any more, 4 seconds after
  the timeout, and what follows it waits until then.
- An existing log is added to. Other files are left alone.
- If a spreadsheet shows everything in one column, or latencies as dates, it
  expects other separators. In Excel, use Data > From Text/CSV and choose comma
  as the delimiter and English as the locale. Do not save over the original:
  the result may no longer open here.

## Development

To build it yourself or to work on it, see [DEVELOPMENT.md](https://github.com/Lani/lagtective/blob/main/DEVELOPMENT.md).

## License

Copyright © 2026 Niklas Lagergren.

Lagtective is free software under the
[GNU Affero General Public License, version 3](LICENSE). Anyone may use, change
and share it. Whoever passes on a changed version, or lets others use one over a
network, has to share its source under the same license.

The app embeds a modified copy of Google Sans Flex (fewer axes, fixed-width
digits) under the [SIL Open Font License](https://github.com/Lani/lagtective/blob/main/crates/lagtective-gui/assets/GoogleSansFlex-OFL.txt).
Downloads come with the licenses of all the software that is in them.
