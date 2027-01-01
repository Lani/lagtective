+++
title = "Manual"
description = "How to use Lagtective: first start, reading the graph and the rows, settings, logs and the command line."
template = "manual.html"
page_template = "manual.html"
sort_by = "weight"
+++

Lagtective pings one or more hosts once a second, unless you set another
interval, together with the nearest routers on the way. When it gets slow or a ping is lost, it shows on which part of
the way that happened.

- [First start](@/manual/first-start.md): what to type, and what you see
- [Graph and rows](@/manual/reading.md): what the colours mean, and how to tell where a
  delay came from
- [The verdict](@/manual/verdict.md): where the trouble is, how sure that is, and what good
  jitter is
- [While you play](@/manual/while-you-play.md): running in the background, marking lag with a key, and recordings
- [Settings](@/manual/settings.md): how often to ping, and the rest
- [Logs](@/manual/logs.md): save the pings, and look at them later
- [Command line](@/manual/command-line.md): the same without a window

## Words

A **ping** is a small message that a computer answers right away. The time until
the answer is back is the **latency**, in milliseconds (ms). Lag in a game is a
high latency, one that jumps up and down, or lost pings. How much it jumps is the
[jitter](@/manual/verdict.md#jitter).

A **host** is a computer on the internet, given by its name or address.

A **hop** is a router that your traffic passes on its way there. Hop 1 is the
nearest, and usually your own. The app does not call it “your router”, as it cannot
know who owns it.
