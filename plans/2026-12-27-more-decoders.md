# More decoders

The user's ask (2026-12-27), after `v1.0.0`: ACARS, VDL Mode 2, HFDL,
NAVTEX, Weatherfax, DSC, radiosondes, and more of Mode S than ADS-B.

Status: the air is being listened to; nothing is built. Stopped at the
user's word on 2026-12-27, to go on at 00:55 with the radiosonde.

## Decisions

The user's (2026-12-27):

1. **The air decides.** A signal heard on the air is built; one not heard
   goes to [BACKLOG.md](BACKLOG.md).

Chosen by the agent, for the user to change:

2. "Heard" is at least one message decoded from the user's receiver, by
   the ready-made decoder on its own, before any code of ours. Energy on
   the channel without a message is not enough.
3. What goes to the backlog says how long was listened, with what, and
   what would change the answer, so that nobody repeats it blind.
4. Ready-made decoders through the bridge, as AIS-catcher and direwolf
   are: the user's preference since AIS.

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
| VDL Mode 2, 14 channels, 136.650–136.975 MHz | 20 min at gain 40 (16:29–16:49) | no message; this build of dumpvdl2 was not proved on a recording |
| DSC, channel 70 | 30 min at gain 40 (16:49–17:19) | no carrier: the FM noise at 8–20 kHz never fell more than 1.5 dB in 0.1 s; the moments louder at 1.2–2.2 kHz are clicks of interference, without the tones at 1300 and 2100 Hz. intercept's decoder over the recording: no message (it was not proved on a known good one) |
| Radiosonde, 405.300 MHz | — | *to do in the flight of the night of 2026-12-28, 00:55–03:10 local*. SondeHub had an RS41-SGP of the station 40179 on that frequency in each of the last 11 flights, 00 and 12 UTC, last heard at 00:32–01:25 and 12:38–13:16; by its climb of 4.7 m/s to 27 km each began some two hours earlier |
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

*Filled in when the listening ends.*

| Protocol | Verdict |
|---|---|
| Radiosonde | waits for a flight |
| ACARS, VDL Mode 2 | backlog: not heard in 40 and 20 minutes |
| DSC | backlog: no transmission on the channel in 30 minutes |
| Mode S | backlog: nothing heard at 1090 MHz; an antenna for it first |
| HFDL, NAVTEX, Weatherfax | backlog: a receiver and an antenna for short wave first; Weatherfax also a screen for pictures |

## Steps

1. Listen; fill in the two tables above; the unheard to the backlog.
2. For each one heard, the questions to the user (below), their answers
   into "Decisions", then a branch and a pull request of its own:
   - the decoder in `sdr-decode`: `hears`, the arguments, `parse` to a
     `Message`, tests first; its place in `decoder_of`, `Frequencies`,
     `stops`, `MISSING`;
   - a source in the generator, so it can be tried without the air, and a
     piece of the real recording in `testdata/`;
   - `scripts/decoders.sh` at a pinned commit, CI's job `decoders`;
   - its cost on the CM4 and on the Atom, README, `AGENTS.md`.

## Questions, asked when a signal is heard

Radiosonde:

- One frequency (`--sonde FREQ`, 405.3M by default, as `--aprs`), or the
  whole 400–406 MHz looked over for sondes as the FM band is for stations?
- RS41 alone, or other makes too (DFM, M10, M20, iMet: each a program of
  its own in the same repository)?
- A sonde sends a frame a second, some 7000 a flight. Proposed: a message
  kept every 10 s, the row always the latest.

ACARS and VDL Mode 2:

- One stop of the airband each, or both together at a time? They are 5 MHz
  apart: one receiver hears one of them.
- Aircraft told by registration (ACARS) and by address (ADS-B, VDL2):
  rows of their own, or one row an aircraft?

DSC:

- Our own decoder, or the Python one with scipy?
