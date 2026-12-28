# Screen 2: only the channels one can listen to

The users' ask (2026-12-28): screen 2 makes too many channels and people do
not know what to do with them. This is the third step of
[2026-12-28-listening-and-channels.md](2026-12-28-listening-and-channels.md)
(the first two, USB/LSB/CW and "Auto", are in `v1.1.0`), planned on its own.
**Nothing of it is built. To begin: ask the user the open questions below,
write the answers in as decisions, then the steps, each a branch from
`main` and a pull request.**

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

## Open: to ask the user first

1. **After a restart**: are the channels told in earlier runs shown at once,
   or only when heard and told again in this run? Proposed: at once, in the
   band received; the file keeps the modulation (`mode = "NFM"`), and the
   app writes that key into a table of its own making when it tells an old
   unnamed channel. That is one more way the app changes the file.
2. **Screen 3**: which channels does it walk through? Proposed: every
   channel of the band, the hidden ones too — its sense is sensors and
   remotes; a channel selected there that screen 2 hides is shown on screen
   2 while it is selected.
3. **`n` (only what is new)**: with the hidden ones or without? Proposed:
   with them, marked by their kind; an unknown signal that is new is what
   the novelty detector is for.
4. **The FM band**: the stations as rows, one each, or nothing (screen 8
   lists those with RDS by name)? Proposed: a row a station, found as the
   RDS tour finds them.
5. **What a listed channel's row tells**: the modulation as a word before
   the bar is certain. Is "how to hear it" wanted in the header too
   ("`l` listens")? Proposed: yes, that was the users' question.

## Proposed by the agent, for the user to change

- `a` shows the hidden channels and hides them again, as on the pulse; the
  header: `5 channels · 3 data, 63 not told (a)`.
- Always shown, in their band: a channel the user named, and one an alert
  watches — the user has chosen them. `hide = true` hides as before.
- A modulation once told stays; another takes its place after two judgements
  that agree. A carrier — a voice's pause — changes nothing.
- `l` tunes the receiver only when the band does not hold the channel whole;
  the mode told is where "Auto" starts, and it judges on.
- `X` twice lets go of the hidden ones too, and its question counts them.
- Without the ring (`--iq-buffer 0`) nothing can be told: the strip shows
  every channel of the band and says why.

## How it would be built

- **Judging, in the worker.** Once a second at most the reader takes the
  channels on for the last second (gaps up to 0.25 s) that are not told, or
  told more than some seconds ago, the strongest first, 4 at most; one cut
  of that second goes out with their frequencies (`Job::Judge`). The worker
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
  for the alerts (question 1).
- **Broadcast FM** (question 4): by the spectrum's stations, not by `tell`.

## Steps

- [ ] **1. Judging, seen before it hides anything**: `Job::Judge`, the kinds
      in `ChannelsView`, the word on the row, `--snapshot --screen 2` with
      it. Then listen on the air for a while and count what the 140 channels
      of 430–440 MHz are: the rest of the plan rests on it.
- [ ] **2. The list**: the band, the kinds, `a`, the header, the places given
      up, the file.
- [ ] **3. `l` on screen 2**, and screens 3 and `n` as the user decides.
- [ ] README ("The channel strip"), its screenshot
      (`scripts/screenshots.sh main`), the help, AGENTS.md, the plan's
      section 12.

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
  some 100 ppm off (446.006 MHz is seen at 445.961), not to be corrected.
- AM and a sideband from the air have not been judged yet.
