+++
title = "Command line"
description = "How to use lagtective-cli: options, results and finding where a fault is."
weight = 7
+++

`lagtective-cli` does the same as the app, without a window. It is in the same download.
Open a terminal in that folder, and start it as `.\lagtective-cli` on Windows or
`./lagtective-cli` on Linux.

```
lagtective-cli 1.1.1.1
lagtective-cli --path --log evening.csv
lagtective-cli --analyze evening.csv
```

It runs until you press <kbd>Ctrl</kbd> <kbd>C</kbd>, and then prints a summary with
[the verdict](@/manual/verdict.md).

## Find where a fault is {#path}

With `--path` it also pings the nearest routers on the way, up to the first one of your
provider. Without a host it uses 1.1.1.1 and 8.8.8.8. The results are side by side, and at the
end it lists each outage and its place:

```
Outages of all hosts at once: 1
  2026-01-10 20:42:00      48.0 s  between hop 1 (192.168.1.1) and hop 2 (203.0.113.1)
```

- “Beyond hop 2” means that hop 2 still answered but none of the hosts did.
- Outages of only one of the hosts are listed apart. Your connection worked then.
- Routers may limit or ignore pings. Loss at a hop proves nothing if the hosts behind it
  answered. Routers that never answer pings are left out.
- The routers are looked up once, at the start.

## Options {#options}

| Option | Meaning | Default |
|---|---|---|
| `-c`, `--count` | Stop after this many pings | until Ctrl+C |
| `-i`, `--interval` | Seconds between pings | 1 |
| `-W`, `--timeout` | Seconds a reply may take | 1 |
| `-s`, `--size` | Size of the ping in bytes, without headers | 56 |
| `-t`, `--ttl` | How many routers a ping may pass (TTL) | 64 |
| `-p`, `--path` | Also ping the nearest routers on the way to the first host | off |
| `-4`, `-6` | Use IPv4 or IPv6 only | either |
| `-l`, `--log` | Also write every result to this file | no log |
| `-a`, `--analyze` | Show what a log says, instead of pinging | |

If the file for `--log` is a log already, it is added to. Other files are left alone.

## Results {#results}

| Result | Meaning | Counts as loss |
|---|---|---|
| Reply | Came in time | No |
| Late reply | Came up to 4 seconds after the timeout | No, listed as late |
| Timed out | No reply, unless a late one follows | Yes |
| Unreachable, TTL expired | The network reported a problem | Yes |
| Not sent | A problem on this computer, such as no network | No, listed apart |

After the last ping it waits up to 4 seconds past the timeout for late replies.
<kbd>Ctrl</kbd> <kbd>C</kbd> ends it at once, and leaves out pings without a result yet.

For scripts, the exit code is 0 if replies came in time, 1 if none did, and 2 after an
error or if nothing could be sent. With several hosts, a reply from one is enough. Routers do
not count.

Over IPv6, Windows does not report the TTL of replies.
