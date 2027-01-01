+++
title = "The verdict"
description = "What the verdict of Lagtective means, how sure it is, what good jitter is, and what to do next."
weight = 3
+++

The **Verdict** tab, beside the graph, sums up all pings since the start: where the trouble
is, how sure that is, and what it is based on. It changes as more pings come in. Open a
[saved log](@/manual/logs.md) to get the verdict on that.

{{ <shot name="verdict" small={true} alt="The verdict: likely between hop 1 and hop 2. That part of the way had 1 loss and 13 spikes, and there was 1 loss beyond hop 2. Below that: 178 of 9000 pings lost, and a jitter of 1.1 ms, which is steady." /> }}

## What it says {#says}

| It says | Meaning |
|---|---|
| Learning what is usual | The first 30 pings show what your connection is like |
| Likely … | Most problems were in this place, and that is hardly a coincidence |
| Possibly … | Most were there, but there are too few to be sure. Ping for longer |
| Problems in different places | No part of the way has most of them |
| Only on the way to a host | The other hosts worked at those moments, so your connection did too |
| Uneven latency | No single place stands out, but the [jitter](#jitter) is high |
| No problems found | There were none in the pings. Hiccups between two pings can be missed |

It only calls a place “your own network” if the first router is the one in the settings of
your system. Otherwise it names the hops, such as “between hop 1 and hop 2”, which mean the same
as in [Graph and rows](@/manual/reading.md#where).

## What to do about it {#then}

| Place | Try this |
|---|---|
| Your own network | A cable instead of Wi-Fi, or a place nearer to the router |
| The line to your provider | Look for something at home that fills the line, such as a download, an upload or a backup. If it also happens without one, tell your provider, and send a log |
| Further on | Nothing at home will help. If it lasts, tell your provider |
| Only on the way to a host | Ask whoever runs that host, such as the makers of the game |

The verdict says if this computer itself filled the line. It cannot see what other devices at
home do.

## The places {#places}

There is a row for each part of the way, with the spikes and losses that came from it. Click
one to see its worst moment in the graph, and click again for the next one.

Only problems that at least two pings showed at the same moment count. Routers often answer
late or not at all although they pass on everything else at full speed, so what only one ping
showed is no proof. That is also why it helps to ping two hosts, such as `1.1.1.1 8.8.8.8`.

Spikes below 20 ms are listed as small, and never decide the verdict.

## Lost pings {#lost}

Losses can be felt in games and calls. It takes about 300 pings without one, which is
5 minutes, to rule out that 1 in 100 gets lost.

## Jitter {#jitter}

Jitter is how much the latency changes from one ping to the next, on average. If
answers take 20, 25, 20 and 25 ms, the jitter is 5 ms. Lower is better.

| Jitter | It says | Meaning |
|---|---|---|
| Below 10 ms | {{ <dot kind="steady" /> }} steady | Good. Nothing to worry about |
| 10 to 30 ms | {{ <dot kind="fairly" /> }} fairly steady | Usually fine. Programs for calls even it out |
| 30 ms or more | {{ <dot kind="uneven" /> }} uneven | Voices in calls can break up, and games may stutter |

The limit of 30 ms is the one that
[Microsoft gives for calls](https://learn.microsoft.com/en-us/previous-versions/skypeforbusiness/optimizing-your-network/media-quality-and-network-connectivity-performance).
The one of 10 ms is a rule of thumb. For games there is no proven limit: in
[a study with a shooter](https://doi.org/10.1145/3611027), changes of up to 50 ms made no
clear difference to how well people played, while a high latency did.

With several hosts, the jitter is that of the steadiest one, so that one bad host does not
make your connection look bad. It needs about a minute of pings.

## Connection {#connection}

Shows whether you use a cable or Wi-Fi, and how strong the signal is. A weak signal is a common
cause of trouble in your own network.
