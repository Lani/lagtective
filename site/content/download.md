+++
title = "Download"
description = "Lagtective for Windows and Linux, with checksums and older versions."
template = "download.html"
+++

Both downloads are for 64-bit Intel and AMD computers (x86_64). There is nothing
to install: unpack the file and start the program. Each download has the app and
[the command-line tool](@/manual/command-line.md).

## Windows {#windows}

Right-click the zip file and choose **Extract All**. Then start `lagtective.exe`
in the new folder.

- The programs are not signed yet, so Windows may warn before it starts one. If
  you trust the download, choose **More info** and then **Run anyway**.

## Linux {#linux}

```
tar xzf lagtective-*-linux-x86_64.tar.gz
cd lagtective-*-linux-x86_64
./lagtective
```

It needs:

- glibc 2.35 or newer, as in Ubuntu 22.04 and later.
- For the app, Wayland or X11 and a graphics driver. A bare WSL install has
  neither. On Fedora:

  ```
  sudo dnf install libwayland-client libxkbcommon libxkbcommon-x11 \
    mesa-libEGL mesa-dri-drivers mesa-vulkan-drivers libX11-xcb libXcursor libXi
  ```

- For the file dialogs, and the keys to mark lag on Wayland, a desktop portal, which most
  desktops have.
- To [run in the background](@/manual/while-you-play.md#background), a desktop with tray icons. GNOME needs the extension
  [AppIndicator](https://extensions.gnome.org/extension/615/appindicator-support/).
- For the sound of a mark, `pw-play`, `paplay` or `aplay`. Most desktops have one.
- Permission to ping without root, which most distributions give. If it says that
  it is not allowed to open an ICMP socket, this allows it for everyone:

  ```
  echo 'net.ipv4.ping_group_range = 0 2147483647' | sudo tee /etc/sysctl.d/99-ping.conf
  sudo sysctl --system
  ```
