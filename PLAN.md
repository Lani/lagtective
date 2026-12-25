# Plan: a log that an ISP can rely on

Goal: a log file that can be attached to a support case with an ISP, and that
holds up when a network technician questions it.

It comes from a review on 2026-12-25. Single measurements were found to be
accurate; what was counted as loss, and how little was recorded, were not good
enough. [PRD.md](PRD.md) describes the product as it is; this file is what to do
next. Tick off tasks as they are finished, and move lasting decisions to the PRD.

| Step | Status |
|---|---|
| 1. Count correctly | Done, 2026-12-25 |
| 2. Write a log file | Done, 2026-12-25 |
| 3. Show where the fault is | Not started |

## Step 1: Count correctly

Problems found in the review:

| Problem | Seen |
|---|---|
| Faults on this computer count as loss | No network at all: "3 sent, 100% loss", though nothing was sent |
| Lost probes delay the next ones, which understates loss | Half the time down with `-i 0.1 -W 1`: 9.1% instead of about 50% |
| Windows does not keep short timeouts | `-W 0.002`: 100% loss on Linux, 0% on Windows, same host |
| Late replies look the same as lost ones | Follows from the code: a reply after the timeout was thrown away |

- [x] Send on a fixed schedule, without waiting for earlier probes
- [x] Apply the timeout in shared code, so that it means the same on both systems
- [x] Report a reply after the timeout as late, not lost
- [x] Count probes that could not be sent separately, outside the loss figure
- [x] Show the difference in the command line, the app and the copied log
- [x] Tests that do not depend on the network or on timing, on both systems

## Step 2: Write a log file

- [x] Write each result as it happens, so a crash or power cut loses little
- [x] Pick a format: CSV, as it opens in a spreadsheet
- [x] Per probe: UTC time with milliseconds, sequence number, target name and
      address, result, latency, reply TTL, and the address that reported an error
- [x] Per run: tool version, operating system, interval, timeout, late window,
      size, TTL, time zone, start and end
- [x] Read the clock for every probe, as counting from the start goes wrong on
      Linux when the computer sleeps
- [x] One line per probe: a lost one is held back until no late reply can come
- [x] Mark gaps when the computer slept or the tool could not keep up
- [x] Command line: an option for the log file, and times in the normal output
- [x] Command line: do not crash when the output is closed early (`| head`), and
      print the summary on SIGTERM too
- [x] App: save the log, and show which router reported an error
- [x] Load a log to analyse it, in the command line and the app

## Step 3: Show where the fault is

Pinging one host only shows that something along the way failed. Comparing
several at the same time shows where.

- [x] Ping several targets at once, in one log
- [x] Suggest the targets: the user's own router, the ISP's first hop, and one or
      two outside hosts
- [x] Find the first hop by raising the TTL, as traceroute does
- [x] Show which targets each outage affected. `--analyze` already lists the start
      and duration for one target
- [x] Say in the report that routers may limit or ignore pings, so loss at one
      hop proves nothing if the hosts beyond it answer
- [x] Decide how several targets look in the app, following
      [DESIGN.md](crates/ping-gui/DESIGN.md): a lane for each below the graph

## Not planned

Signing logs or proving that they were not edited. An ISP will compare a log
with its own measurements rather than trust it as evidence.
