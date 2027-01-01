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

The app records what you ping in a file on your computer, and removes it after 30 days unless
you keep it. These files are in `%LOCALAPPDATA%\com.lani78.Lagtective` on Windows and in the
folder above on Linux, or in the folder that you choose in the settings. Files in a folder that you
chose earlier stay until you delete them. The setting **Keep recordings** turns recording off,
apart from when it runs in the background, and a button on the log stops it while you ping. Recordings and logs have the addresses of the
hosts and routers that were pinged, your time zone, when it was running, whether you used
Wi-Fi or a cable, and how much your computer sent and received. The name of your Wi-Fi is not
in them. Keep that in mind before you share one in public.

## This website

It has no cookies, no trackers and no statistics, and it loads nothing from other
sites.

It is hosted on GitHub Pages, and the downloads come from GitHub. GitHub
[logs the IP addresses of visitors](https://docs.github.com/en/pages/getting-started-with-github-pages/what-is-github-pages#data-collection)
for security, and counts how often each file is downloaded. Its
[privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement)
applies to that.
