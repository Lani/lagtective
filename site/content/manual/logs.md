+++
title = "Logs"
description = "Save the pings of Lagtective to a file, open it later, and what is in it."
weight = 4
+++

## Save {#save}

Click the arrow into a tray, above the log, and choose a file. It gets all pings since the
start, and new ones are added while the app keeps pinging. The pings of all hosts and
routers are in it, not only those of the host that is shown.

The button next to it copies the log that is shown as text.

## Open {#open}

Click the folder at the top right, press <kbd>Ctrl</kbd> <kbd>O</kbd>, or drop the file on
the window.

{{ <shot name="log" narrow="log-part" alt="An opened log of an evening: 2.0 % lost, two outages, the longest 2 min 10 s." /> }}

The large number is the share of pings that were lost. Below it is when the log was made, and
how many outages there were. An outage is two or more lost pings in a row.

The command-line tool lists every outage with its time, length and place:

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
| `start`, `stop` | Begin and end of a run, with its settings and totals |
| `skipped`, `clock_change` | The computer slept, was too busy, or its clock was set |

A lost ping is written a few seconds later, when no answer can come any more.

## In a spreadsheet {#spreadsheet}

If everything ends up in one column, or latencies turn into dates, the spreadsheet expects
other separators. In Excel, use **Data > From Text/CSV**, and choose comma as the delimiter
and English as the locale. Do not save over the original, as Lagtective may no longer be able
to open it.
