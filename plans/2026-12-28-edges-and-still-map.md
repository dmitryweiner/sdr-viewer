# The spectrum's edges, and a map that stands still

The user's asks (2026-12-28): on screen 1 the cursor at the edge goes on
to what is beyond it; the map does not change its scale by itself — that
is a mode of its own, on a key, off by default.

## Findings

- The cursor is a share of the view, stopped at 0 and 1; `[` `]` retune
  by half the view and put the cursor in the middle. A retune takes some
  100 ms until the new band's first frame, and a recording or the tuner's
  limit refuses it: a cursor moved at the key press would stand on a wrong
  frequency meanwhile, or for good.
- The map is fitted to the sources at every drawing until an arrow moves
  it, so an aircraft that flies changes the scale all the time. `v`
  fits it again at every opening.

## Decisions (the user's, 2026-12-28)

1. **At the edge, the next stretch whole**: the right edge becomes the
   left one, the cursor stays on its frequency and goes on from the other
   side. Not taken: half a view, as `[` `]`; the next tab. Zoomed in, the
   view first moves within the band received; the receiver is retuned only
   at the band's own edge.
2. **`F` turns the automatic scale on and off**, off by default; `c` stays
   "every source in sight, once"; the arrows and `+` `-` turn it off. Not
   taken: `c` itself as the switch.
3. **The map opens where it was left**, until the app ends; it is fitted
   once, the first time there is a source to show. Not taken: fitted once
   at every opening.
4. **On screen 8 every decoder has a map of its own**, its place and scale
   kept apart. Not taken: one map left where it is; fitted once at every
   change of the decoder.

Chosen by the agent, for the user to change:

- The press that reaches the edge stops there, the next one goes on, so a
  key held down goes on by itself.
- The view and the cursor move with the new band's first frame, not with
  the key: a refused retune leaves them where they were.
- A paused spectrum stops at the band's edge: its picture is of one band.
- The density (screen 4) goes on too: its view and cursor are the
  spectrum's.
- A map with our fix alone follows it; the first source fits it for good.
- Fitted once with an aircraft or a radiosonde among the sources, the map
  is at least 200 km across: one alone was fitted to 2 km and would leave
  it in seconds.
- `+` `-` are around the selected source, or us, until the arrows move the
  map, then around its middle, as before.
- The automatic scale is one switch for all of screen 8's maps; the pulse
  has its own.
- The map's bottom line tells `auto` while the mode is on, and how many
  sources are out of sight: a map that stands still can lose them.

## Steps

- [x] `SpectrumView::slide` and `enter`; `App` asks for the next band.
- [x] `MapView`: held, `F`, a `Spot` for each decoder.
- [x] The help, README, `AGENTS.md`, the plan's section 12.
