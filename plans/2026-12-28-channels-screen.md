# Screen 2: only the channels one can listen to

The users' ask (2026-12-28): screen 2 makes too many channels and people do
not know what to do with them. This is the third step of
[2026-12-28-listening-and-channels.md](2026-12-28-listening-and-channels.md)
(the first two, USB/LSB/CW and "Auto", are in `v1.1.0`), planned on its own.
Begun the same day: every question is decided (below), the steps are each a
branch from `main` and a pull request.

## Decided by the user (2026-12-28)

1. **Shown are the channels that can be heard**: AM, NFM, WFM, USB, LSB, CW.
   Everything else is gathered as before, the header counts it and a key
   shows it. Not taken: everything whose modulation is known; data as one
   row a group.
2. **Only the band received now.** Not taken: every band of this run; the
   whole file.
3. **The channels without a name already in the file are not shown until
   their modulation is told**; the file is not cleaned, and a new channel is
   written to it only once told. Not taken: removing them once; showing them
   as before.
4. **`l` on screen 2 opens the spectrum, the cursor on the channel, and
   listens to it.** Not taken: listening on the spot; no key.

Digital voice counts as data until something here plays it (DMR is in the
backlog); a bare carrier counts as not told.

## Findings

What the user's Mac has (its `events.db`, 2026-12-27 and 28, and its
`channels.toml`), in cells of 10 kHz; "long" is an event of 0.9 s and more,
15 dB over the floor:

| Band | Channels made | Long | Long, over gaps of 0.25 s | 60 kHz and wider |
|---|---|---|---|---|
| FM broadcast | 724 | 55 | 55 | 11 |
| airband | 23 | 5 | 5 | 0 |
| VHF 138–174 | 252 | 28 | 31 | 1 |
| 430–440 | 258 | 140 | 141 | 47 |
| 1090 | 226 | 0 | 3 | 48 |
| the rest | 332 | 25 | 33 | 1 |

- **Only what is long can be told at all**: `sdr_dsp::modulation::tell`
  wants 0.9 s. That alone lets go of most rows. How many of the long ones
  can be heard is not known: these events have no samples. 140 at 430–440
  is still many; look at what they are first (step 1).
- **A hopper's bursts of 50 ms are never told**, so they are "not told",
  not "data": the header's two numbers are mostly the second.
- **The strip lists the whole file** (991 channels, none named), whatever is
  received (`ChannelsView::rows`, `crates/sdr-tui/src/channels.rs`).
- **An event is not a transmission.** A sideband has no carrier: its events
  are syllables, some 0.7 s each, and none alone is long enough. What is
  judged must be a channel that is on with gaps up to 0.25 s, as the
  squelch holds (`sdr_detect::squelch::HANG`).
- **`tell` looks at 12.5 kHz**: of a broadcast station it knows nothing. In
  87.5–108 MHz the detector also breaks stations into pieces (724 channels
  for some 20 stations). `sdr_decode::rds::stations` finds the stations of a
  spectrum already.
- **The samples are there**: the reader's IQ ring (30 s; `IqRing::copy`), and
  the worker takes cuts of it (`Cut`, `Job` in `crates/sdr-viewer/src/reader.rs`,
  `jobs.rs`). A second at 2.4 MS/s is 4.8 MB to copy: one cut a channel is
  too much, one for all the channels waiting is not.
- **At most 500 channels are made a run** (`MAX_MADE`,
  `crates/sdr-detect/src/channel.rs`). Rubbish that is never told would use
  them up, and a voice that comes later would have none.
- **A channel sits where its first event was**, a kilohertz or two off; the
  classifier tells the frequency too (a sideband's to some 60 Hz).
- **Other screens read the strip's channels**: the periodicity (screen 3) is
  of the one selected here, and lives on sensors and remotes, which are
  hidden now; the alerts' `!` and `R`; `n` and the novelty's marks; `X`.
- **The file is the user's**: the app appends to it and rewrites nothing but
  what `X` lets go (AGENTS.md, "Invariants"). The strip's `Change::Made`
  goes to the saver as soon as a channel is made.

## Decided by the user when it began (2026-12-28)

5. **After a restart the channels told in earlier runs are shown at once**,
   in the band received: the file keeps the modulation (`mode = "NFM"`), and
   the app writes that key into a table of its own making when it tells an
   old unnamed channel — one more way it changes the file. Not taken: only
   what is told again in this run.
6. **Screen 3 walks through every channel of the band**, the hidden ones
   too: its sense is sensors and remotes. A channel selected there that
   screen 2 hides is shown on screen 2 while it is selected. Not taken: only
   those with a period; only what screen 2 shows.
7. **`n` is with the hidden ones**, marked by their kind, and "N with new"
   counts them: an unknown signal that is new is what the novelty detector
   is for. Not taken: only what can be heard.
8. **The FM band: a row a station**, found by the spectrum as the RDS tour
   finds them; the pieces the detector breaks a station into are no rows.
   **The station's RDS name on its row once received**, for as long as the
   app runs; the file gets the frequency and `mode = "WFM"`, no name. Not
   taken: nothing in the FM band; the frequency alone.
9. **`X` twice lets go of this band's channels alone**, shown and hidden,
   and its question counts both: what is erased is what the screen tells of.
   Not taken: the whole file, as before.
10. **A hidden channel is always shown when a narrow alert rule watches
    it** (made with `!`, or written for it: `App::rules_at`'s narrow ones);
    a rule over a whole band shows none, or every row would be back. Not
    taken: any rule; none.
11. **The header says "`l` listens"**, the first to go on a narrow terminal.

Decided when step 3 began (2026-12-30):

12. **`l` on the channel listened to is silence, and screen 2 stays**; on
    another channel the sound goes there. Not taken: opening the spectrum
    with the sound going on.

## Proposed by the agent, for the user to change

- `a` shows the hidden channels and hides them again, as on the pulse; the
  header: `5 channels · 3 data, 63 not told (a)`.
- Always shown, in its band: a channel the user named. `hide = true` hides
  as before.
- A modulation once told stays; another takes its place after two judgements
  that agree. A carrier — a voice's pause — changes nothing. Since step 1:
  what can be heard is told by two that agree from the first (one second of
  data on the air passed for FM, and step 2 writes the mode to the file);
  data by one.
- `l` tunes the receiver only when the band does not hold the channel whole;
  the mode told is where "Auto" starts, and it judges on.
- Without the ring (`--iq-buffer 0`) nothing can be told: the strip shows
  every channel of the band and says why.

## How it would be built

- **Judging, in the worker.** Once a second at most the reader takes the
  channels on for the last second (gaps up to 0.25 s) that are not told, or
  told more than some seconds ago, the strongest first, 4 at most; one cut
  of that second goes out with their frequencies (`Job::Classify`). The worker
  narrows each (`Downconverter::to_rate`, 24 kS/s) and asks `tell`; the
  answers come back as an `Update`. Never while sweeping, nor across a
  retune (the ring is cleared). The reader waits for nothing: with an answer
  outstanding no new cut is made.
- **Which channels are on** is the interface's knowledge now
  (`ChannelsView`), the ring is the reader's. Either the interface asks
  (a `Command` with the frequencies, as for a picture) or the reader keeps
  its own account of the open events. The first is less code and keeps the
  channels in one place; note that commands go out in the same pass of the
  main loop since `v1.1.0` (`take_updates`).
- **`ChannelsView`**: each channel's kind (heard in a mode, data, not told);
  `rows` by band, kind and `a`; the selection stays a channel's number.
  `Change::Made` is sent when a channel is told, at the frequency told, not
  when it is made.
- **`Channels`**: a channel not told, silent and not selected gives its
  place to a new one when all are taken; its history goes with it. Its
  number then means another channel: the invariant "channel numbers never
  change in a run" is to be written anew.
- **The file** (`sdr_store::channels`): `mode` read and written; a mode set
  on a table of the app's own, byte for byte otherwise, as `set_record` does
  for the alerts (decision 5).
- **Broadcast FM** (decision 8): by the spectrum's stations, not by `tell`.

## Steps

- [x] **1. Judging, seen before it hides anything**: `Command::Classify`,
      the kinds in `ChannelsView`, the word on the row, `--snapshot --screen
      2` with it. What the air said is below.
- [x] **2. The list**: the band, the kinds, `a`, the header, the places given
      up, the file, `X` of this band, screen 3 and `n` (decisions 6, 7), the
      broadcast stations with their RDS names (decision 8).
- [x] **3. `l` on screen 2**, and "`l` listens" in the header (2026-12-30).
- [x] README ("The channel strip"), its screenshot
      (`scripts/screenshots.sh strip`), the help, AGENTS.md, the plan's
      section 12.

## What step 1 found on the air (2026-12-28, the Mac's antenna, gain 30)

- **430–440 MHz holds nothing to listen to**: in some 15 minutes over the
  band, 28 to 67 channels a run, 10 to 19 of them on for a second and more,
  and none a voice. The long ones are data: transmissions of 3 s that come
  back every 40 s or so on other channels (12 kBd, wider than 12.5 kHz: not
  told, which is right), sensors, bare carriers. The list of step 2 will be
  empty there until someone speaks, and that is the point: its empty screen
  must say so, and count what is hidden.
- **The first build told stations that were none**: AM at 124.800 and
  124.987 MHz (the computer's spurs, steady tones), FM at 446.400 (a weak
  carrier), AM on the receiver's own spike, one second of data as FM. Now a
  voice's sound must come and go (`sdr_dsp::modulation`; the table on speech
  is as it was, to the percent), a line within 5 Hz of the band's middle is
  nothing, and two judgements must agree. After that: none in 8 minutes.
- **A strong signal looks wide**: 33 kHz for ±4.5 at 50 dB over the floor.
  Its channel is found by where its power is (`classify::middle_of_power`).
- A synthetic band with speech as NFM (12, 20, 45 dB), AM (20, 40), USB,
  LSB, CW and a carrier: every one told right, their frequencies to 100 Hz.
- **The user's handheld was not told** (their trial of PR #84, on auto
  gain): the voice was found well, 445.962 MHz, 6 to 13 s, 60 dB over the
  floor, but went into a channel of 2.4 MHz made while the gain rose, with
  everything else in the band, and the mixture was told AM. Reproduced on a
  synthetic radio with such a gain and mended: the floor follows a rise of
  the whole band at once; no channel wider than 600 kHz, and one already in
  the file takes nothing and has no row; a step of the level is no AM.
- **An overloaded receiver's harmonics** (the user's guess, right: 446.514 is
  −3 times the voice's offset, 16 dB below it): while samples clip, only the
  band's strongest signal is judged. Their rows stay, not told, and step 2
  hides them.

## The user's radio, not in the list of step 2 (2026-12-28)

Their trial of PR #87: 445.962 MHz was received, 0.9 to 2.2 s at a time, and
had no row. A minute of it recorded with them, every second judged:

- A second with a word in it is told FM, always; two of the eight
  transmissions had none and are carriers, rightly.
- The seconds at a transmission's edges were told AM, noise beside the
  signal taken for the voice's coming and going: only the time the signal is
  on is judged now. And a power supply's spur was told USB twice, into the
  user's file: a sideband must come and go as a voice does (0.56 and more
  against 0.03).
- What was told came too late: two judgements, a second apart at the least,
  after 2, 4, 8 s when one was in vain, and the radio behind its harmonics.
  Now twice a second, the strongest first, six times before it waits; and
  **the first second told has a row at once, `NFM?`** — the agent's choice,
  for the user to change. The file still waits for the second.

## Chosen by the agent in step 2, for the user to change

- **The file gets only what can be listened to**: a channel told to carry
  data is not written; after a restart it is told again.
- A channel told moves to where it is heard and becomes as wide as its mode
  (NFM 12.5 kHz, else 10); of one already in the file only `mode` is
  written, its frequency and width stay as they are there.
- Two channels made of one voice's pieces are one row: the second is not
  told once the first is.
- A station has a row after three looks a second apart: at 31% of the samples
  clipped 103.9 MHz showed for a second.
- `--snapshot --screen 2` shows every channel of the band: no key can be
  pressed there.

## Chosen by the agent in step 3, for the user to change

- A channel the band does not hold whole is received a quarter of the band
  aside, not in the middle: the receiver's spike is there, and the other
  rows stay.
- While the panorama sweeps, `l` stops it: nothing is heard before.
- A channel of data, or not told, is listened to all the same, in the band's
  mode.

Checked through the app (`heard.py --speech`) on a synthetic band: AM 0.74,
USB 0.84, LSB 0.75, NFM 0.87, each selected on the strip and heard by `l`;
on the air a broadcast station across the band's edge.

## How to check it

- Tests first, as everywhere: the kinds and the rows in `channels.rs`, the
  cuts in `reader.rs`, the file in `sdr_store::channels`.
- `scripts/make-air.py` makes a band with speech in several modes at once;
  `--snapshot 160x45 --screen 2 --secs 12` prints the strip; then `l` there,
  and `scripts/heard.py --speech … --pause 0.05` tells whether it is heard.
- `testdata/lpd433.cu8` is too short to be told (0.16 s): the hopper's
  recording is on the uConsole, which is unavailable for now (AGENTS.md).
  So is the cost on the CM4: measure when it is back; on the Mac compare
  `smoke.py --keys 2` of two builds.
- On the air on the Mac with `--db`, `--channels`, `--alerts` of the check's
  own: the files in `~/.config/sdr-viewer` are the user's. Its receiver is
  some 100 ppm off (446.006 MHz is seen at 445.961); `--ppm 100.9` corrects it since 2026-12-30.
- AM and a sideband from the air have not been judged yet.
