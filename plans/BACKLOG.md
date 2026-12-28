# Backlog

What is not done, as of 2026-12-27, after `v1.0.0`: every phase of the
plan is done.
Gathered from the plan ([PLAN.md](PLAN.md): the ideas of section 6, the
phases of 8, the open questions of 13 and the known limits of 14),
`AGENTS.md` and `docs/hardware.md`. Nothing here is decided: what to
build, and how, is the user's to choose, and a decision goes into the
plan's section 12 as before. What the user decided against ("not
taken" in section 12) is not listed.

## Of phase 8's list, not built

The phase was closed at the user's word on 2026-12-27; these two are ideas
like the others.

- **Bookmarks and the frequency plan** (idea 5 of section 6; 5.1's
  bookmark labels; the `b` key of section 5). Labels on the spectrum —
  "PMR 3", "LPD 17", "Meshtastic" — so a known signal is told from an
  unknown one at once. The band table (`bands.rs`) names bands already,
  and the channels file has names; a user's own plan and bookmarks do
  not exist.
- **Occupancy by time of day** (idea 7). An "hour × channel" heat map
  over days and weeks, from `events.db`: transmission schedules become
  visible. The novelty detector's `heard` table (5 kHz cells, 10-minute
  buckets, a week) is close to what it needs.

## Windows, not done

- **RDS on Windows**: redsea has no build for it; MSYS2 may make one.
- **A signed program, or an installer**: SmartScreen asks once now.

## Ideas of section 6 not built

Built: 1 novelty, 2 alerts, 3 recording on an event, 4 the panorama,
10 listening; 9 in part (our position and the distances).

- **6. "What is this?" card**: for the selected signal its width, duty
  cycle, period, a guess at the modulation (carrier, AM, FM, OOK, FSK,
  LoRa chirp) and the decoders that match. With it the log's
  classifier label (5.5), which does not exist: nothing classifies.
- **8. "While you were away"**: on returning, N new events, M new
  frequencies, the busiest channels.
- **9. GPS tagging**: our coordinates in every event, export to CSV or
  GeoJSON — where a signal is stronger, moving with the device. Left
  "not now" on 2026-12-17.
- **11. Session replay**: a saved session played back, with seeking.
- **12. Comparison with a reference**: freeze the spectrum and see the
  difference (interference, "bugs").
- **13. Power management**: the AIO V2's modules switched from the app,
  the battery's charge on the status line. Needs `aiov2_ctl` on the
  device (not installed).

## Open questions (section 13)

- **The terminal's size**: the device's default font gives 79 × 20
  cells, below the 80 × 24 minimum. A smaller font by default, or a
  layout that works from 79 × 20?
- **Running in the background** (a daemon and a TUI client): not in the
  first version, by default. Today reception, the database and alerts
  live only while the interface runs.

## Screens, parts of the first plan not built

- The spectrum's average trace (5.1): not built, and not decided whether
  it is wanted — the bars are a 0.1 s average already.
- The log holds the 10 000 newest events; older ones are only in the
  database, and nothing pages through them.
- Saving an event's samples is by hand, and only while the 30 s ring
  holds them; an event nobody watched has no samples (recording by
  itself exists only through an alert's rule). The event's picture is
  not kept with it.
- The density's half-life (30 s) is fixed; nothing of the density, the
  panorama, the strip's occupancy or the periodicity is kept between
  runs — the strip and the periodicity know this run only, though the
  database has earlier runs' events.
- The channel strip: channels are edited in the file alone (no rename,
  hide or merge on the screen), rows only in the order of frequency,
  the columns in stream time with no o'clock.
- The periodicity: the envelope is on or off (a carrier whose level
  changes without going under the threshold has no period); a hopper's
  hop rate is not put together across channels; the cursor stands on the
  main peak only.
- The panorama: one gain over the whole range; nothing of a sweep goes
  to the database.

## Detector, novelty, alerts

- A signal that never ends is one open event forever: it is never
  judged new or usual, never learnt, and gives a recording no end but
  the limit.
- A signal that fades or grows by more than 40 dB without a pause
  becomes two events; a strong pure tone reads some 10 kHz wide (the
  window's skirts).
- An overload's splash: it makes channels all over the band, and teaches
  the novelty detector that the band is usual at that hour. Nothing
  tells splash from signals; `X` twice is the remedy for now.
- The receiver's spike is told by its place and width alone; the log
  still lists it as an event.
- The alerts' rules are read at the start only (a rule written into the
  file while the app runs holds from the next start); `!` makes a rule
  with no duration and the default level, asking nothing. A rule is
  held against an event's centre: a wide signal reaching into the band
  with its centre outside gives no alert. The status line names the
  latest rule alone, and alerts are not kept in the database.
- An alert's recording keeps the band of its first alert (a signal that
  drifts or grows goes partly out of it), has no length of its own, and
  at most 4 run at once.
- The log's time of day takes the UTC offset at the start: a change to
  or from summer time while the app runs is not followed (and at the
  change the novelty detector's ±1 h is at its edge for a week).

## Decoders and the mesh

- Own Rust decoders instead of the external tools (section 7.1 planned
  them after the bridge): only ADS-B is the app's own; AIS, APRS, POCSAG
  and RDS go through AIS-catcher, direwolf, multimon-ng and redsea. Low
  priority while the user prefers ready-made tools.
- Not heard on the air yet, checked on the generator and recordings
  only: ADS-B (the antenna at the user's place hears nothing at
  1090 MHz) and APRS (nothing at 144.800 MHz in 32 minutes).
- Not heard on the air, so not built (the user's rule, 2026-12-27; what
  was listened to, how to repeat it and how each would fit the bridge:
  [2026-12-27-more-decoders.md](2026-12-27-more-decoders.md)):
  - DSC (a decoder of our own, FSK 1200 baud): no transmission on channel
    70 in 30 minutes. Calls are rare: again for some hours, or with an
    antenna outdoors.
  - Mode S beyond ADS-B (our decoder, extended): nothing at 1090 MHz; an
    antenna for it first.
  - HFDL (dumphfdl), NAVTEX (fventuri/navtex), Weatherfax (fldigi):
    below the tuner's 24 MHz. First a receiver that hears short wave —
    whether the AIO V2 has direct sampling wired is not known — and an
    antenna for it; Weatherfax wants a screen for pictures too.
- **DMR, and other digital voice, to be heard** (put off by the user on
  2026-12-28): through dsd-neo, sound in on stdin and out on stdout, never
  tried here; its vocoder's patent keeps it out of our package. First a
  transmission on the air; an encrypted one is told, never played
  ([2026-12-28-listening-and-channels.md](2026-12-28-listening-and-channels.md)).
- Meshtastic way B (section 7.2): the SX1262 read directly, as a
  "sniffer" mode — every packet, other channels and undecrypted ones
  too. And channel keys for decryption set in the app's config (today
  they are the node's setting).
- Compressed texts (`TEXT_MESSAGE_COMPRESSED_APP`) are not read; a
  reaction shows its emoji without what it reacts to.

## Packaging and releases

- The receiver pulled out while the app receives: the status line tells
  the error and the reader ends; the app does not connect again when it
  is back (read from the code, not tried; nor is a laptop put to sleep).
- A Mac: an Intel build is not made nor tried; the binary has no Apple
  signature or notarization (a paid developer account), so a browser's
  download needs `xattr`; no Homebrew tap. A position without a GPS is
  not told (the user's word, 2026-12-27: `gpsd` alone).
- The `arm64` package not yet installed on the device (Debian 13): it
  adds `/usr/bin/sdr-viewer` and the udev rule there — ask first. Only Ubuntu 24.04's runners have
  installed it.
- No manual page (`--help` only); `lintian` has not been run;
  cargo-deb 3.8 writes an empty `Depends:` (apt takes it).
- Building on the device itself (section 10: "must work too") has not
  been tried: the device has no Rust.
- Not taken now (2026-12-17), the next steps if wanted: `armhf` and
  `i386` packages, an apt repository of our own (so `apt upgrade`
  finds a new version).

## The device

- Not set up: `aiov2_ctl`, the AIO V2's RTC (without a network the
  clock starts hours or days behind until NTP; the app puts its own
  times right by the GPS, the system's clock is not touched).
- Not known: why GPIO 23 is an input while USB works; whether the board
  wires the GPS module's PPS output to a GPIO; the GPS module's model.
- `~/sdr-viewer-check/` holds large recordings (`air-433-150s.cu8`,
  720 MB, the FM, VHF and 162 MHz ones) and the older builds
  (`sdr-viewer.before-*`): to be removed when no longer needed, at the
  user's word.
