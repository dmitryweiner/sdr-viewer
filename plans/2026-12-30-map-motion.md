# A frequency in megahertz; the map tells where things go

The user's asks (2026-12-30): `f` on the spectrum takes megahertz without
an "M"; the map shows a source's speed and direction as a vector, its
altitude as a colour (red 0, green 10 km), and where what flies and sails
was before, with a key to turn that off; then the release v1.2.0.

## Findings

- The panorama's `f` takes bare numbers as megahertz already; the
  spectrum's and the density's (one handler) took them as hertz.
- Speed and direction are told by ADS-B (over the ground, or through the
  air), AIS, APRS and radiosondes. Meshtastic's positions have them too,
  not read until now: km/h and 1e-5 degrees, as the firmware's and the
  phone applications' sources say (the `.proto` does not).
- Nodes and APRS stations tell an altitude too, tens or hundreds of
  metres: by the scale they would all be red.
- Screen 8 is given the last day's messages at the start (100 000 at
  most), so trails need nothing new of the database.

## Decisions (the user's, 2026-12-30)

1. **The vector is the way ahead at the map's scale**: its end is where the
   source will be in 1 minute (an aircraft, a radiosonde) or in 10 (a ship,
   an APRS station, a node), never shorter than a dash, so the direction
   shows from far out too. Not taken: a length on the screen by the speed
   alone, whatever the scale.
2. **The altitude's colour is of what flies alone**, aircraft and
   radiosondes; the others keep theirs, and so does an aircraft that told no
   altitude. Not taken: everything that tells an altitude.
3. **Trails: the last hour of what flies, the last day of ships**, broken
   where the source was not heard for long; on by default, `t` turns them
   off and on. Not taken: a day of everything; the selected source's alone.
   (On 2026-12-21 tracks were not taken; this replaces that.)
4. **The release is v1.2.0**, after this is merged.

5. **The look, after the user saw the first one** (2026-12-30): what flies
   is a thick dot `●` in the colour of its altitude; the vector is light
   blue, one dot wide, with a triangle at its end that points where it goes
   (eight directions). Without a vector (no speed or direction told, or
   long ago) an aircraft stays `▲`, a radiosonde `○`. Not taken: a line two dots wide in the source's
   colour.
6. **The vector half as long** (2026-12-30, after the user saw it on the
   air: "too long"): 30 seconds ahead of what flies, 5 minutes of the
   others, in place of decision 1's 1 and 10.

Chosen by the agent, for the user to change:

- `k`, `M`, `G` are still taken after a number, as on the panorama.
- Slower than 1 km/h is standing: a ship at anchor has no vector. A source
  whose position is old (dimmed) has none either.
- Above 10 km the colour stays green. The scale of colours is at the bottom
  of the map while something there tells its altitude, where there is room.
- Ships and APRS stations keep their symbols, `◆` and `■`.
- Lines are Braille dots, a trail dimmer than its source, each piece of an
  aircraft's in the colour of its altitude there.
- A trail is broken by 5 minutes of silence of what flies, 30 of a ship.

## Steps

1. `parse_mhz`, the typed frequency's line.
2. Meshtastic's speed and direction; `Motion` and altitude of a marker.
3. Trails kept by screen 8's rows; `t`.
4. The lines, the colours, the scale of colours.
5. README, `AGENTS.md`; the version 1.2.0; `release.yml` by hand on the
   branch; the user's trial and the merge; the tag.
