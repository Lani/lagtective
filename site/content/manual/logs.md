+++
title = "Logs"
description = "Where Lagtective records its pings, how to open such a file later, and what is in it."
weight = 6
+++

## Record {#save}

Everything you ping is [recorded](@/manual/while-you-play.md#recordings) in a file by itself. It has the
pings of all hosts and routers, not only those of the host that is shown. The **Log** tab has
three buttons for it:

{{ <shot name="recording" small={true} alt="The Log tab with its three buttons at the top right: a folder with an arrow, a page with lines, and two sheets. Below them is the list of pings." /> }}

| From left to right | What it does |
|---|---|
| Folder with an arrow | Shows the file in its folder, for example to send it to your provider |
| Page that gets a new line for each ping | Stops recording, while the pings go on. Click again to go on: the same file also gets what it missed, even after the pings have stopped. It has a tick once the pings are over and the file is complete |
| Two sheets | Copies the log that is shown as text |

If **Keep recordings** is off in the [settings](@/manual/settings.md), nothing is recorded until
you click the second button, which is an arrow into a tray then. The file still begins with the
first ping.

The command-line tool writes a log with `--log`, see
[Command line](@/manual/command-line.md).

## Open {#open}

Click the folder at the top right, press <kbd>Ctrl</kbd> <kbd>O</kbd>, or drop the file on
the window.

{{ <shot name="log" narrow="log-part" alt="An opened log of an evening: 2.0 % lost, two outages, the longest 2 min 10 s." /> }}

The large number is the share of pings that were lost. Below it is when the log was made, and
how many outages there were. An outage is two or more lost pings in a row. Beside the graph is
[the verdict](@/manual/verdict.md) on all of it.

The command-line tool shows the verdict too, and lists every outage with its time, length and
place:

```
lagtective-cli --analyze evening.csv
```

```
Outages of all hosts at once: 2
  2026-01-10 20:42:00      48.0 s  between hop 1 (192.168.1.1) and hop 2 (203.0.113.1)
  2026-01-10 21:51:00  2 min 10 s  beyond hop 2 (203.0.113.1)
```

## What is in the file {#format}

A log is a CSV file with one line for each ping. If several hosts were pinged, their lines
are mixed.

| Column | Contents |
|---|---|
| `time_utc` | When the ping was sent, in UTC |
| `host`, `address` | What was pinged. `host` is `hop 2` for the second router on the way |
| `seq` | Number of the ping, from 1 |
| `result` | See below |
| `latency_ms` | For `reply` and `late` |
| `reply_ttl` | TTL of the reply, if the system reports it |
| `from` | Who replied, or who reported the problem |
| `detail` | Settings, reasons and explanations |

| Result | Meaning |
|---|---|
| `reply`, `late` | Answered in time, or up to 4 seconds too late |
| `lost` | No answer |
| `unreachable`, `ttl_expired` | The network reported a problem. Counts as loss |
| `not_sent` | A problem on this computer. Does not count as loss |
| `unfinished` | Stopped before an answer could come. Does not count |
| `mark` | You marked lag at this moment |
| `connection` | Wi-Fi with its signal or cable, the router, and how much this computer received and sent. The name of the Wi-Fi is not saved |
| `start`, `stop` | Begin and end of a run, with its settings and totals |
| `skipped`, `clock_change` | The computer slept, was too busy, or its clock was set |

A lost ping is written a few seconds later, when no answer can come any more.

## In a spreadsheet {#spreadsheet}

If everything ends up in one column, or latencies turn into dates, the spreadsheet expects
other separators. In Excel, use **Data > From Text/CSV**, and choose comma as the delimiter
and English as the locale. Do not save over the original, as Lagtective may no longer be able
to open it.
