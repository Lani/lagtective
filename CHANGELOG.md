# Release notes

What is new for those who use Lagtective. The newest version comes first.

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
