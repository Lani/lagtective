+++
title = "Graph and rows"
description = "What the colours in Lagtective mean, and how to tell where a delay or a lost ping came from."
weight = 2
+++

{{ <shot name="rows" alt="The graph with five spikes and two outages, and below it a row for each part of the way: to hop 1, hop 1 to hop 2, on to 1.1.1.1 and on to 8.8.8.8." /> }}

## The graph {#graph}

The line is the latency of one host. Its colour goes from teal for fast to orange for
slow. A red band with a cross is a loss: no answer came. A grey band with a dash is a ping
that your computer could not send, for example without a network. That does not count as
lost.

Drag the graph to look back, and scroll to zoom.

## The rows {#rows}

Each row is a part of the way, from near to far, and its bars show the delay that this
part added. So a spike is orange in the row where it came from, and not in the ones
behind it.

| Mark | Meaning |
|---|---|
| {{ <mark kind="usual" /> }} | The usual delay |
| {{ <mark kind="slow" /> }} | More than usual. This part of the way was slow |
| {{ <mark kind="lost" /> }} | Lost. No answer came from the end of this part |
| {{ <mark kind="ignored" /> }} | The router ignored a ping, but others got past it. That is no fault |
| {{ <mark kind="unsent" /> }} | Your computer could not send the ping |
| {{ <mark kind="gap" /> }} | Nothing was sent, for example because the computer slept |

Click the name of a row to see that host or router in the graph and the log.

## What it tells you {#where}

| Slow or lost | Probably |
|---|---|
| To hop 1 | Your own network. Often Wi-Fi, or something else that uses the connection |
| Hop 1 to hop 2 | The line to your provider, or your provider |
| Further on, to all hosts | Your provider, or what is behind it |
| Further on, to one host | That host, or the way to it. Your connection is fine |

- **One spike is only a hint.** Each router and host gets a ping of its own, a moment
  apart, so a short spike may hit just one of them. Look for a place that keeps coming
  back. [The verdict](@/manual/verdict.md) does that for you.
- **Hop 1 may not be yours.** It usually is, but not always. If you have two routers in a
  row, both are at home. In WSL, hop 1 is Windows.
- **The last hop shown** is normally the first router of your provider. The app does not
  look for more behind it. “Beyond hop 2” means that hop 2 still answered, and something
  behind it did not.
- **A connection that gets slow and stays so** counts as usual for the colours after a few
  minutes. The verdict still finds it.

## Look at a moment {#moment}

Point at the graph or the rows to see one moment everywhere. The exact delay of each part is
at the right, and the text under the large number says where it came from, such as “+44 ms
between hop 1 and hop 2”.

{{ <shot name="spike" alt="A spike of 55.8 ms is picked. The text says: +44 ms between hop 1 and hop 2, and the bar in that row is orange." /> }}

Click to pin the moment. Click it again or press <kbd>Esc</kbd> to let go.

Above the graph, the two buttons with a spike go to the previous and next spike, loss or
[mark](@/manual/while-you-play.md#marks). The dot with
waves goes back to live.
