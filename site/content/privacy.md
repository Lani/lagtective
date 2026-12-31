+++
title = "Privacy"
description = "Lagtective collects nothing, and neither does this website."
+++

Lagtective collects nothing, and neither does this website.

## The app

There is no account and no telemetry, and it does not look for updates. What it
sends over the network is:

- **Pings** to the hosts that you type and to the nearest routers on the way to
  the first one. As with any ping, they see your IP address.
- **Name lookups** through your system, if you type a name such as `example.com`.

With `--path` and no host, the command-line tool pings 1.1.1.1 and 8.8.8.8, which
belong to Cloudflare and Google.

The app remembers the theme you chose, your settings, the last four entries in
the host field, and the size and place of its window. That stays on your computer, in
`%APPDATA%\com.lani78.Lagtective` on Windows and
`~/.local/share/com.lani78.lagtective` on Linux. Delete the folder to forget them.

Pings are only written to a file if you save a log. A log has the addresses of the
hosts and routers that were pinged, your time zone, and when it was running. Keep
that in mind before you share one in public.

## This website

It has no cookies, no trackers and no statistics, and it loads nothing from other
sites.

It is hosted on GitHub Pages, and the downloads come from GitHub. GitHub
[logs the IP addresses of visitors](https://docs.github.com/en/pages/getting-started-with-github-pages/what-is-github-pages#data-collection)
for security, and counts how often each file is downloaded. Its
[privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement)
applies to that.
