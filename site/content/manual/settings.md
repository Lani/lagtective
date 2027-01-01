+++
title = "Settings"
description = "How often Lagtective pings, IPv4 or IPv6, and the other settings of the app."
weight = 5
+++

Open the settings with the gear at the top right, or with <kbd>Ctrl</kbd> <kbd>,</kbd>. The
defaults suit most connections.

{{ <shot name="settings" alt="The settings: interval, timeout, packet size, hop limit, stop after, IP version, whether to look for routers, the shortcut to mark lag, whether to keep recordings and in which folder, with buttons to restore the defaults, cancel and save." /> }}

Nothing changes until you press **Save**, and a change to the pings applies the next time you
start. **Cancel** or <kbd>Esc</kbd> leaves everything as it was. **Restore defaults** puts
the usual values back, which you then save. The settings are remembered.

| Setting | What it does | Default |
|---|---|---|
| Interval | Seconds between two pings, from 0.001 to 86400 | 1 |
| Timeout | Seconds a reply may take, from 0.001 to 86400 | 1 |
| Packet size | Bytes of data in each ping, from 0 to 65500 | 56 |
| Hop limit (TTL) | How many routers a ping may pass, from 1 to 255 | 64 |
| Stop after | Stop by itself after this many pings. Empty for no end | Empty |
| IP version | Any, IPv4 or IPv6, for hosts that have both | Any |
| Look for routers | Ping the nearest routers too. Without them there are no rows for them | On |
| Shortcut to mark lag | The keys that [mark a moment of lag](@/manual/while-you-play.md#marks), in any program while pinging | Ctrl+F8 |
| Keep recordings | Record everything you ping by itself. [Recordings](@/manual/while-you-play.md#recordings) are removed after 30 days, unless you keep them. In the background it always records | On |
| Folder for recordings | Where new recordings go. See [below](#folder) | The app’s own folder |

Write parts of a second as `0.5` or `0,5`.

A shorter interval can catch shorter hiccups, but some routers ignore pings that come often.
Leave **Look for routers** on if you want to know where lag comes from.

## Folder for recordings {#folder}

Recordings go to the [app’s own folder](@/manual/while-you-play.md#recordings). Click **Change…** to choose
another one. It gets a folder **Lagtective recordings**, so that nothing but recordings is ever
removed after 30 days. The cross goes back to the app’s own folder.

- Earlier recordings stay where they are. They are no longer listed or removed, but you can still
  [open](@/manual/logs.md#open) them, or move them to the new folder yourself.
- Avoid folders that are synchronized, such as Documents with OneDrive. A file that grows all the
  time would be uploaded again and again, which can cause lag itself.

## About {#about}

The **About** button in the settings shows the version, and links to this website, the
[release notes](@/releases.md), the source code and the [licenses](@/licenses.md).
