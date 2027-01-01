# Design system for lagtective-gui

Read this before adding or changing anything visible. It records the choices
behind the app and the values that are not named in the code. For colours,
[src/theme.rs](src/theme.rs) is the source of truth.

## Goal

The app should look a couple of years ahead of its time while feeling obvious
to use: a precise instrument, not a dashboard. When in doubt:

1. **The data is the interface.** The current latency and the graph get the
   space and the contrast. Everything else stays quiet.
2. **Colour means data.** Controls are monochrome, so anything coloured says
   something about the network.
3. **Motion explains, and never delays.** It shows where something came from or
   what changed. Input always works while things move.
4. **Fewer, better things.** Prefer a good default to a setting, and a control
   in place to a dialog.
5. **Show only what was measured.** The graph curve never overshoots its
   points, gaps are not bridged, and numbers do not count up through values
   that never occurred.

## Colour

Always take colours from `Palette`; never write a literal in a widget. Each
colour has a light and a dark value, and the palette fades between them.

| Role | Use for |
|---|---|
| `ground` | The window, and the graph, which has no panel of its own |
| `raised` | What floats above it: host field, panel, tooltips, dialogs |
| `tonal` | Quiet button fills, switch tracks, highlighted rows |
| `thumb` | The movable part of a switch |
| `dim` | Over the window while a dialog is open |
| `hairline` | 1 pt borders and grid lines |
| `ink` | Main text, the primary button's fill, focus |
| `muted` | Labels, times, units, icons that are not selected, pings that were not sent |
| `latency(ms)` | Any mark that stands for a latency |
| `slow`, `slow_text` | A delay that is longer than usual, as a mark and in text |
| `lost` | Lost pings, and errors the user has to know about |

- Text on an `ink` fill is `raised`.
- Hover and press shift a fill slightly towards `muted`. They never add a hue.
- Never rely on colour alone: a loss also has a cross and the words "No reply".
- Only the network can lose a ping. One that this computer could not send is
  `muted`, with a dash and the words "Not sent".
- The line and the bands stop at a gap, for example when the computer slept.
- Text contrast is at least 4.5:1 and marks at least 3:1. A test in `theme.rs`
  checks this; add new roles to it.
- A router that ignored pings while others got past it is hollow, not solid: it
  is no fault. See Rows.
- The one exception to rule 2 is selected text in a field, which is teal.

## Type

One variable font, Google Sans Flex, in three voices:

| Function | Voice | Use for |
|---|---|---|
| `theme::text` | Regular | Reading text, labels, times |
| `theme::strong` | Semibold | Values, button labels, panel titles |
| `theme::display` | Large and rounded | The current latency, or the loss of an opened log, and the start headline only |

| Size | Use for |
|---|---|
| 12–13 | Axis labels, times, stat labels, small buttons |
| 14–15 | Log values, status line, errors, primary button |
| 17–18 | Host field, panel titles, stat values |
| 28 and up | `display` only |

The logo of Apps by Lani has two weights of its own, `theme::logo`. Use them for
nothing else.

Digits all have the same width, so changing numbers do not jitter. Line up text
of different sizes with `text_on_baseline`. Format latencies with `format_ms`.

## Shape, space and depth

- Controls are pills: `pill(height)`. They are 30–38 pt high; the host field is
  48 when docked and 52 on the start screen.
- The panel has radius 22, rows inside it 10. Nested corners share a centre:
  inner radius = outer radius − the gap between them.
- Window margin 20. Floating panels sit 12 from the window edge. Gaps between
  related controls are 8.
- Depth is a soft shadow in `palette.shadow` plus a hairline border: offset 1,
  blur 4 for thumbs; 4, 16–20 for tooltips and the field; 6, 28 for panels.
- No cards around things that already stand apart. No decorative gradients; the
  shading below the graph line is data.
- The gear for the settings sits left of the theme switch, and the folder that
  opens a log left of that. Once the pings have stopped, a house left of those goes
  back to the start screen. Below 560 wide they are only on the start screen;
  Ctrl+comma, Ctrl+O, Esc and dropping a file work everywhere.
- The smallest window is 420 × 660. Below 860 wide the panel moves under the
  graph, and when the area next to it is below 640 the totals move under the
  large number.

## Rows

Below the graph, if there is more than one target ([src/bars.rs](src/bars.rs)).
They share its time axis, line, dragging and zooming. Each row is a stretch of
the way, and its bars are the delay that this stretch added. So one spike is
orange in one row, and that is where it came from. What a stretch added is worked
out in [src/stretches.rs](src/stretches.rs).

- From near to far: routers by distance, then hosts. Names are "To hop 1", "Hop 1
  to hop 2" and "On to 1.1.1.1", or "Hop 2" and the host below 560 wide. Never
  "Your router": that is a guess. The address and the figures are in the tooltip.
- Bars are teal at 55%, or `slow` if the delay is more than usual. All rows have
  the same scale. They are at least 3 pt wide: zoomed out, one stands for a slice
  of time and shows the worst of it.
- A loss is a 14 pt block in `lost`, with a cross if there is room. A hollow
  `muted` block is a router that ignored pings, a thin `muted` line a ping that
  was not sent, and a gap is empty.
- At the right is the exact value of each row, for the moment that is pointed at
  or else for the newest ping of the target in the graph, so that they match the
  large number.
- The name of the target in the graph is semibold on a `tonal` pill. Clicking a
  name shows that target.
- Rows are 24 to 38 high and take at most half of the height. If the graph would
  get less than 100, there are none; the text under the large number remains.
- How wide a mark is and when there is room for a cross or a dot depends on the
  points per ping, not per second. With a long interval the graph starts zoomed
  out, so that at least 10 pings fit.
- They open with `SMOOTH` once the routers are found. The graph makes room.

## The panel

Beside the graph ([src/panel.rs](src/panel.rs)), with two tabs: **Verdict**, which
is in front, and **Log**. The tab stays the same for the next session. The
buttons that show the file, record and copy belong to the log, so they are only there. The
one for the file is the first from the left, as it is not always there.

The verdict ([src/verdict.rs](src/verdict.rs)) is about all pings, and the text
under the large number only about one moment. Do not say the same in both.

- From top to bottom: the conclusion in `strong` 17, what it is based on in
  `muted`, a row for each part of the way, a hairline, and then lost pings, jitter
  and connection. Each row is there from the start, so that nothing moves.
- What is not known yet says what it needs: "Needs 4 more min", rounded, as a
  number that counts down draws the eye.
- Jitter has a dot of 8 before it and a word behind it, as few know what is good:
  `Palette::rating` from the latency colours. The word says the same as the dot, and the
  tooltip gives the limits.
- Of the texts, only trouble has colour: `slow_text` for spikes and `lost` for losses. What only
  one ping showed is `muted`, as it is no more than a hint.
- A row with an arrow goes to its worst moment in the graph, and the next click to
  the next one.
- Be exact: "Likely" and "Possibly" have fixed meanings in `lagtective-core`. Never
  word a conclusion here, or stronger than it is.
- In a low panel, the rows follow the text right away, so that one is cut off and
  shows that there are more.

## The top of the window

- The host field with Start or Stop is at the left. At the right is what is about the
  whole window: "Run in background" or home, open, settings and the theme.
- What is about the view goes above the graph. So "Run in background" is not there.
- "Run in background" is there while pinging, and home once that has stopped. They share the
  place left of the folder, so nothing else moves. "Run in background" is an icon if its name does
  not fit. Below 560 wide it takes the place of the theme switch, so that the field has room.

## Looking at a moment

- One vertical line goes through the graph and all rows. The large number, the
  text under it, the rows and the log are all about that moment.
- Clicking pins it, which puts a dot on top of the line and holds the view.
  Clicking there again, Esc or "Back to live" lets go. Esc only stops the pings
  if there is nothing else to leave, and then goes back to the start screen if
  everything is in a file.
- The buttons beside the span go to the previous and next spike, loss or mark, and back
  to live. The last is only there while away, at the far left, so that nothing
  moves when it appears. Left and Right go one ping, with Shift one spike.
- The text says where a delay or loss came from. With nothing pointed at, it says
  the last outage in view. The room for it does not change, or the graph would
  jump while pointing.
- The large number does not roll while looking back, as that is not news.

## Marks

- A mark is a flag: in the graph at the top of a thin pole, in the log as a row of
  its own between the pings. Flags are `muted`, and `ink` while they are looked at.
  They are the user's, not the network's, so they have no colour.
- "Mark lag" is a flag next to the spike buttons, only while pinging.
- Pointing at a mark or pinning it puts its answer under the large number: "Lag
  marked 21:14:03 · +85 ms before hop 1, 4 s earlier". A new one shows its answer
  for 10 seconds.

## Recordings

On the start screen 50 below the suggestions, as wide as the host field, which moves
up for them. Without any there is nothing, not even the title. Rows are 46 high
with radius 14: day, time and length in `strong` 14, the hosts below in 12.5
`muted`, and marks and outages at the right. The bookmark keeps one, and is filled
if it is kept. Its tooltip has the day on which it is removed otherwise.

## Motion

Everything that moves is a `Spring` ([src/motion.rs](src/motion.rs)). Springs
can be redirected halfway and keep their momentum, and they jump to the end when
the user has asked the system for reduced motion.

| Response | Use for |
|---|---|
| 0.10–0.16 s | Direct feedback: hover, press, graph cursor |
| `SNAPPY` 0.22 s | Controls: thumbs, icons, focus, small shifts |
| 0.3 s | New data: rolling digits, the line growing, log rows |
| `SMOOTH` 0.38 s | Large areas: zoom, vertical scale, theme fade |
| 0.45–0.6 s | Rare moments: start screen to results, coming to a stop |

- No bounce, no fixed-length animations, no delays before something appears.
- Change state on the click, then animate towards it. Never wait for a spring.
- Opacity must reach full or zero; do not leave things half faded.
- Nothing loops. The echo at the tip of the line runs once per reply.
- `Motion` requests frames while springs move. Do not call `request_repaint`
  every frame, or the app stops resting between pings.

## App icon

A magnifying glass with a spike in a ping line, teal and orange as in the app.
The sources are in [assets/icon](assets/icon):

- `lagtective.svg` for 32 pixels and up, `lagtective-small.svg` for 16 and 24,
  where the calm part of the line is simplified.
- `lagtective-mono.svg`, one colour. Not used yet: the tray shows the icon in
  colour, as it has to be seen on light and dark taskbars.

The PNGs for the window, the `.ico` for Windows and the icons in
`packaging/linux/icons` are rendered from these. After a change, render all of
them again. The window icon is the small drawing on Windows, which only shows it
small, and the full one on Linux.

## Apps by Lani

Drawings that are shared with the website, in [assets/brand](assets/brand):

- `apps-by-lani-light.svg`, `-dark.svg` and `-mono.svg`: the logo of all apps
  by Lani, a handwritten l and the name. For light and dark backgrounds, and in
  one colour. It stays in the background: 18 high in the app.
- `horns.svg`: the sign of the horns, solid, for "Made with Claude &". It is
  heavier than the other icons, as it sits in a line of text and is small there.

[src/brand.rs](src/brand.rs) reads the shapes from these files and draws them in
the colours of the theme, so a change to a file shows in the app. It only knows
the few SVG commands that they use. The words of the logo are set in the font of
the app, in the same weights, and are not read from the file.

## Controls

Reuse these from [src/widgets.rs](src/widgets.rs) before making a new one:

- `TextButton`: every action with a label. `Kind::Main` is the main button of a
  dialog, and `Kind::Link` opens a web page, with the address as its tooltip.
- `Suggestion`: hosts to start with. A recent one has a cross at its right end
  while it is pointed at or has the focus. The text moves aside for it, so that
  the size stays the same, and Delete does the same as the cross.
- `Field`: a number with its unit, in a dialog. Typing replaces what is in it when
  it gets the focus by keyboard.
- `Link`: a word or an icon in a line of text that opens a web page. Underlined,
  and `muted` like the text around it.
- `IconButton`: actions whose icon is enough, such as open, copy and record. Always
  with a tooltip. Its `Surface` is `Hover` in a panel header, `Tonal` next to
  other controls such as the spike buttons, and `Floating` for "Back to newest", which is there whenever the log
  is not at the top, whatever moved it. Set `disabled` if there is nothing to do.
- `Segmented`: a choice between two to four options, as text or icons. Also for On
  and Off. Use `Segment::Named` if the text means nothing by itself.
- `RunButton`: Start and Stop. The only filled `ink` button of a screen; a dialog
  can have one of its own.
- `RollingText`: the large latency. Too lively for small text.

All icons live in [src/icons.rs](src/icons.rs). They are drawn with 1.5 pt
lines in a box of about 15 pt, with round ends and rounded corners: radius 2 for
boxes, about 3 for pages and trays. Draw lines through its helpers, as egui's
own have flat ends and sharp corners. An icon without a visible label needs a
tooltip.

An icon may move to say that something happened, never on a loop. The record
icon is an arrow into a tray while nothing is recorded, and a page that gets one new
line for each write to the file, so it rests when nothing is written. It gets a tick
when the pings are over and the file is complete; then there is nothing to click. The
plain folder opens a log, and the one with an arrow shows a file where it is. The copy icon turns into a tick for a moment. The waves of the live
icon spread once per reply, like the echo in the graph it goes back to.

**A new control must:**

1. Keep its springs in a struct owned by its parent, and take `palette` and
   `motion` in `show`.
2. Use `ui.interact` with a unique id, and return the click to the caller.
3. Use `Touch` for hover and press.
4. Call `focus_ring`, and work with Tab, Space and Enter.
5. Set `widget_info` with a role and a label, for screen readers and tests.
6. Keep its size when its label changes ("Copy" and "Copied").

## Dialogs and messages

- First try without: report problems next to their cause, confirm in place (the
  copy icon becomes a tick), and offer undo instead of asking "Are you sure?".
- Use a dialog only when the user must decide something before going on, or to
  gather settings that do not fit in the window.
- To pick a file, use the system's own dialog, on a thread of its own.

All others share one frame, [src/dialog.rs](src/dialog.rs), built on
`egui::Modal`. It holds one page at a time, such as the settings and About. Never
put a dialog on top of another: go to a page and back.

- **Frame:** like the log, with `raised`, hairline, radius 22, panel shadow and 20
  padding. 440 wide, or what a small window leaves with 20 at each side. If the
  window is too low it scrolls. The window behind is covered with `dim`.
- **Heading:** `strong` 17 in a line of 30, with a button to another page at the
  right. Text is `text` 13–14.
- **Rows of settings** are 52 high: the name in `strong` 14, a few words about it
  in `text` 12.5 `muted`, and the control at the right, 36 high.
- **Shortcuts** are a `TextButton` with the keys. Clicking it waits for new ones, and
  the words on the left say so. Esc ends only that.
- **Folders** are a `TextButton` "Change…", with the end of the path on the left and
  all of it in the tooltip. A cross goes back to the default.
- **Problems** take the place of those few words, in `lost`, so nothing moves. The
  border of the field gets the same colour. They show when the user leaves the
  field or tries to save, not while the first digits are typed.
- **Buttons** are 38 high at the bottom right, the main one last and filled `ink`.
  At the left there is room for one that is about the whole page, such as
  "Restore defaults". Do not grey out the main button: if something is wrong,
  using it goes to the field.
- Nothing changes until it is saved. Say when it takes effect.
- Destructive buttons are not red; name the action instead ("Clear log").

**Keyboard and focus:**

- The first field has the focus, with its contents selected.
- Tab stays in the dialog, and the shortcuts of the window are off.
- Enter saves from a field or if nothing has the focus. On a button it does what
  the button says.
- Esc goes back one page, and closes the first one without saving. A click beside
  the dialog closes it too, but not if that would lose changes.
- Afterwards the focus returns to where it was, or to the host field on the start
  screen.

**Motion:** it fades in and rises 12 with `SNAPPY`, and goes the same way. Another
page fades in while the height follows. It takes input at once, and what is on its
way out takes none.

## Words

- Plain and short, in sentence case. "Fastest", not "Min RTT".
- Buttons say what happens: "Stop", "Back to live".
- Errors say what went wrong and what to do: "Couldn’t find “x”. Check the
  spelling and your connection."
- Empty places say what will appear there: "Each ping shows up here".
- Use real typography: ’ “ ” … –, and a space before units ("7.4 ms").

## Checking your work

```bash
mkdir -p /tmp/shots
LAGTECTIVE_SHOTS=/tmp/shots cargo test -p lagtective-gui app::
```

Look at the images, in both themes and at the smallest size, and add a test that
shows any new screen. Still images say nothing about motion: ask the user to try
that in a `--release` build on Windows.

Update this file when a decision here changes.
