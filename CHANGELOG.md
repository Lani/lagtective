# Release notes

What is new for those who use Lagtective. The newest version comes first.

## 0.3.0

- **Mark lag** with a button, or with Ctrl+F8 in any program while pinging, such
  as a game. Each mark is a flag in the graph and the log, and says what was wrong
  in the 30 seconds before, or that the connection looked normal. The keys can be
  changed in the settings.
- **Game mode** closes the window and goes on pinging behind an icon in the tray,
  which takes next to nothing from a game. Open brings the window back with
  everything that happened.
- **Recordings:** everything you ping is now recorded by itself and listed on the
  start screen. Recordings are removed after 30 days unless you keep them, and a
  setting turns this off.
- A button and Esc go back to the start screen once the pings have stopped.
- The command line shows marks with `--analyze`.

## 0.2.0

- **Settings**, behind the gear or with Ctrl+comma: how often to ping, how long
  to wait for a reply, the packet size, the hop limit, IPv4 or IPv6, a number of
  pings to stop after, and whether to look for routers. They are remembered.
- **Several hosts are easier to discover:** the first suggestion on the start
  screen pings two at once.
- **Remove a host you used before** from the start screen, with the cross that
  appears when you point at it, or with the Delete key.
- **About**, in the settings: the version, and links to the website, the release
  notes, the source and the licenses.
- With longer intervals the graph starts zoomed out far enough to show a line.
- The command line also takes a comma in numbers, as in `--interval 0,5`.
- **Windows:** nothing needs to be installed first. 0.1.0 did not start without
  Microsoft's Visual C++ Redistributable, which a fresh Windows does not have.
- **Linux:** a security update of the library that talks to the desktop.

## 0.1.0

The first release, for Windows and Linux.

- See where lag comes from: the app pings the routers on the way along with the
  host, and shows which part added a delay or lost a ping.
- Point at any moment, or pin it, to compare all of them. Buttons and keys go to
  the previous and next spike.
- Ping several hosts at once.
- Save a log of every ping as a CSV file, and open it again later.
- A command-line tool, `lagtective-cli`, that does the same.
