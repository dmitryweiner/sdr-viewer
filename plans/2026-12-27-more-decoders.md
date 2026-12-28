# More decoders

The user's ask (2026-12-27), after `v1.0.0`: ACARS, VDL Mode 2, HFDL,
NAVTEX, Weatherfax, DSC, radiosondes, and more of Mode S than ADS-B.

Status: agreed and built on 2026-12-28, not merged and not tried on the air
yet: PR #74 (screen 8 by the decoder), #75 (the radiosonde), #76 (ACARS),
and VDL Mode 2's, each on the one before.

## Decisions

The user's (2026-12-27):

1. **The air decides.** A signal heard on the air is built; one not heard
   goes to [BACKLOG.md](BACKLOG.md). *Changed by 5 for three of them.*

The user's (2026-12-28):

5. **The radiosonde, ACARS and VDL Mode 2 are built all the same**, heard
   or not: the night's recording of the radiosonde failed (the antenna was
   being changed), and a better antenna is coming to listen with.
6. **A message is kept with its decoder**, not the device's model alone:
   `rtl_433`'s models are the sensors' names.
7. **Screen 8 shows the current decoder's messages alone**: the rows, the
   feed and the map. So ACARS and VDL2 have rows and stops of their own.
8. `X` twice on screen 8 erases the current decoder's messages, what is on
   the screen, and leaves the others'.
9. The radiosonde is heard on one frequency, `--sonde FREQ`, 405.3M by
   default, as `--aprs` is; RS41 alone.

Chosen by the agent, for the user to change:

2. "Heard" is at least one message decoded from the user's receiver, by
   the ready-made decoder on its own, before any code of ours. Energy on
   the channel without a message is not enough.
3. What goes to the backlog says how long was listened, with what, and
   what would change the answer, so that nobody repeats it blind.
4. Ready-made decoders through the bridge, as AIS-catcher and direwolf
   are: the user's preference since AIS.
10. With no decoder running (none installed, `--no-rtl433`) screen 8 shows
    the band's decoder's messages all the same, and says why none comes.
11. A radiosonde's frame a second is kept every 10 s; its row is always the
    latest.
12. dumpvdl2's 105 kHz is made by a resampler in the bridge: the receiver's
    rate stays the user's.
13. VDL2's frames that say nothing of an aircraft but that the link is up
    are not shown.
14. None of the three on Windows, as redsea: no builds of them for it.

## Findings

What each would take, from the decoders' sources and documentation:

| Protocol | Where | Decoder | How it fits the bridge |
|---|---|---|---|
| Radiosonde (RS41) | 405.300 MHz | `rs41mod` of rs1729/RS (GPL-3.0) | IQ or FM sound on stdin, JSON on stdout, unbuffered; plain C, no libraries |
| ACARS | 131.525–131.850 MHz and others | acarsdec, the fork f00b4r0 v4.7 (GPL-2.0); TLeconte's is archived | IQ on stdin, U8 or S16, at a multiple of 12 kHz (2.4 MS/s is); many channels at once; JSON by file or UDP, flushed a message; wants cJSON, libacars optional |
| VDL Mode 2 | 136.650–136.975 MHz | dumpvdl2 2.7.0 (GPL-3.0) | IQ on stdin at a multiple of 105 kHz, which no whole decimation of 2.4 MS/s gives: a resampler, or `--rate 2.1M`; wants libacars and glib |
| DSC | 156.525 MHz | smittix/intercept's, Python with scipy | sound at 48 kHz on stdin, JSON; better our own: FSK 1200 baud, 1300 and 2100 Hz, on the FM we have |
| Mode S beyond ADS-B | 1090 MHz | ours, extended | DF 0, 4, 5, 11, 16, 20, 21: altitude and squawk of aircraft without ADS-B, no position; the address is laid over the checksum, so only aircraft heard before are told |
| HFDL | 2–22 MHz | dumphfdl 1.7.0 (GPL-3.0) | IQ on stdin; below the tuner's 24 MHz |
| NAVTEX | 518 kHz | fventuri/navtex, on fldigi's decoder | sound on stdin; below the tuner |
| Weatherfax | short wave | fldigi | a program with a window and a sound card, and a picture for a result; below the tuner |

- `radiosonde_auto_rx` is not a decoder to put behind the bridge: it runs
  the receiver itself and is made to send what it hears to SondeHub. The
  decoders in it are rs1729's.
- Below 24 MHz an R820T hears nothing without direct sampling. The driver
  has it (`set_direct_sampling`); whether the AIO V2 or the Mac's receiver
  has the input wired is not known. A short-wave antenna is needed too.
- acarsdec puts the machine's name into its JSON (`station_id`): give it
  `-i` of our own.

### The air

The Mac's receiver (R820T) with its antenna, 2026-12-27:

| What | Listened | Heard |
|---|---|---|
| ACARS, 11 channels, 130.025–131.850 MHz | 7 min at gain 40, 3 min at gain 30 (16:18–16:28) | no message; no burst on any of the channels in the 3 min recorded. The build reads its own test recording |
| ACARS again | 30 min at gain 30 (17:19–17:49) | no message |
| VDL Mode 2, 14 channels, 136.650–136.975 MHz | 20 min at gain 40 (16:29–16:49) | no message; the build reads the model burst of its own `test/` (proved on 2026-12-28) |
| DSC, channel 70 | 30 min at gain 40 (16:49–17:19) | no carrier: the FM noise at 8–20 kHz never fell more than 1.5 dB in 0.1 s; the moments louder at 1.2–2.2 kHz are clicks of interference, without the tones at 1300 and 2100 Hz. intercept's decoder over the recording: no message (it was not proved on a known good one) |
| Radiosonde, 405.300 MHz | — | the night of 2026-12-28 was not received (the antenna was being changed); again with the new antenna. SondeHub had an RS41-SGP of the station 40179 on that frequency in each of the last 11 flights, 00 and 12 UTC, last heard at 00:32–01:25 and 12:38–13:16; by its climb of 4.7 m/s to 27 km each began some two hours earlier |
| Mode S, 1090 MHz | 2 min on 2026-12-04 | no frame |
| HFDL, NAVTEX, Weatherfax | cannot be, below the tuner | — |

To repeat (built in `~/.local/src` on the Mac: `acarsdec`, `dumpvdl2`,
`RS/demod/mod`, with libacars in `prefix/`):

```
acarsdec --output oneline:file -g 30 -c 131.2 --rtlsdr 0 131.525 131.550 131.725 131.825 131.850
dumpvdl2 --rtlsdr 0 --gain 40 --centerfreq 136.8M 136.725M 136.775M 136.825M 136.875M 136.975M
rtl_sdr -f 405.25M -s 240000 -g 40 - | rs41mod --IQ 0.208333 --lpIQ --ecc2 --crc --ptu2 --json - 240000 8
```

## Verdicts

*After decision 5.*

| Protocol | Verdict |
|---|---|
| Radiosonde, ACARS, VDL Mode 2 | built; to be tried on the air with the new antenna |
| DSC | backlog: no transmission on the channel in 30 minutes |
| Mode S | backlog: nothing heard at 1090 MHz; an antenna for it first |
| HFDL, NAVTEX, Weatherfax | backlog: a receiver and an antenna for short wave first; Weatherfax also a screen for pictures |

## As built

- Proved without the air: `rs41mod`, and the app through it, on rs1729's
  recordings of real sondes of 2014 and 2015 (temperature too); acarsdec,
  and the app, on its own recording of real aircraft (5 of 7 messages); the
  generator's three by the real programs. dumpvdl2 corrects nothing in the
  generator's burst.
- A receiver more than some 5 kHz off is not followed at 405 MHz (at 8 kHz
  nothing is read): `--sonde` then names the frequency the spectrum shows.
  The error of the user's receivers is not known: look at it first.
- acarsdec reads a strong aircraft on several channels at once, the wrong
  one first: the loudest of the copies within 0.2 s is told.
- VDL2's ten channels, not all fourteen, at 420 kS/s: dumpvdl2 costs a
  thread a channel. On the Mac screen 8 took 53% of a core with it, 43% with
  ACARS, 42% with the sonde, 38% with `rtl_433`'s window (the generator,
  160×45, 12 s). The CM4 and the Atom were not on the network: not measured.

## To do with the new antenna

1. The sonde at 405.6 MHz during a flight (begun about 11:00 and 23:00 UTC),
   its frequency on the spectrum against 405.300; ACARS at 130.94 MHz and
   VDL2 at 137.1 MHz, an hour each.
2. A piece of each into `testdata/`.
3. The cost on the CM4, and whether its four cores keep up with VDL2.

## Steps

Each a branch and a pull request of its own, tests first:

1. **The decoder with the message, and screen 8 by the decoder**:
   `events.db` layout 6, `Message::decoder`; the rows, the feed, the map
   and `X` of the current decoder.
2. **The radiosonde**: `rs41mod`, `--sonde`.
3. **ACARS**: acarsdec.
4. **VDL Mode 2**: dumpvdl2, the resampler.

For each decoder: `hears`, the arguments, `parse` to a `Message`; its place
in `decoder_of`, `Frequencies`, `stops`, `missing`; a source in the
generator, so it can be tried without the air; `scripts/decoders.sh` at a
pinned commit and CI's job `decoders`; its cost; README and `AGENTS.md`.

Then the air, with the new antenna, and a piece of the real recording into
`testdata/`.
