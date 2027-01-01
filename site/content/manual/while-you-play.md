+++
title = "While you play"
description = "Use Lagtective while you play: running in the background, marking lag with a key, and recordings to look at afterwards."
weight = 4
+++

You cannot watch a graph while you play. So let Lagtective ping in the background, press a key
when it lags, and look at what happened afterwards.

1. Start pinging, and click **Run in background** at the top right, or press
   <kbd>Ctrl</kbd> <kbd>B</kbd>. In a narrow window it is the button with an arrow in a window. The window closes,
   and an icon appears in the tray, next to the clock. A short notification says so, and which
   keys mark lag.
2. Press <kbd>Ctrl</kbd> <kbd>F8</kbd> when it lags. A short sound confirms it.
3. Click the icon afterwards, or start Lagtective again. The window comes back with
   everything that happened, and a flag for each mark.

## Run in background {#background}

The pings go on as before, but without a window there is nothing to draw. It uses less than
half a percent of one processor core and about 30 MB of memory.

Point at the icon to see what it pings, how many marks there are, and the keys. Its menu has:

| Choice | What it does |
|---|---|
| Open | Brings the window back, and goes on pinging |
| Mark lag | The same as the keys |
| Stop | Ends the pings, and opens the window to look at them |

On Windows, the icon may be behind the small arrow in the taskbar. On GNOME, tray icons need
the extension
[AppIndicator](https://extensions.gnome.org/extension/615/appindicator-support/). Without a
tray it cannot run in the background, but the keys also work while the window is open behind the game.

## Mark lag {#marks}

The keys work in every program while Lagtective pings, with or without its window. In the window
you can also click the flag above the graph.

Each mark looks at the 30 seconds before it, as people press a little late, and tells the worst
that happened:

{{ <shot name="mark" alt="A flag in the graph marks a moment of lag, and it is picked. The text says what was wrong: +44 ms between hop 1 and hop 2, 4 s earlier." /> }}

| It says | Meaning |
|---|---|
| +44 ms between hop 1 and hop 2, 4 s earlier | The connection was slow there. The places mean the same as in [Graph and rows](@/manual/reading.md#where) |
| The connection looked normal | The pings were fine. It may be the game, its server or your computer |

Point at a flag to read it. The previous and next buttons above the graph stop at marks too.

One ping per second can miss a hiccup of a few tenths of a second. To see more, set the
interval to 0.5 in the [settings](@/manual/settings.md) before you start.

## If the keys do nothing {#keys}

- **Another program uses them.** The settings say so, next to **Shortcut to mark lag**. Click the
  keys there and press others. Letters and digits need <kbd>Ctrl</kbd> or <kbd>Alt</kbd>.
- **The game runs as administrator.** Windows may then keep the keys to the game.
- **Some Linux desktops** with Wayland have no shortcuts for all programs. The keys then only
  work in X11 programs, which many games are. The settings say so.

While Lagtective pings, other programs do not get these keys.

## Recordings {#recordings}

Everything you ping is recorded by itself, in the background always. The start screen lists the
recordings with their length, marks and outages. Click one to open it, with
[the verdict](@/manual/verdict.md) on all of it. To get to the start screen, stop, and then click
the house or press <kbd>Esc</kbd>.

Recordings are removed after 30 days. Click the bookmark to keep one. **Show in folder** opens the
folder with the files, which are normal [logs](@/manual/logs.md): send one to your provider, or
delete those you do not want. You can also [stop recording](@/manual/logs.md#save) while it pings.

The files are here, unless you choose another folder in the [settings](@/manual/settings.md#folder):

| System | Folder |
|---|---|
| Windows | `%LOCALAPPDATA%\com.lani78.Lagtective\recordings` |
| Linux | `~/.local/share/com.lani78.lagtective/recordings` |
