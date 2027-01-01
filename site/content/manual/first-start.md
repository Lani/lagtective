+++
title = "First start"
description = "Start pinging with Lagtective, and what you see."
weight = 1
+++

[Download](@/download.md) and unpack Lagtective, and start `lagtective.exe` on
Windows or `./lagtective` on Linux.

{{ <shot name="start" alt="The start screen with a field for a host, and 1.1.1.1 and 8.8.8.8 as suggestions below it." /> }}

Type a host and press <kbd>Enter</kbd>, or click a suggestion. If you don’t know what
to use, click the first one, or type:

```
1.1.1.1 8.8.8.8
```

These two answer pings reliably, and belong to different companies. Two hosts tell more
than one: if only one of them has a problem, your connection is fine.

- You can type up to four hosts, with spaces between them. A web address that you paste
  works too.
- Hosts that you have used are suggested. To remove one, point at it and click the cross,
  or select it with <kbd>Tab</kbd> and press <kbd>Delete</kbd>.
- To look at a game, add its server, or a host near it. Many game servers ignore
  pings. If you get no reply at all, that is probably why.

## What you see {#screen}

- **The large number** is the newest latency. The text below it says what stands out,
  such as “3 spikes in view, mostly between hop 1 and hop 2”.
- **The graph** shows the latency over time.
- **The rows** below it show which part of the way was slow. They appear after a few
  seconds, when the routers are found. In a low window there is only room for the text.
- **The verdict** beside the graph sums up all pings: where the trouble is, and how sure that
  is. It needs some minutes to be sure. See [The verdict](@/manual/verdict.md).
- **The log**, in the tab next to it, lists every ping, the newest first.

Let it run while you play or work, also [without its window](@/manual/while-you-play.md). When it lags, look at what the verdict and the
rows say. See [Graph and rows](@/manual/reading.md).

Everything you ping is [recorded](@/manual/while-you-play.md#recordings) by itself, and listed on the start screen for 30 days. You can
turn that off, or choose the folder, in the [settings](@/manual/settings.md).

## Keys {#keys}

| Key | What it does |
|---|---|
| <kbd>Enter</kbd> | Start, in the host field |
| <kbd>Esc</kbd> | Back to live, then stop, and then go to the start screen |
| <kbd>Ctrl</kbd> <kbd>B</kbd> | [Run in background](@/manual/while-you-play.md#background) |
| <kbd>Ctrl</kbd> <kbd>F8</kbd> | Mark lag, in any program |
| <kbd>Ctrl</kbd> <kbd>L</kbd> | Go to the host field |
| <kbd>Ctrl</kbd> <kbd>O</kbd> | Open a saved log |
| <kbd>Ctrl</kbd> <kbd>,</kbd> | Open the [settings](@/manual/settings.md) |
| <kbd>Delete</kbd> | Remove the suggested host that is selected |
| <kbd>←</kbd> <kbd>→</kbd> | Previous or next ping |
| <kbd>Shift</kbd> <kbd>←</kbd> <kbd>→</kbd> | Previous or next spike, loss or mark |

The theme follows your system unless you pick one at the top right. If your system asks
for reduced motion, the app does not animate.

To start right away, give the host on the command line, as in `lagtective example.com`.
Only one Lagtective runs at a time: starting it again brings its window to the front, and
shows the host that you give.
