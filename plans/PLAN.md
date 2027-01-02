# SDR Viewer — implementation plan

Status: **agreed**; decisions are in section 12. The open questions in
section 13 do not block the start.

## 1. Goal

A console (TUI) application in Rust for the uConsole with the HackerGadgets
AIO V2 board. The app does not just draw a spectrum: it **watches the air
itself** and shows the person what they would otherwise miss — when, where
and how often something was transmitted.

Main principle: every screen answers one specific question.

| The user's question | Screen |
|---|---|
| What is on the air right now? | Spectrum + waterfall |
| What happened while I wasn't looking? | Signal log, channel strip |
| Which frequencies are busy at all? | Spectral density, panorama (sweep) |
| Does this signal repeat? With what period? | Periodicity graph |
| Has something new appeared that wasn't there before? | Novelty detector, alerts |
| Is my mesh network alive? | Meshtastic pulse |
| What exactly is being sent? | Decoders |

## 2. Hardware and its limits

The facts below were collected from the ClockworkPi forum before the
device was at hand. Phase 0 checked them: `docs/hardware.md` says what is
really there, and holds where the two differ (the tuner is an R820T).
The LoRa row below was right after all: phase 0 saw only `spidev4.0`,
phase 5 found the radio on `spidev1.0` (`docs/hardware.md`, section 6).

| Module | What it is | How it is connected | Note |
|---|---|---|---|
| RTL-SDR | RTL2832U + R860/R820T2 tuner | USB | 8 bit, ~2.4 MHz of bandwidth at a time, ~24–1766 MHz |
| LoRa | SX1262 with TCXO | SPI (`spidev1.0`, IRQ 26, BUSY 24, RESET 25) | One owner: either `meshtasticd` or us |
| GPS | GNSS module | UART | Time and position |
| RTC | Battery-backed clock | I2C | Time without a network |

Three consequences that shape the architecture:

1. **Module power is off by default.** On the V2 the modules are switched on
   through GPIO (GPS — 27, LoRa — 16, SDR — 7, internal USB — 23; the stock
   tool is `hackergadgets/aiov2_ctl`). The app must check this at start-up
   and explain clearly what to do, and ideally switch them on itself.
   *As built:* on the user's device `sdr-hub-speed high` switches the SDR
   on before reception; the app itself only hints at power when it finds
   no receiver.
2. **The RTL-SDR sees only ~2.4 MHz at once.** "I was looking at the wrong
   frequency" is solved not by a wide view but by a sweep — retuning across
   a range. The price: during a sweep, short bursts elsewhere are lost.
   Hence two modes: "stay and listen" and "walk the range".
3. **Only one process can open the RTL-SDR.** External decoders (rtl_433
   and the like) cannot take the device in parallel — our app has to feed
   them the data.

The uConsole screen is 1280×720. With an 8×16 font that is about 160×45
cells; the interface is designed for that size, with 80×24 as the minimum.

## 3. Stack

| Task | Choice | Fallback |
|---|---|---|
| TUI | `ratatui` + `crossterm` | — |
| RTL-SDR access | `rtl-sdr-rs` (pure Rust, no C dependencies) — confirmed on the device with the R820T | FFI to `librtlsdr`; an `rtl_tcp` client |
| FFT | `rustfft` | — |
| Threads and channels | `std::thread` + `std::sync::mpsc` (as built; `crossbeam-channel` if a `select` is ever needed) | — |
| Meshtastic | `meshtasticd` TCP API (port 4403) + `prost` | Driving the SX1262 directly (see 7.2) |
| GPS | `gpsd` (JSON over TCP) | Reading NMEA from the UART directly |
| Storage | SQLite (`rusqlite`, bundled) | — |
| Configuration | TOML (`serde`) — not needed yet, nothing is configured outside the command line | — |
| IQ recording | SigMF (`.sigmf-data` + `.sigmf-meta`) | — |
| Logs | `tracing` to a file (stdout belongs to the UI) — not built yet | — |

No async runtime (tokio): there are few threads, and DSP is computation,
not I/O.

## 4. Architecture

```
 Source ──IQ──▶ DSP ──spectrum frames──▶ ┬─▶ Waterfall ring buffer ─────┐
 (rtl-sdr,                               ├─▶ Event detector ──▶ SQLite  │
  file,                                  ├─▶ Accumulators (density,     ├─▶ UI
  generator)                             │    channels, envelopes)      │
        │                                └─▶ Novelty detector ─▶ alerts ┘
        └──IQ──▶ Decoders (built-in / external processes) ──▶ messages ─▶ UI

 meshtasticd ──TCP──▶ Mesh client ──▶ nodes, packets ──▶ UI
 gpsd ──────────────▶ time, position ──▶ event stamps
```

Key decisions:

- **`Source` is a trait.** Three implementations from day one: RTL-SDR,
  IQ file playback, a synthetic generator. This lets us develop and test
  without hardware and debug the detectors reproducibly.
- **The unit of exchange is a spectrum frame** (a vector of powers in dB +
  a timestamp + the centre frequency). All analysers work on frames, not raw
  IQ. Raw IQ is needed only by decoders and recording.
- **The UI never blocks reception.** Channels are bounded; if drawing falls
  behind, frames are dropped for the screen, not for the analysis.
- **An IQ ring buffer** of N seconds — so that an event can save a recording
  "from the start", including the moment before the trigger.

Layout — a Cargo workspace:

```
crates/
  sdr-core/      Source, frame types, ring buffers
  sdr-dsp/       FFT, windows, averaging, autocorrelation
  sdr-detect/    noise floor, event detector, novelty, occupancy statistics
  sdr-decode/    decoders and the bridge to external processes
  sdr-rtl/       the RTL-SDR, in pure Rust (phase 2)
  sdr-mesh/      Meshtastic client
  sdr-gps/       gpsd's client, distances, the clock (phase 8)
  sdr-map/       the world map compiled in, its views (phase 8)
  sdr-store/     SQLite, SigMF
  sdr-tui/       screens and widgets
  sdr-viewer/    the binary, configuration, wiring everything together
```

## 5. Screens

Screens are switched with digits (F-keys are awkward on the uConsole
keyboard): 1 spectrum, 2 channel strip, 3 periodicity, 4 density, 5 log,
6 Meshtastic, 7 panorama, 8 decoders — the periodicity right after the
strip whose channel it reads (section 12); the subsections below keep the
plan's first numbering. Common keys: arrows / trackball — frequency
cursor, `+`/`-` — zoom, `g` — gain, `f` — enter a frequency, `b` —
bookmarks, `r` — record, `?` — help. The keys as built are listed in the
README.

### 5.1. Spectrum and waterfall (main)
- Spectrum: bars of `▁▂▃▄▅▆▇█`, with max-hold and average traces on top.
- Waterfall: half blocks `▀` with background and foreground colours — two
  "pixels" per cell vertically. Truecolor palette.
- Noise-floor line, bookmark labels, a cursor with frequency and level.

### 5.2. Channel strip
Name or frequency on the left, occupancy history on the right
`···▂██▃····▅█··`. All rows are aligned in time. Channels come from the
frequency plan (config) or are created automatically where the detector
finds activity. On the right: occupancy share and time since the last
activity.

### 5.3. Spectral density
Frequency across, level up, brightness — how often the signal reached that
level. A 2D histogram with decay over time. It shows rare short signals
well, which are invisible on an averaged spectrum.

### 5.4. Periodicity
Autocorrelation of the selected channel's envelope. Delay across; the cursor
jumps to the main peak and labels it ("2.04 s"). Drawn with Braille dots.

### 5.5. Signal log
One row per event: start time, centre frequency, duration, width, peak
above noise, classifier label. Sorting and filters. Selecting a row shows
the waterfall fragment from the ring buffer and a "save IQ" button.

### 5.6. Meshtastic pulse
One row per node, a tick on the timeline for every received packet. On the
right — time since the last packet and SNR. Packet card: type, RSSI and SNR
of the last hop, hop count (`hop_start − hop_limit`), relay.

As built (phase 5, the decisions in section 12): the node itself is the
first row, its own transmissions a tick in its colour and what it hands
the app alone a dim mark; the axis is the wall clock, with the times the
app listened; the card adds battery, airtime, position and the distance
to it; under the list a feed of texts (the selected node's alone while
one is selected); every packet is kept in `events.db`, and the pulse
starts with the last day of it; `X` twice erases every node.

### 5.7. Panorama (sweep)
An overview of a wide range (e.g. 430–440 MHz or 24–1700 MHz) accumulating
max-hold and occupancy. Enter on a segment — go there in "stay and listen"
mode.

As built (phase 6, the decisions in section 12): on top the max hold, a
row of how busy each frequency was, the passes as a waterfall; the sweep
a mode of its own (`s`), during which the detector and what follows it
stand still; the range by `f`, by `[` `]` through the band table, or
`--sweep`; a piece is some 135 ms on the user's RTL-SDR.

### 5.8. Decoders
A feed of decoded messages from all active decoders.

As built (phase 7, the decisions in section 12): like the pulse, a row
a device with its ticks on the wall clock, how long ago it was heard,
its count of the last day and its last message, short; under the rows
the latest messages, of the selected device alone while one is. The
first decoder is `rtl_433`, fed a 250 kHz window of the band (`d` moves
it); a car's tyres are one row. Tuned to their bands the screen hears
aircraft (ADS-B, the app's own decoder, at 1090 MHz), ships (AIS,
AIS-catcher, at 162 MHz), APRS (direwolf, at 144.800 MHz), pagers
(POCSAG, multimon-ng, at 166.350 MHz or `--pocsag`) and the FM
broadcast stations' RDS (redsea, the band's stations in turn, a row a
transmitter by its frequency: its name, programme type and RadioText).
`X` twice erases every device and, with a database, the decoders'
messages.

## 6. More ideas ("what else would help")

Ordered by value for the effort.

1. **Novelty detector.** The app learns the "usual" picture (background by
   frequency and time of day) and highlights what was not there before.
   This is the direct answer to the original problem.
2. **Alerts.** Rules like "a signal in 433.9–434.0 longer than 1 s and above
   20 dB" → blinking status line, sound, IQ recording.
3. **Recording on event.** Automatically save IQ with the pre-history from
   the ring buffer. The recording can be examined at leisure later.
4. **Sweep with memory** (screen 5.7).
5. **Frequency plan and bookmarks.** Labels on the spectrum: "PMR 3",
   "LPD 17", "airband", "Meshtastic". An unknown signal stands out from a
   known one at once.
6. **"What is this?" card.** For the selected signal: width, duty cycle,
   period, a guess at the modulation (continuous carrier / AM / FM / OOK /
   FSK / LoRa chirp) and a list of matching decoders.
7. **Occupancy by time of day.** An "hour × channel" heat map over days and
   weeks — transmission schedules become visible.
8. **"While you were away" summary.** On returning to the device: N new
   events, M new frequencies, the most active channels.
9. **GPS tagging.** Coordinates in every event; export to CSV/GeoJSON. Lets
   you see where a signal is stronger while moving with the device.
10. **Listening.** AM/NFM/WFM demodulation to the speaker or headphones.
11. **Session replay.** Playing back a saved session with seeking.
12. **Comparison with a reference.** Freeze the spectrum and see the
    difference — handy for hunting interference and "bugs".
13. **Power management.** Switching the AIO V2 modules on from the app,
    battery charge in the status line (reception drains the battery
    noticeably).

## 7. Decoding and decryption

These are two different steps: **demodulation and decoding** (from the
radio signal to bytes) and **decryption** (from encrypted bytes to
meaning). Most interesting signals in this range are not encrypted at all.

### 7.1. What an RTL-SDR can really receive

| Signal | Frequency | Encryption | Approach |
|---|---|---|---|
| ISM sensors (weather, TPMS, remotes) | 433 / 868 MHz | none | external `rtl_433` |
| ADS-B (aircraft) | 1090 MHz | none | own decoder or `dump1090` |
| AIS (ships) | 162 MHz | none | own decoder; built: AIS-catcher |
| APRS / AX.25 | 144.8 MHz | none | own decoder (AFSK 1200); built: direwolf |
| POCSAG (pagers) | various; 166.350 MHz in Haifa | none | own decoder; built: multimon-ng |
| FM RDS | 88–108 MHz | none | own decoder; built: redsea |
| LoRa / Meshtastic | 433 / 868 MHz | AES-CTR | see 7.2 |

Proposed order: first a **bridge to external decoders** — the app feeds
them IQ over stdin and reads JSON (a standard mode of `rtl_433`, which knows
hundreds of protocols). Then own Rust decoders for the most useful
protocols.

### 7.2. Meshtastic

How the encryption works:

- The packet header (16 bytes: destination, sender, id, flags, channel
  hash, relay) **is sent in the clear**. So the "pulse" works for any nodes
  in range, even with unknown keys.
- Channel payloads are encrypted with AES-CTR (128 or 256 bit) using the
  channel key. The nonce is built from the packet id and the sender number.
- The default channel (`LongFast`) uses a **publicly known key** — anyone
  can read its traffic.
- Direct messages in recent firmware are encrypted with public keys
  (Curve25519). Other people's direct messages cannot be read.

Two ways to get packets:

| | A. Through `meshtasticd` | B. Directly from the SX1262 |
|---|---|---|
| How | TCP API, protobuf | own SPI driver, receiving every frame |
| Pros | simple, the node stays a member of the network, a node database exists | we see every packet, including other channels and undecrypted ones |
| Cons | we see only what the daemon hands out | the node stops being a member of the network; a lot of work |

Recommendation: **A in the first version**, B later as a separate "sniffer"
mode. Channel keys for decryption are set by the user in the config.

A third way — software LoRa reception on the RTL-SDR — is possible (the
125–250 kHz bandwidth fits), but laborious and less sensitive than the
SX1262. Not in the plan.

### 7.3. Boundaries

The app decrypts only what the user has provided a key for, and traffic
with publicly known keys. Key guessing and bypassing encryption are not
planned. The rules on receiving and disclosing other people's messages
differ by country — that is the user's responsibility.

## 8. Phases

Every phase ends with a working program.

| # | Phase | Result |
|---|---|---|
| 0 | Hardware check | A note: which uConsole module, which tuner, does `rtl-sdr-rs` work, how power is switched on, colours and fonts in the terminal |
| 1 | Skeleton | Workspace, CI, `Source` (generator + file), an empty TUI with tabs |
| 2 | Spectrum and waterfall | Screen 5.1 on synthetic data and files, then on the RTL-SDR |
| 3 | Detector and log | Noise floor, events, SQLite, screen 5.5 with a waterfall fragment |
| 4 | Accumulators | Channel strip, density, periodicity (5.2–5.4) |
| 5 | Meshtastic | `meshtasticd` client, screen 5.6 |
| 6 | Sweep and novelty | Panorama 5.7, novelty detector, alerts, recording on event |
| 7 | Decoders | Bridge to `rtl_433`, screen 5.8, then own decoders |
| 8 | Polish | GPS, bookmarks, sound, occupancy by time of day, `.deb` package |

The first useful version comes after phase 3.

## 9. Testing

- **DSP and detectors** — unit tests on synthetic data with a known answer
  (a tone at a given frequency, bursts with a given period).
- **Regressions** — a set of short IQ recordings of real signals in the
  repository (or Git LFS) on which the detector must find known events.
- **TUI** — render snapshots through `ratatui::TestBackend` + `insta`.
- **Decoders** — reference recordings with known contents.
- **On the device** — a manual checklist for every phase and a CPU load
  measurement.

## 10. Build and delivery

- CI (GitHub Actions): `fmt`, `clippy`, tests; tests and a release build
  for `aarch64-unknown-linux-musl` on a native arm64 runner (no `cross`
  needed). Building on the device itself must work too.
- Release artefact: a statically linked (musl) binary, so it runs on any
  uConsole image whatever its glibc; and a `.deb` of it for amd64 and
  arm64 with a udev rule for the RTL-SDR and a blacklist for the
  `dvb_usb_rtl28xxu` kernel module (without it the kernel grabs the
  device) — built by CI on every run, a GitHub release of both on a tag
  (section 12, "The `.deb`").

## 11. Risks

| Risk | What we do |
|---|---|
| `rtl-sdr-rs` does not get on with the R860 tuner | Check in phase 0; fallback — `librtlsdr` |
| CM4 performance at 2.4 MS/s | Configurable FFT size and frame rate; measure in phase 0 |
| The SX1262 cannot be shared with `meshtasticd` | Work through the daemon in the first version |
| 8-bit ADC: weak signals next to strong ones get lost | Manual gain, overload indicator |
| False detector triggers | Adaptive threshold, hysteresis, minimum duration; tuning on recordings |
| Growth of the database and IQ recordings | Limits and automatic clean-up |

## 12. Decisions

| Question | Decision |
|---|---|
| Compute module | CM4, 8 GB RAM (measured, `docs/hardware.md`); build target `aarch64-unknown-linux-musl` |
| Where it runs | A terminal emulator: truecolor and any Unicode characters; no mode for the bare Linux console |
| Region | Israel (see below) |
| External decoders | Allowed; the `rtl_433` bridge is an optional feature |
| ADS-B (phase 7) | The user's decisions (2026-12-04): the first own decoder, ADS-B (Mode S extended squitter, 1090 MHz), shows aircraft on screen 8 as `rtl_433`'s devices are shown: a row an aircraft (its ICAO address, its callsign when told), the ticks of its messages, its last altitude, speed and heading as the values, the feed under the rows. It works by the frequency: while the receiver is tuned to 1090 MHz (`f`, `--center 1090M`) the decoder hears the whole band and `rtl_433` is silent; tuned back, `rtl_433` hears its window again. No distance yet — our position comes with GPS in phase 8 — only what an aircraft tells of itself (altitude, speed, heading, its position). Kept as `rtl_433`'s messages are: every message in `decoded` of `events.db` for 7 days, the screen starting with the last day. Not taken: a screen of its own like dump1090's, or both (rows and a card); a mode of its own (a key or `--adsb` retuning to 1090 MHz and back); the position from the Meshtastic node or from a file; a row an aircraft a session instead of every message, or this run alone. To be built after the messages in `events.db` (PR #49) and the log's mark (PR #50) are merged. On the air first (2026-12-04): 60 s at 1090 MHz with gain 40 dB, then 60 s with 49.6, recorded on the device: no frame in either, by a prototype that read every synthetic frame — the antenna there is not for 1090 MHz, or the walls hide the sky. The user's word: build it all the same, checked on synthetic frames and the generator's aircraft. As built (2026-12-04): the app's own decoder of extended squitters (DF 17, 18; CRC-24): the preamble looked for in powers at 2.4 MS/s, a frame read in magnitudes at fractions of a sample, the noise the median power of every 16th sample of a piece; the callsign, the barometric altitude, the velocity over the ground or through the air, the position from an even and an odd half within 10 s (CPR). Each frame that says something is a message of model "ADS-B" and the aircraft's address, its JSON as `rtl_433`'s, so kept and read alike. On by the band: centred on 1090 MHz within a tenth of the rate (2 MS/s at least), the bridge decodes ADS-B in its own thread and ends `rtl_433`; it runs with `--no-rtl433` too. A device's row says what its messages told, each field as last told. The generator has an aircraft (738DE0, DEMO1) at 1090 MHz. On the CM4 the decoder takes 7.3 ns a sample, 1.7% of a core at full clock |
| Tyres as cars (phase 7) | The user's decisions (2026-12-04), after a morning at `--center 434.2M` on the air showed 102 "devices" of 119 messages on screen 8: a car's tyres' sensors are one row, and one transmission read by two of `rtl_433`'s decoders is one message, the first. A car on the air: four or five sensors of one model, their ids close (Hyundai-VDO 413468be, …e2, …da, …c0), heard within a minute as it passes; and a sensor is read as Abarth-124Spider and Renault-0435R at once (bc0263cd, bc0263). As built (2026-12-04): a TPMS sensor joins a row of its model heard within 60 s whose sensors' ids are its own but for the last three digits, and stays with that row; the row's id is what its sensors share, a dot a digit after ("413468··"), "×4" before its values, its feed every tyre's message with the tyre's id. A sensor of an id unlike its car's (a tyre changed) is a row of its own. A message of another model within 5 ms and 5 kHz of the last one let through is that transmission read again, and let go (aircraft's frames of one model at once stay two). Not taken: a row a sensor with a car's sensors side by side under a bracket; every sensor as it is, no guessing of cars; both readings of a transmission shown |
| APRS (phase 7) | The user's decisions (2026-12-04), after AIS worked live: the next decoder is APRS (AX.25 packets at 1200 baud, AFSK, on 144.800 MHz — IARU region 1, Israel's frequency), decoded by direwolf, a decoder ready made, through the bridge as AIS-catcher is (the app narrows the band and demodulates FM; direwolf decodes the sound). Installed at their word: `apt install direwolf` on the device, Homebrew's direwolf 1.8.1 on the Mac (the user's word that day: anything needed may be installed on the Mac). It is as AIS is: a row a station (its callsign and SSID) with the ticks of its packets, its last position, symbol, speed and course, comment; the feed of packets under the rows, with their path; kept in `decoded` of `events.db`. On by itself while 144.800 MHz is in the band (`--center 144.8M`, `f 144.8M`); elsewhere `rtl_433`. The air at 144.800 MHz is looked at first, two minutes with the receiver on the device, before any code. Not taken: an own decoder (AFSK, AX.25, APRS); a feed of packets alone, without rows; a key to turn it on at the cursor; building first and trying it on the generator. The air first (2026-12-04): two minutes recorded at 144.800 MHz (gain 40 dB) held no packet — recorded centred on the channel, so on the receiver's spike, but beside the spike the channel was as quiet; the antenna hears the band (Haifa's R-12A repeater, 145.300 MHz, in the same minutes). Then, at the user's word, listening and building at once: 30 minutes of `rtl_fm` (which tunes beside the channel) into direwolf on the device brought no packet either — no APRS station or digipeater was found on the Internet for Haifa. So it is checked on the generator, as ADS-B is, until a station is in reach. As built (2026-12-04): on by the band — 144.800 MHz in it at a multiple of 24 kS/s — the bridge narrows the channel to 24 kS/s (`Downconverter::exactly`, 100 times at 2.4 MS/s), takes the receiver's offset out (followed over a second), demodulates FM (±6 kHz full scale) and writes the sound to direwolf's standard input: unlike AIS-catcher, direwolf is live in a pipe, a packet coming as its sound ends. Its configuration — sound from stdin and none out, its AGW and KISS ports off, its log on its standard output (`LOGFILE /dev/stdout`) — is a file of the session's own in the temp directory, removed when direwolf ends; direwolf is started there, as it keeps 99 characters of a configuration's name. A packet comes as its monitored line (source, path, the information as sent) and its log's CSV line (position, speed in knots, course, altitude in metres, comment, the station's software, the station heard if it was relayed); the two make one message, by the station's callsign or an object's name, of when it came. A row a station: speed in km/h, course, altitude, comment, the position; the path and the software in the feed. The generator got an APRS station (`N0CALL-9` at 144.8 MHz, every 10 s from 2.5 s): one packet's sound from direwolf's `gen_packets`, as an FM carrier. On the CM4 with the generator at 144.8 MHz, screen 8 costs 42–43% of a core against 48–50% when `rtl_433`'s window ran there; direwolf alone 2.5% |
| RDS and the pagers (phase 7) | The user's decisions (2026-12-04), after #55: RDS and POCSAG both, in parallel — RDS built while the air is searched for pagers with the panorama on the device; RDS hears every station of the band in turn (not one in a window moved by `d`, nor all at once, some 8% of a CM4 core a station). Ready-made decoders, as before: redsea for RDS (in neither Debian nor Homebrew: built from source on both), multimon-ng for POCSAG (Debian's 1.3.1 on the device). Chosen by the agent, for the user to change: a row a transmitter — its frequency the channel, its PI the id (REKA sends one PI from 100.3 and 101.3 MHz with different names), named on the screen by its frequency — with its name, programme type and RadioText; one message a visit, told and kept when it says something new or a minute after the station's last (a message a visit would be some 30 000 rows a day); a visit ends with the name and the text read, after 3 s with the name and no text begun, after 4 s with nothing read (a weak station's first group came within 2.5 s five times of six, within 4 s always), at 12 s at the latest (a RadioText came once at 9.5 s); a name or a text not whole is told as far as it came. The air first (2026-12-04): the panorama of 87.5–108 MHz showed some 30 stations; three bands of 20 s at gain 0.9 dB (at 15 a third of the samples were at full scale) read RDS from eleven of them through redsea at its own 171 kS/s (at 240 kS/s it read a quarter as much): Kan's (REKA, MORESHET, GIMEL, MAKAN, the classical station at 98.5) with their names, GIMEL with the song playing as its RadioText, A-SHAMS, A-Nas and 106.4 FM with theirs. After redsea's first group (0.4 s) a name came within 1.8 s, a RadioText within 7.5. As built (2026-12-04): on by the band — its centre in 87.5–108 MHz — the bridge looks at the band's spectrum (64 FFTs of 2048, 55 ms), finds the stations (the mean power within 50 kHz of each point of a 50 kHz raster, 6 dB over the band's median, the strongest within 100 kHz: an FM station's power is its carrier's whatever it plays — the median missed the quiet classical station), and hears each in turn: narrowed to 171.4 kS/s, FM-demodulated, the MPX written to a redsea of its own, which writes each group at once in a pipe. The generator got two stations (`SDR DEMO` at 99.6 MHz with a RadioText, `SDR NEWS` at 100.4 without): an RDS encoder of its own, its bits read back by `redsea -i bits`. The 20 s at 101 MHz through the app read five stations. The pagers: the panorama of 138–175 and 400–470 MHz (120 s of samples each, gain 40) showed many transmitters on now and then; five bands of 90 s were recorded around the strongest of them, and `scripts/find-pagers.py` handed every channel that came up (49) to multimon-ng: one pager, POCSAG at 1200 baud on 166.350 MHz, an alphanumeric page of 46 characters to address 2000043 in the 90 s (read in five channels around it, as strong as it is); a single decode at 460.5 MHz was noise. On the CM4 RDS costs less than `rtl_433`'s window it replaces in the FM band: screen 8 39–40% of a core against 42–44, redsea itself 5.5% |
| POCSAG (phase 7) | The user's decisions (2026-12-06), after the search found the pager at 166.350 MHz: first a longer listen there — 30 minutes of `rtl_fm` into multimon-ng on the device (`listen-aprs.sh --pocsag`), how much traffic and which addresses — before any code; then multimon-ng through the bridge as APRS is, on by the band: while 166.350 MHz is in it (a flag to hear another frequency); its texts shown on screen 8 and kept in `decoded` of `events.db` for 7 days, as every decoder's are (pages are people's messages, unlike ships' and aircraft's: the plan's 7.3, the user's responsibility). Not taken: building at once; putting POCSAG off; a window moved by `d`; every channel that comes up (a decoder a channel, costly on the CM4); texts shown and not kept; addresses and counts alone. No real page goes into the repository: its tests are the generator's. The listen (2026-12-06, 30 minutes at gain 30): 21 pages, all at 1200 baud, to some seven addresses — one, 2000043, every 3 minutes, 18 characters — and 232 lines of "addresses" 0–7 with nothing: codewords of zeros. As built (2026-12-06): on while the pager's channel is in the band (166.350 MHz, `--pocsag FREQ` another) at a multiple of 24 kS/s; the bridge narrows it to 24 kS/s, demodulates FM, lets the channel's offset go over 0.1 s (multimon-ng tells bits by the sound's sign), resamples to multimon-ng's 22 050 S/s and writes it to its standard input; every rate is listened for. A row an address: the page's text, or a tone; a page is of when it came; addresses under 8 are left out. The generator got a pager (`1234567` every 10 s from 1.5 s), from a POCSAG encoder of its own. Chosen by the agent, for the user to change: tone pages kept, the empty "addresses" left out by the address, not by multimon-ng's `-e`, which would hide tones too. On the device: the generator's page through Debian's multimon-ng 1.3.1 (which does not find the polarity by itself), the recorded page through the app, and live with the receiver a page in 180 s. On the CM4 screen 8 costs 44–48% of a core against 54–55% when `rtl_433`'s window ran there; multimon-ng itself 2.6% |
| Sound (phase 8) | The user's decisions (2026-12-06), after #58 and #59: phase 8 begins with sound — listening to AM, narrow FM and broadcast FM on the headphones or the speaker. What is heard is the spectrum's cursor: `l` on the spectrum (and on the density, which shares its view) listens at the cursor's frequency, putting the cursor in the middle of the view when there is none; the sound follows the cursor as it moves, the channel listened to is marked on the spectrum, and `l` again is silence. The modulation is the band's — broadcast FM in 87.5–108 MHz, AM in the airband 118–137 MHz, narrow FM elsewhere — and a key steps it NFM → AM → WFM. The squelch is the detector's: sound while a bin of the channel is above the detector's threshold (its floor + 8 dB, the line on the spectrum), silence otherwise, nothing to set; broadcast FM has none. The volume is the system's: the app's sound is levelled (AM with an AGC) and the device's mixer sets how loud. Not taken: `l` on the strip and the log too, for the selected channel or event; `--listen FREQ` alone, without keys; narrow FM always, the key alone choosing; the squelch's level set by keys, or none; the volume by keys in the app. As built (2026-12-06, PR #60): the channel listened to is a frequency, set by the cursor's keys and by every tune — the cursor goes to the middle — so the sound goes where `Enter` on the strip, the log or the panorama tunes; before the first frame `l` takes the band the source was tuned to. The squelch is the detector's bin by bin: a bin of the channel over the threshold that is neither the splash of a stronger signal of the frame (the rule events are found by; a splash joined to its signal is one run of bins) nor within a thousandth of the rate of the centre (the spike), and 250 ms after. NFM and AM are narrowed to 24 kS/s (±10 kHz heard, a channel a few kHz off the cursor whole), WFM to 200 kS/s, de-emphasised 50 µs and narrowed again to 40 kS/s; all to 48 kHz 16-bit sound, mono, a full deviation (5 kHz, 75 kHz) or AM's full depth 0.7 of full scale. The sound goes to `aplay`, or sox's `play` (a Mac). The key that steps the mode is `M`. |
| GPS on the device (phase 8) | The user's decisions (2026-12-06), after #60: GPS next; the device set up at their word — the kernel's console taken off `ttyS0` (the module's UART), `gpsd` reading it; the module powered only while needed, by a script like `lora.sh` (`gps.sh on\|off\|status`), not at boot. Not taken: powered from boot (`gpio=27=op,dh` in `config.txt`), which keeps a fix warm at the battery's cost. As found: NMEA at 9600 baud, GPS, GLONASS and QZSS; `gpsd` read-only (`-b`), since switched to u-blox's binary protocol the module told no satellites (`docs/hardware.md`, section 7). A 3D fix indoors in about four minutes; PPS on GPIO 6, not used yet. The app's part is still to be decided |
| GPS in the app (phase 8) | The user's decisions (2026-12-17), after the device's GPS worked ("works great, sees the satellites"): the app's GPS gives our position and the distances to whatever tells its own, and the time without a network; the events' coordinates (section 6, idea 9) not now. The app connects to `gpsd` by itself, always (`localhost:2947`; `--gps ADDR` another, `--no-gps` none), and goes on without it: the module is powered by `gps.sh`, as the user chose. The clock is mended in the app alone: it holds the session's start against the GPS's time and corrects its own times; the system's clock is not touched (not taken: chrony from `gpsd`, with or without PPS). Chosen by the agent, for the user to change: the status line tells `GPS 3D·7` (the fix and the satellites used) once `gpsd` has reported, `GPS no fix` without one, `GPS silent` when its reports stop; the mesh card's distance is from our fix when there is one, else from the node's own position as before; screen 8 tells the distance to an aircraft, a ship or an APRS station right after its name, as the row cuts its end short at 160 columns. Two pull requests: the position and the distances first, the time after (PR #62, merged, and #63). The time as built (2026-12-17), chosen by the agent for the user to change: once a session, by its first fix — a fix's time only, as a receiver may tell a time of its own before one — and only more than 10 s off, past `gpsd`'s lag (under a second) and a leap second's error; the session's start is put right (one row; the events, messages and the novelty detector's cells are worked out from it), its rows kept before are moved with it, and so are the novelty detector's clock and this run's listening, the saved samples' and the recordings' names, the log's and screen 8's times; the status line tells it. The Meshtastic pulse keeps the node's times: a node on this machine runs on its clock. What the novelty detector judged and learnt in the first moments before it stays as it was |
| The `.deb` (phase 8) | The user's decisions (2026-12-17), after #63: packages for amd64 and arm64 (not armhf or i386: no native runners, tests only under qemu, and whether a 32-bit Pi keeps up with 2.4 MS/s is unknown), built by GitHub Actions; every run's packages are its artifacts, and a tag `vX.Y.Z` makes a GitHub release with both (not an apt repository of our own: it needs a signing key and more work). What the app runs when it is there is recommended — apt installs it with the app: `rtl-433`, `direwolf`, `multimon-ng`, `alsa-utils` (or `sox`); what Debian has not, or what is a service, suggested: `gpsd`, `redsea`, `ais-catcher`, `meshtasticd`. Chosen by the agent, for the user to change: cargo-deb makes the package from the crate's metadata (a ready-made tool; no `debian/` source package); the static binary, so no Depends; a udev rule for the 42 RTL2832U ids the driver knows (`plugdev`, `0660`, and `ID_SOFTWARE_RADIO` for systemd's uaccess) and `blacklist dvb_usb_rtl28xxu`, both in `/usr/lib` so a file of the same name in `/etc` overrides them; no maintainer scripts (udev reads a new rule by itself; the blacklist takes effect at the next boot, or with `modprobe -r`, which the package does not run for the user). The version: the crate's on its tag, else the crate's `~git<commit time>.<commit>` — below the release it leads to, so after a release the crate's version is raised. CI installs each package on its runner with what it recommends from Ubuntu's archive and decodes the generator's remote with the installed app (PR #64) |
| Screen 8's stops, the map, long messages (phase 8) | The user's asks (2026-12-21), after `v0.1.0`, and their decisions that day. **Stops:** `[` and `]` on screen 8 tune to the decoders' bands, one stop a decoder, in order of frequency and round: RDS (100 MHz), APRS (`--aprs`), AIS (162 MHz), POCSAG (`--pocsag`), `rtl_433` (`--rtl433`), ADS-B (1090 MHz); `[` the nearest stop below the band's centre, `]` above, whatever the band is now; the decoder follows the band as before. Not taken: `rtl_433` at 868.3 and 915 MHz too; the FM band in steps. Chosen by the agent, for the user to change: APRS, POCSAG and `rtl_433` are tuned 300 kHz above their channel, so the receiver's spike is outside it (`rtl_433`'s window is ±125 kHz), and `rtl_433`'s window is put on its frequency at its stop; the gain stays. **The map:** Natural Earth's 1:10m land and populated places (public domain), the whole world, made by a script into a compact file that is committed and compiled into the binary (a binary copied to the device has the map). `v` on the pulse (6) and on the decoders (8) shows that screen's sources on a map in place of the list, and back; the selection is the list's (↑ ↓), the selected source marked and named. Land is filled (a dim background), the sea left dark; cities by zoom (the larger, the further out; at most some 50 000 people), names never over each other, the larger first. The map opens fitted to every source and our fix; `+` `-` zoom around the selected source, or around us; no panning. A source is its last position alone, dimmed when it is old. Not taken: a separate data file, or a finer region's coastline from OSM; a screen 9 of its own; the coast as a line; centred on us with panning, or following the selection; tracks; the big cities alone. Chosen by the agent: two pixels a cell (`▀` with its two colours). **Long messages:** screen 8's feed shows each message whole, wrapped under its text, the newest first, up to half the screen. Not taken: a view of its own on `Enter` **Moving the map:** the user's ask after trying it (2026-12-21) — on the map the arrows move it: a tenth of the view (first a quarter; a tenth after the user tried it on the device, 2026-12-21), with Shift a whole view; from then on it stays where it was put (the sources do not move it; `+` `-` zoom around its middle) until `c` fits every source again, as `v` twice does; `PgUp` `PgDn` select the source before or after (on the list they still jump by 10). Not taken: Shift with the arrows to select, `n` `p`; `v` twice alone to fit again. **The feed under the map** (the user's ask, the same day): it keeps its size whatever it holds, so the map does not jump as messages come — on screen 8 a quarter of the screen, 3 to 10 lines (the agent's choice: 10 lines at 80×24 took half the map), the title of a selected device among them; on the pulse its 5 texts' lines. **The demo's places:** the generator's aircraft and APRS station were over the user's city; at their word (2026-12-21) they are over New York — the aircraft at 40.75 N 73.98 W, the station at 40.725 N 74.0 W, `fake-gpsd.py` some 1.4 km away — so the README's map shows no place of theirs |
| Screen 2, what can be heard (2026-12-28 to 30) | The user's ask: too many channels, and nobody knows what to do with them. The strip shows the channels of the band that can be listened to, tells what each carries, and `l` listens to the selected one on the spectrum. The decisions are in [2026-12-28-channels-screen.md](2026-12-28-channels-screen.md) — PR #84, #85, #87, #91 |
| The spectrum's edges, a still map (2026-12-28) | The user's asks: from the edge of the spectrum the cursor goes on in the next stretch, whole; the map stands still, its automatic scale a mode of its own (`F`), off by default — which changes "The map" below. The decisions are in [2026-12-28-edges-and-still-map.md](2026-12-28-edges-and-still-map.md) |
| Windows (2026-12-28) | The user's ask: a build for Windows, tried on their own computer. Their decision: sound played by Windows itself, nothing to install. The rest is in [2026-12-28-windows.md](2026-12-28-windows.md): a zip in the release, the decoders fetched by a script, no RDS (redsea has no build) — PR #73 |
| A Mac (2026-12-27) | The user's ask: the app on their Mac with a USB RTL-SDR, everything but the LoRa radio; its documentation; a Linux computer next. The decisions are in [2026-12-27-mac.md](2026-12-27-mac.md): an archive for Apple silicon in the release, not a Homebrew tap; where we are from `gpsd` alone, as before; the files in `~/.config` and `~/.local/share` as on Linux — PR #69 |
| Regions' frequencies (phase 7) | The user's ask (2026-12-06), after the place names: flags for the frequencies that are a region's — `--aprs FREQ` (144.8M, IARU region 1; 144.39M in North America) and `--rtl433 FREQ`, where `rtl_433`'s window is while the band holds it (433.92M; North America's sensors are on 315 and 915 MHz, where a band centred on them puts the window in its middle anyway) — beside `--pocsag`. They reach the bridge as one `Frequencies`. Not changed: AIS, ADS-B and RDS, the same everywhere (North America's RDS is RBDS, whose programme types redsea names apart with `-u`; not asked for) |
| Place names (phase 7) | The user's word (2026-12-06), after #58: people of other cities will use the app, so what they see — the interface's texts, `--help`, README — names no place; README's numbers from the air stay, without the city. The pager's default channel stays 166.35 MHz (not taken: no default, POCSAG with `--pocsag` alone). Where things were heard and measured stays in `AGENTS.md` and this plan. |
| Erasing screen 8 (phase 7) | The user's ask (2026-12-04), after #54: a key on screen 8 to erase everything and catch afresh. Chosen by the agent as the other screens do it, for the user to change: `X` twice (it asks once, "in the database too" with one); the rows and the feed go, and with a database every message in `decoded` — in order with the bridge's messages, so what was handed before goes and what comes after stays; a message told later that began before the moment is let go. The log's events, and `X` twice on the log, stay as they were |
| AIS (phase 7) | The user's decisions (2026-12-04): AIS, the ships of 161.975 and 162.025 MHz, is decoded by AIS-catcher, a decoder ready made, through a bridge as `rtl_433` is (the app hands it the samples, it hands back JSON) — the user's word: "custom solutions take longer to write than using ready-made"; installed at their word on the device (the project's package v0.70 for Debian 13 arm64) and on the Mac (built from its source, with Homebrew's cmake). It is as ADS-B is: a row a ship on screen 8 (its MMSI, name, speed, course, position), on by itself while the receiver is on 162 MHz (both channels in the band), its messages in `decoded` of `events.db` for 7 days. The air at 162 MHz is looked at first, AIS-catcher on the receiver itself, before any code. Not taken: an own decoder (GMSK 9600, HDLC, NMEA); a screen of its own for the ships; building before the air was looked at. The air first (2026-12-04): 60 s at 162 MHz, 2.4 MS/s, gain 40 dB, recorded on the device; AIS-catcher on the receiver itself and on the recording narrowed to 96 kS/s read the same, some 218 messages a minute of 64 ships — Haifa's port. As built (2026-12-04): on by the band — both channels in it at a multiple of 96 kS/s (2.4 MS/s is) — the bridge narrows it 25 times around 162 MHz (`Downconverter::exactly`) and serves it to AIS-catcher as an rtl_tcp server on 127.0.0.1 (16-bit pairs, `LOSSLESS on`), and AIS-catcher sends each message to the bridge as a datagram of JSON. Not its standard input and output, as `rtl_433`'s: its standard input is read in blocks of 6 MB, 16 s at 96 kS/s, and its output waits in stdio's buffer in a pipe — paced as the air, nothing came until the input was closed; its rtl_tcp input takes blocks of 1.4 s, so a ship shows within 1.4 s of its call. Always `-X off`: with a network output and no `-X`, AIS-catcher connects to aiscatcher.org's community hub (it would share a local SDR's messages, not ours; one 25 s trial on the Mac connected before this was found). It does not end when its samples do: the bridge kills it once the session ended and nothing came for 100 ms. Its messages have no place in the samples: they are of when they came, so they mark no event of the log (`Message::placed`). A ship is a row by its MMSI, its name first, then speed, course, heading, status and position, as last told. Checked on the recording, on the Mac and on the device: 214 messages of 44 ships in the minute; on the CM4 screen 8 at 162 MHz costs 31% of a core against 41–43% when `rtl_433`'s window ran there. Tried by the user live on the device with the receiver (2026-12-04): "ships decode excellently" |
| Phase order | As in section 8: the signal log (phase 3) before Meshtastic (phase 5) |
| Meshtastic | Through `meshtasticd` (the default, no objections) |
| Defective USB hub | The user's device needs its hub at 12 Mbit/s for the keyboard and at 480 for the RTL-SDR (`docs/hardware.md`). Until the mainboard is replaced: a "reception without the keyboard" mode that switches the hub for the time of reception; control over SSH or Bluetooth |
| SDR and LoRa together | Never: the user listens to one or the other, so the app need not receive from the RTL-SDR while it talks to `meshtasticd` over a radio of its own. (It was first thought that the board leaves no choice — GPIO 7, the SDR's power, is SPI4's clock — but the LoRa radio is on SPI1: `docs/hardware.md`, sections 4 and 6). Asked again once it was known that the two share neither power nor bus, so both could run in one go (`--rtlsdr … --mesh`, `meshtasticd` left running): still never, the user's answer of 2026-11-20 — `sdr-viewer-rx.sh` keeps stopping `meshtasticd` for the time of reception |
| Mesh network | Haifa: region US, preset MediumFast, frequency slot 70 = 919.375 MHz, max hops 7. Goes into the default bookmarks; the app still reads the frequency from `meshtasticd` |
| `meshtasticd` on the device | The user's decisions (2026-11-15): we set it up (done: `docs/hardware.md`, section 6), it is not started at boot, and the node's role is `CLIENT_MUTE` — it relays nothing and sends only its own node info. The channel keys are the node's: what `meshtasticd` can decrypt is what the app reads, nothing is configured in the app |
| The pulse after its first trial | The user's asks (2026-11-15, the first look on the device): the app reminds that `meshtasticd` must be started, with the command; what the time column is should be plain, and the pulse should visibly move; keys to start the list afresh (as if scanning anew), to sort by hops (0 first) and to show only the active nodes. As built: the columns' names and the axis are on top, the axis with the time of day; columns begin on round times, so the whole pulse steps at once, and a column can be 10 or 30 s; columns the app was not listening in have no dots (`meshtasticd`'s kept packets show there — at most 100, then it drops packets, as its log showed from 14:29 to 14:44 that day); `s` sorts by hops, `a` shows only the nodes heard in the last 15 minutes (a node that is on tells its position that often by default), `m` starts the list afresh from now — a filter, nothing is forgotten. While the daemon does not answer, the pulse gives the `lora.sh` beside the app, or `systemctl` |
| The Meshtastic pulse (5.6) | The user's decisions (2026-11-15): the app talks to `meshtasticd` with `--mesh` and no SDR — no IQ source at all, not even the generator; the hub stays at 12M, so the keyboard works. `sdr-viewer-rx.sh` stops a running `meshtasticd` for the time of reception and starts it again after. Besides the pulse of 5.6 the screen shows the text of messages on the channels the node can read, telemetry (battery, channel utilisation, airtime), positions and the distance to them (ours from GPS, once there is one); packets are kept in the database, like events, for 7 days |
| The node's own row of the pulse | The user's decision (2026-11-20): the node's own packets that only the app gets — the device telemetry `meshtasticd` hands a connected client every minute, its local stats every 15 — are a dim mark of their own on its row, not a tick of the air; the card says they went to this app only, not on the air, and they count neither in "heard" nor among the packets. What the node sends on the air (its node info, every 3 h) stays a tick. Not taken: hiding them; the row as the channel's utilisation (which that telemetry carries: the third pull request) |
| The node's own transmissions on its row | The user's decision (2026-11-20, after seeing the dim marks on the device and asking whether the radio packets show): the received ones do (the ticks of the other rows); of its own, a tick in the node's colour when it queues a packet of its own for the air — `meshtasticd` tells a client each one with a `QueueStatus` carrying the packet's number (`MeshService::sendToMesh`), not its acknowledgements, which the router sends itself — and in the card its own exact count from its local stats, every 15 minutes (`num_packets_tx`, acknowledgements too). Not taken: the ticks alone, the count alone, nothing. The height of a tick stays: one packet half a cell, two three quarters, three and more the whole |
| The mesh's packets in the database | The user's decision (2026-11-20): every packet is kept with its header (time, from, to, channel, SNR, RSSI, hops, relay, kind) and its decoded payload as bytes, so the texts, telemetry and positions of the week show as soon as the app reads them; in the same `events.db`, and with `--mesh` the database is on by default, as with the RTL-SDR. Not taken: the header alone; a file of its own. As built (2026-11-20): the decrypted payload is Meshtastic's whole `Data` message (the port, the bytes, what it answers or reacts to), and the times the app listened are kept too, so the pulse starts with the last day of them before the node answers |
| Texts, telemetry and positions on the pulse | The user's decision (2026-11-20): the selected node's card gives its last text, battery, channel utilisation, position and the distance to it; under the list of nodes a feed of the latest texts of every channel the node reads. Not taken: the card alone; a key switching the screen between the pulse and the messages |
| Erasing the pulse's nodes; the texts of the selected node | The user's asks after seeing the texts on the device (2026-11-20), and their decisions: `X` twice on the pulse, as on the channel strip, erases every node — the list, the ticks, the feed and the mesh's packets in the database (`X` asks once). The moment is kept in the database (layout 3), so after a new connection or a new start only the nodes heard again come back as rows; who they are stays known, so one heard again has its name. Not taken: forgetting only what the app keeps (the node's database would bring every node back at the next connection, grey); resetting the node's own database (a command to the node, which would empty a phone app's list too). While a node is selected, the feed under the list has its texts alone (up to 5; "No text heard from …" when it has none); without a selection, every channel's. Not taken: its last texts in the card under a feed of all. The card's line of its last text went: the feed has it |
| Alerts and recording on an event (phase 6) | The user's decisions (2026-11-20). Phase 6 begins with alerts and recording on an event; the novelty detector and the panorama come after. Rules are in a TOML file the user edits, `alerts.toml` beside `channels.toml`: a name, a band, the shortest duration, the least dB above the floor, and whether to record. A key on the channel strip and on the log appends a rule for the selected channel or event (it only appends, as with channels — until the user's asks after trying it: see "`!` again and `R` on the channel strip" below). An alert fires as soon as an event meets its rule, while it is still on: the status line tells the rule's name and its count (bright for 10 s, then dim), and a short tone plays through the speaker (`aplay`, which the device has; lxterminal's bell is off there and would not sound over SSH) — at most once in 10 s a rule, or the LPD hopper would sound 80 times a second. A rule that records saves the event's own band, shifted to zero and decimated (some 50 kS/s for a narrow signal), not the whole 2.4 MS/s, from 1 s before the event to 1 s after its end. Once the alerts' recordings reach their limit (2 GB unless the file says otherwise), no new ones are written and nothing is deleted: the status line says so, and the files are the user's. Not taken: rules as `alert = true` on a channel of `channels.toml`; the file or the key alone; a mark in the log with a filter for alerts; the whole band, as `r` saves it; deleting the oldest recordings. As built (2026-11-20): `record = true` on a rule (a rule made with `!` has `record = false` written, to be changed); `record_limit_mb` at the top of the file. The output rate is the input's divided by a whole number, at least 2.5 times the event's width and at least 50 kS/s (2.4 MS/s ÷ 48); the band is the event's centre and width (10 kHz at least) as when its rule was met, or the rule's band when the event is wider then (found on the generator: a burst keyed hard splashed 32–210 kHz wide in its first frame, where a rule without `min_ms` is met, and its recordings came at 86–605 kS/s instead of 50). The next alert of the same rule in that band while a recording runs joins it, marked. `ci16_le` SigMF in `alerts/` of the IQ directory; the limit counts the `.sigmf-data` there |
| The novelty detector (phase 6) | The user's decisions (2026-12-03). Phase 6 goes on with the novelty detector; the panorama comes after it. "Usual" is frequency × time of day: an event is new when, on the days before, in the same hour of the day (±1 h) and while the app listened at its frequency, nothing was heard there; until the app has listened there at that time for 30 minutes in all on those days, the frequency is learning and nothing is marked. The memory is the week `events.db` keeps: the usual picture is made of its events at the start and grows as the app runs; what the database gets anew is where and when the app listened. New is shown in two places: the log marks a new event with a yellow `✦` before its time and counts them in its header; the channel strip marks a channel with a new signal `✦` beside `!` and `!R`, and draws the columns of its history where it was new in yellow. `n` on both shows only the new (a filter: nothing is forgotten). Each its own pull request: the log first, then the strip. Not taken: the frequency alone; the usual level of every bin; an alert (the status line and the tone); a screen of its own; a table of its own kept longer than the events; this run alone; "new" at the end of the log's row; on the strip the mark alone or the colour alone; any listening at all, or two days of it, as enough to learn. As built (2026-12-03, the log's part): an event counts when it is at least 10 dB above the floor (the level the log and the channels start from) and longer than one detector frame — on the device's LPD recording some 15 one-frame events of that level come in 10 s all over the band, and in a couple of hours they would have made every frequency usual; the receiver's own spike does not count. Frequencies are 5 kHz cells and a signal within 5 kHz of one heard is on its frequency; times are 10-minute buckets, and the same time of day is a whole number of days back (±1 h), so the time zone plays no part. The reader judges an event when it ends, before it goes to the database and the log; the verdict is kept with it (`events.db` layout 4: `novelty`, and `heard` and `listened`, which the start reads instead of a week of events — over 7 million events that took 1.4 s on the Mac). `X` twice on the log erases what is usual with the events. The strip's part (2026-12-03): `✦` in the column of the marks, which is four wide now (`!R✦ `); a channel keeps it while the strip's 4 hours of this run hold a second a new event of it was on in, and those seconds' columns are yellow; the header counts the channels with something new (`2 with new`); `n` (with a database, or it says why not) leaves only their rows, and a selection without a row then goes to the first; the periodicity screen, which walks the strip's rows, walks those too |
| Finding a channel's rule (phase 6) | Found by the user on the device (2026-12-03): a rule made with `!` in the log took the event's band (913.835 MHz, 18.8 kHz) while the channel beside it was 913.836 MHz, 11.7 kHz; the strip marked and `!` removed only a rule of exactly the channel's band, so it was not marked and could not be removed (`!` on the channel would have made a second rule). The user's decision: a channel, or an event in the log, has the rules whose band holds its centre — the strip marks it `!` or `!R`, and `!` again removes them; a rule wider than the channel, holding other channels' centres too (a whole band written by hand), marks it too, and `!` asks once before removing it. As built (2026-12-03): the narrow rules go first, without asking — those that hold no other channel's centre; only when there are none, the wide ones, after `! again removes the alert on …: it watches N other channels too`; `R` acts on the same rules. The pipeline and the file still remove and change rules by their exact bands: the interface chooses which. Not taken: a channel made for every rule; a list of the rules |
| The panorama (5.7, phase 6) | The user's decisions (2026-12-03). The screen: on top the max hold over the whole range, under it a row of how busy each frequency was (the share of passes it was above the floor), under that a waterfall of the passes, one row a pass, the newest on top — what is there and when. The range: `f` on the panorama types it ("430-440"), `[` and `]` step through the named bands of the built-in table (ISM 433, airband, marine, 915, …) and the tuner's whole 24–1766 MHz; at first the band around the frequency being received; `--sweep 430M-440M` on the command line too. The sweep is a mode of its own: a key on the panorama starts and stops it, `Enter` on a place tunes there and listens; while it sweeps the detector, the log, the strip, the alerts and the novelty detector stand still (the status line says `sweeping`) — 0.1 s pieces of each band would make only fragments of events. Kept: this run alone, in memory; `m` starts it afresh; nothing on the disk. Not taken: max hold and busy alone; a density over the whole range; `f` alone, or the command line alone; sweeping while the screen is open; the detector going on during the sweep; a week of it by the hour in `events.db`. Chosen by the agent, for the user to change: `s` starts and stops the sweep, `←` `→` move a cursor, as on the spectrum. As built (2026-12-03, the first pull request; `f` and `[` `]` are the second): pieces of 0.8 of the sample rate (1.92 MHz at 2.4 MS/s), each heard after 5 ms to settle for five 10 ms frames, their strongest per bin kept, the receiver's spike on each piece's centre filled from the bins beside it; busy is 10 dB over the piece's floor (the median of its bins); the range in 4096 bins, 200 passes kept. While it sweeps, the stream's time goes on (the pipeline and the IQ ring count the samples they skip), the events going on end where the sweep begins, and the band is not counted as listened to for the novelty detector, and the stream's time follows the clock — a retune of the RTL-SDR takes some 75 ms without samples (found on the device); `s` again returns to where the receiver was, `Enter` or a retune anywhere listens there instead. The range at first is the narrowest band of the table around the frequency from 4 to 40 MHz wide, or 10 MHz around it; `--sweep LOW-HIGH` begins on the panorama, sweeping; `--snapshot --screen 7` prints it. Found on the way: the generator folded tones from beyond its band into it, which a receiver's filters do not — it no longer does; and the RTL-SDR's samples received before a retune took effect were taken as the new band's — the driver numbers each change, and they are let go now |
| The decoders (phase 7) | The user's decisions (2026-12-03). The phase begins with the bridge to `rtl_433` (the ISM sensors of 433, 868 and 915 MHz); the first own decoder after it is ADS-B, the others in the order of section 7.1 (AIS, APRS, POCSAG, RDS) — open question 2 is answered so. `rtl_433` hears a window of 250 kHz (the width it takes by itself) that the app cuts out of the band it receives and narrows: around 433.92 MHz when the band holds it, otherwise around the band's middle; a key moves the window to the cursor or to the selected channel. While the panorama sweeps, the bridge stands still, as the detector does. Screen 8 is like the pulse: a row a device (its model and id) with its ticks of the last hour, its count of messages and its last values; under the list a feed of the selected device's messages, or of every device's without a selection. The messages are kept in `events.db` (layout 5) for 7 days with what `rtl_433` gave (its JSON), and the screen starts with the last day of them; an event of the log that a message matches in time and frequency is marked with the device's model. Not taken: AIS or APRS as the first own decoder, or none until the bridge is tried; the whole 2.4 MHz to `rtl_433`; every event of the detector narrowed and handed over alone (a sensor anywhere in the band, but costly on a busy one); a feed alone, or a table of devices alone; the database without the log's mark, or this run alone. `rtl_433` was installed at the user's word on the device (Debian's 25.02, with SoapySDR's modules) and on the Mac (Homebrew's 25.12). Chosen by the agent, for the user to change: three pull requests — the bridge with the screen (this run, in memory), then the database, then the log's mark. Measured on the way: `rtl_433` over the device's `capture-433.cu8` at the whole 2.4 MS/s took 0.98 s of a CM4 core for its 10 s (0.33 s on the Mac) and decoded nothing; the window stays for the LPD hopper, which is on some four channels of the band at any moment there and mostly outside the window. As built (2026-12-03, the first pull request): `d` on the spectrum, the density and the channel strip (the cursor, the selected channel), refused near the band's edge; the window is narrowed by the app to 300 kS/s at 2.4 MS/s and written to `rtl_433` as 16-bit pairs; `rtl_433` is told the window as a file's name (its `-f` made a file decode nothing) and started afresh for another window; its least level is lowered to −50 dB (by default it took nothing under −25 dBFS from a window as quiet as the generator's; over a receiver's noise its height above the noise decides); a message's time is its position in the samples given, so it matches the detector's event (the demo's remote: 3.501 s against the event's 3.492 s); a transmission's copies within 1 s are one message (`rtl_433` told a remote's five frames as four identical lines). `rtl_433` runs whenever the app receives, unless `--no-rtl433`; not installed, the screen says how to install it. The generator got a remote (an EV1527 at 433.95 MHz every 7 s), so screen 8 has something without the air. On the air (2026-12-04): the user, trying it, saw nothing decoded. On 150 s recorded at 433.92 MHz the bridge read 11 messages of 6 transmissions, all tyres' pressure sensors of passing cars (Toyota, Citroen, Renault, Hyundai-VDO), and `rtl_433` on the whole 2.4 MHz of the same samples none: the LPD hopper's bursts spoil it, as the window was chosen for; live, `rtl_433` on the receiver itself (250 kS/s) read none in 120 s, the bridge one in the 120 s before. So the air there carries few sensors in the window: tyres as cars go by. A tyre's frames numbered by `repeat` are one message since. As built (2026-12-04, the second pull request): `events.db` layout 5, a table `decoded` — the session, the wall-clock start and the stream's time, the device (model, channel, id), frequency, level, and `rtl_433`'s line as it wrote it, from which the fields are read again; written by the events' writer, deleted after 7 days; the screen starts with the last day of them. Erasing the log leaves them (and the sessions they are of): the user decided nothing about erasing them, and only their 7 days do. The log's mark (2026-12-04, the third pull request): after the row's figures, in cyan, the device that sent a message which began within 100 ms of when the event began and within 10 kHz of its band ("Toyota d78481b0") — first "within the event's time", until the air recording showed the receiver's spike on 433.920 MHz, an event as long as the reception, taking every tyre at 433.90–433.93 MHz: their signals over the spike are part of its event, not events of their own, so the log has no rows for them while the receiver is centred on 433.92 MHz. Checked on the air (2026-12-04, 150 s, `--center 434.2M`, `rtl_433` hearing 433.92 still): 13 messages of 11 cars' tyres, 9 of them on events of their own, marked; this run's by the stream's time on the wall clock, earlier runs' by the wall clock alone, from the database; worked out as the log is drawn, never kept |
| Language | UI in English; docs, README and code comments in English (the shared conventions in `~/projects/CLAUDE.md`) |
| aarch64 build | Static musl binary built on GitHub's native arm64 runner instead of `cross` |
| Weak one-frame events | The detector's threshold stays at 8 dB and everything it finds goes into the database; the log hides the weak ones with a filter (minimum level above the floor) whose threshold the user changes from the log screen |
| The floor on the spectrum | Drawn as the detector's threshold (its floor per bin + 8 dB), a dotted Braille line behind the bars: the floor itself runs along the tops of the noise bars, where a character cell cannot show a bar and a line at once. The header gives the dB above the floor. The scale keeps its own, faster estimate (the frame's median): the detector's floor takes 10 s to rise after the gain goes up |
| The IQ ring buffer and "save IQ" | The last 30 s of samples are held in memory as `cu8` pairs (144 MB at 2.4 MS/s; `--iq-buffer SECS`, 0 for none) — lossless for the 8-bit RTL-SDR, a quarter of what `f32` would take. `r` on a row of the log saves the event with 50 ms on each side, the whole band, as a SigMF pair in `sdr-viewer/iq` beside the database (`--iq-dir`). A retune empties the buffer. Saving is by hand for now; saving by itself is idea 3 of section 6 |
| The spectral density (5.3) | A histogram of the detector's frames (100 a second, so a 10 ms burst counts at its own level): per bin of the spectrum, 1 dB levels from −120 to 0 dBFS. It forgets exponentially, half-life 30 s, and is gathered all the time, whichever screen is open. Brightness is the logarithm of the share of time, from 10⁻⁴ to 1; a cell of the screen shows the largest share among its bins and levels. The screen shares the spectrum's band, zoom, cursor, scale and keys; `m` starts it afresh. The half-life is fixed for now |
| `!` again and `R` on the channel strip (phase 6) | The user's asks after trying #39 (2026-11-20): `!` again on a channel turns its alert off; `R` twice on a channel marked `!` makes its alert record (`record = true`), `R` once stops it; the strip marks the channel `!`, or `!R`. Decided then: turning off removes the rule from `alerts.toml` (not `off = true`, not commenting it out) — a rule's own settings go with it; the strip marks the channels (`!` red). As built (2026-11-20): `!` again removes every rule of exactly the band (in the log too); `R` changes the `record` line of the band's rules, or adds one after their keys; the rest of the file stays byte for byte, as with `X` on the channels. The mark takes three columns before the name. `R` twice asks first, like `X`, as a recording takes the disk; once stops at once |
| The channel strip (5.2) and its channels | The user's decision (2026-11-14): channels are made automatically, saved to TOML, and the user may edit them. As built: an event ≥ 10 dB above the floor whose centre is in no channel makes one (the event's width, at least 10 kHz; an event still on makes it after 1 s, or a carrier would never have one; at most 500 a run). The file is `sdr-viewer/channels.toml` in the user's config directory, by default only for the RTL-SDR, like the database. The app reads it at the start and only appends to it — the text on the disk is re-read before every addition and never rewritten, so names, order and comments are the user's. `hide = true` takes a channel off the strip without it being made again. Occupancy is counted in the interface from the detector's events, per second, 4 hours back, in stream time; a column is 1, 10, 60 or 300 s |
| Periodicity (5.4) | The user's decisions (2026-11-14): the channel is the one selected on the channel strip, the envelope is made of the detector's events, and beside the plot the screen lists the periods, shows the envelope itself, and the strip tells each channel's period. As built: every channel keeps its bursts (start and end, the last hour, 8192 at most), so a channel has its history the moment it is selected. The envelope is the share of each step the channel was on; four ranges of delays — to 1 s and 10 s in 10 ms steps, to 60 s in 50 ms, to 10 min in 500 ms — each over an envelope six times its longest delay. The autocorrelation has the mean taken off and is not made up for the shorter overlap (N pulses give (N − 1)/N: two bursts are half a rhythm). A peak's strength is what its hump holds beside the hump at delay 0, so a period between two steps is not weakened; the main period is the shortest peak within 85% of the strongest; multiples are not listed. No period is read from fewer than 600 steps. The strip tells a period from strength 0.6, worked out for one channel a frame; the screen opens on the range the period is in, `+`/`-` choose another |
| Band names on the spectrum | Asked for by the user (2026-11-14), ahead of phase 8's frequency plan: the header of the spectrum and of the density names the band the middle of the view is in, and the cursor's when it differs. The names are a table compiled into the app (`sdr-core::bands`, ITU Region 1 as commonly used, written from memory and not checked against Israel's national plan); bands may nest, the narrowest names a frequency. The user's own plan and bookmarks from a config stay with phase 8 |
| Looking a frequency up on the internet | Proposed by the user (a key that searches what transmitter a frequency may be) and withdrawn by them the same day, 2026-11-14, before anything was built: not to be done. The reasons it was not simple: no source with an API for "what transmits here in Israel"; a browser opened on the device is not seen over SSH; an HTTP client with TLS and the parsing of other people's pages in a static binary |
| The order of the screens | The user's wish (2026-11-15): the periodicity's tab comes right after the channel strip's, since it shows the strip's selected channel — `3` periodicity, `4` density (they were the other way round until PR #29) |
| Phase 4's order | Density first (it needs only the frames), then the channel strip, then periodicity: each its own pull request |
| How long events are kept | 7 days: older events are deleted when the app starts. Nothing is filtered on the way in (~93 bytes an event, ~660 MB a day on a band as busy as the LPD recording, so the file settles under ~5 GB there) |
| Phase order on start | Phase 1 before phase 0: no SSH access to the device yet; phase 0 follows `docs/hardware-check.md` when there is |

### Region: Israel

- Meshtastic has no separate Israel region, and community members disagree
  on which settings are legal. So the app **does not hard-code** the LoRa
  frequency: it is read from `meshtasticd`, and in the frequency plan it is
  set in the config.
- The app only receives and transmits nothing. Configuring the
  `meshtasticd` transmitter (frequency, power, duty cycle) stays with the
  user.
- Default frequency plan (to be refined in phase 0 against the real air):
  FM 87.5–108 MHz, airband 118–137 MHz, amateur 144–146 and 430–440 MHz,
  marine VHF 156–162 MHz (AIS 161.975 / 162.025), ISM 433.05–434.79 MHz,
  the 915–920 MHz band, ADS-B 1090 MHz.

## 13. Still open

They do not block the start; until answered, the default holds.

1. **The terminal's size.** The device's default font gives 79 × 20
   cells (`docs/hardware.md`), below the 80 × 24 minimum. A smaller font
   by default, or a layout that works from 79 × 20? *Answered
   (2027-01-02): the layout works from 79 × 20
   ([2027-01-02-ui-ux.md](2027-01-02-ui-ux.md)).*
2. **Which decoders matter most?** *Answered (2026-12-03, section 12):
   the `rtl_433` bridge, then ADS-B, then the rest of 7.1.*
3. **Sound (listening to AM/FM).** *Answered (2026-12-06, section 12):
   yes, the spectrum's cursor, the first part of phase 8.*
4. **Running in the background (daemon + TUI client).** *Default: not in
   the first version.*
5. **License.** The repository has GPLv3, which is compatible with GPL
   dependencies (`rtl_433`, `librtlsdr`). *Default: stay on GPLv3.*

## 14. Progress

As of 2026-12-27.

| # | Phase | State |
|---|---|---|
| 0 | Hardware check | Done: `docs/hardware.md`. CM4 with 8 GB, R820T tuner, `rtl-sdr-rs` works, truecolor terminal. The device's hub is defective: see the decision "Defective USB hub" |
| 1 | Skeleton | Done: workspace, CI with a static aarch64 binary, generator and file sources, tabs |
| 2 | Spectrum and waterfall | Done on the generator, recordings and the RTL-SDR: bars with max hold, waterfall, a scale that follows the noise floor, cursor, tuning (`f`, `[` `]`, Enter), gain, zoom, pause, `--snapshot` |
| 3 | Detector and log | Done; the user ran it on the air on the device on 2026-11-13 and found it working. Built: the noise floor per bin, the event detector on 100 frames a second, events listed by `--snapshot`, screen 5.5 with the level filter, sorting and tuning to an event (events in memory, stream time), the SQLite event database (`sessions`, `events`; written once a second by its own thread; kept by default only for the RTL-SDR). Events older than 7 days are deleted at the start; with a database the log shows the local time of day and starts with the week's history. The spectrum shows the detector's threshold as a line and the dB above the floor in its header. The last 30 s of samples are held in a ring buffer; the log shows the picture of the selected event made of them, and `r` saves them as SigMF. The detector has regression tests on a piece of real air (`testdata/`). The status line tells overload (`clip`) and lost samples. |
| 4 | Accumulators | Done: the spectral density (screen 5.3) and the channel strip (5.2) — their decisions are in section 12 — were tried on the air and approved by the user on 2026-11-14, together with `X` twice on the strip and the log and the band's name in the header. Periodicity (5.4), built the same day (its decision is in section 12), finds on the device's LPD433 recording that the hopper comes back to each channel every 2.92 s; the user tried it on the air on 2026-11-15 ("works well") and asked for its tab to come right after the strip's |
| 5 | Meshtastic | Done 2026-11-20, every part tried and approved by the user on the device. Started 2026-11-15: `meshtasticd` runs on the device's LoRa radio and the node is set up (section 12). Planned order, each its own pull request: the client and the pulse (`--mesh`, screen 5.6 with the nodes, their packets, SNR and hops) — built and tried by the user on the device (2026-11-15), then changed as that trial asked (section 12) and found "working great" (2026-11-20); the node's own row as the user decided (2026-11-20: what only the app gets is a mark of its own; what it sends a tick in its colour, and its own count of it in the card) — tried by the user on the device, ticks too; the packets in the database, built 2026-11-20 (layout 2 of `events.db`: the times the app listened, every packet with its decrypted `Data`, the node's own queued; the pulse starts with the last day of them) — tried by the user on the device, the history seen; texts, telemetry and positions as the user decided, built 2026-11-20 (the card: battery and airtime, where the node is and how far; under the list the last texts of every channel the node reads, those of the week from the database too), then what the user asked after seeing them (section 12: `X` twice erases every node, layout 3 keeps when; the feed has the selected node's texts alone) — "works great", 2026-11-20 |
| 6 | Sweep and novelty | Started 2026-11-20 with alerts and recording on an event, as the user decided (section 12), each its own pull request: the rules of `alerts.toml` with the alert on the status line and a tone — built 2026-11-20 (PR #38, merged; on the device the tone is heard, the user's word); `!` on the strip and the log, which appends a rule — built 2026-11-20 (PR #39, merged); recording the event's own band, narrowed, with the limit — built 2026-11-20 and tried on the device with its LPD recording (one channel: 38 → 42% of a CM4 core; four at once 87%; PR #40); `!` again removing a rule, `R` twice making it record and the strip's `!` and `!R`, the user's asks after #39 — built 2026-11-20 and tried on the device with the generator (PR #41). All four merged; the user checked the alerts on the device (2026-12-03). Then the novelty detector, as the user decided on 2026-12-03 (section 12): the log's marks — built 2026-12-03 (the usual picture, the verdicts in the database, `✦` and `n` in the log; PR #42, merged), tried by the user on the device with a database made "yesterday" by `scripts/novelty-yesterday.py` ("works beautifully"; on the air nothing is marked yet: it needs a second day at the same hours); then the strip's — built 2026-12-03 (`✦`, the yellow columns, "N with new", `n`; PR #44, merged). The novelty detector is done. Then the panorama, as the user decided on 2026-12-03 (section 12): the sweep, the screen, `s`, `Enter`, `--sweep` and its snapshot built 2026-12-03 (PR #45, merged; tried by the user on the device with the receiver: "works great"); the range by `f` and `[` `]` built 2026-12-03 (its own PR): `f` takes "430-440" in megahertz, or with units; `[` `]` step through the bands of the table at least 1 MHz wide (ISM 433 is, PMR446 is not), cut at the tuner's 1766 MHz, then the tuner's whole, round; a range typed is placed among them by its lowest frequency; the header names a band of the table; a new range while it sweeps is swept at once, otherwise `s` sweeps it (PR #46, merged; the user on the device: "works awesome"). Phase 6 is done (2026-12-03) |
| 7 | Decoders | Done 2026-12-06. Started 2026-12-03: the user's decisions are in section 12 ("The decoders"). Planned, each its own pull request: the bridge to `rtl_433` with screen 5.8 (this run, in memory) — PR #47, merged —, the messages in `events.db` — PR #49 —, the log's mark — PR #50 —; then ADS-B — built 2026-12-04, on synthetic frames and the generator's aircraft: nothing heard on the air at the user's place at 1090 MHz, PR #51, merged; a car's tyres as one row — PR #52; AIS through AIS-catcher — PR #53, both merged; AIS tried live by the user and approved; APRS through direwolf — PR #54, merged, nothing on the air at 144.800 MHz in 32 minutes, checked on the generator's station; `X` twice on screen 8 — PR #55, merged; the pagers looked for on the air (the panorama's peaks with how busy each was, `scripts/find-pagers.py`) — PR #56; RDS through redsea, the band's stations in turn — PR #57, both merged (2026-12-06); POCSAG: a 30-minute listen at 166.350 MHz first, as the user decided — 21 pages to some seven addresses —, then multimon-ng through the bridge on the pager's channel — PR #58, merged with #59 (`--aprs` and `--rtl433`, the frequencies that are a region's) on 2026-12-06. Every decoder of section 7.1 is built; the user went on to phase 8 |
| 8 | Polish | Done at the user's word, 2026-12-27. Started 2026-12-06 with sound, as the user decided (section 12, "Sound") — PR #60; then GPS, as the user chose (section 12, "GPS in the app") — PRs #61, #62, #63, merged; then the `.deb` for amd64 and arm64 from CI, a release on a tag (section 12, "The `.deb`") — PR #64, merged, and the first release, `v0.1.0` (2026-12-17); the user's asks of 2026-12-21 (section 12, "Screen 8's stops, the map, long messages"): `[` `]` through the decoders' bands and messages whole — PR #66, and the map of the sources with `v` — PR #67, both tried by the user on the device and merged; bookmarks and the frequency plan, and occupancy by time of day, not built: ideas of the backlog since. What is not done, of this phase and of the rest, is gathered in [BACKLOG.md](BACKLOG.md) |
| — | A Linux computer | Built 2026-12-27 (PR #70), checked on the user's netbook: [2026-12-27-linux.md](2026-12-27-linux.md); tried by the user and merged |
| — | Windows | Built 2026-12-28 (PR #73), checked on GitHub's Windows: [2026-12-28-windows.md](2026-12-28-windows.md); the user's trial with the receiver to come |
| — | A Mac | Built 2026-12-27 (PR #69), checked on the user's Mac with their receiver: what already worked and what was changed is in [2026-12-27-mac.md](2026-12-27-mac.md); tried by the user and merged |

Known limits of the panorama as built:

- A piece takes some 135 ms on the user's RTL-SDR (2026-12-03, 20 s of
  samples of 430–440 and of 902–928 MHz, 325 pieces each, in some 44 s):
  62 ms of samples, some 75 ms of the driver's retune in which none come.
  So a pass of 430–440 MHz is some 0.8 s, of 902–928 MHz some 1.9 s, of
  the whole tuner some 2 minutes. While it sweeps the stream's time
  follows the clock (`SweepClock`), so the pass's time on the screen and
  the wall clock of the events after a sweep are true; found on the
  device — the first build counted samples alone, and said 0.4 s a pass.
- A signal shorter than a piece's 50 ms, or between its visits, is seen
  only by chance: the max hold gathers what the passes caught.
- The receiver's spike on each piece's centre is filled from its
  neighbours, and a real carrier exactly there with it.
- The gain is the same over the whole range; an overload in one piece is
  only in that piece.
- Nothing is kept between runs; nothing of a sweep goes to the database.

Known limits of the novelty detector as built (the log's part):

- Only with the event database: without one (a recording, the generator
  without `--db`) nothing is judged, and `n` says so.
- It learns from the first run of a build that has it: events of earlier
  builds have no verdict and teach nothing, and where those runs
  listened is not known. The first marks come on the second day of
  listening at the same hours (30 minutes before a frequency's time of
  day is known); `scripts/novelty-yesterday.py` makes a check's
  database "yesterday" to see them at once.
- An event is judged when it ends: one still on has no mark, and a
  carrier that never ends is never judged nor learnt.
- A signal is new only some 15 kHz away from anything heard at that time
  of day on the days before (5 kHz cells, 5 kHz around them): on a busy
  grid like the LPD's 25 kHz, a new transmitter on a busy channel's
  neighbour is usual.
- A real signal one detector frame long (under 15 ms) never counts.
- What an overload splashes over the band is heard there too: it makes
  the band usual for that hour of the day.
- The listened band is the whole sample rate, its edges too, where the
  receiver hears less.
- A change to or from summer time moves the time of day by an hour for a
  week: within the ±1 h, but at its edge.
- A verdict is as of when its event ended; nothing judges history again.
- The strip knows this run only, like its columns: what earlier runs
  judged new is in the log's history, not on the strip.
- Neither marks an event still on: a channel's `✦` and its yellow
  column come when its event ends.

Known limits of the alerts as built:

- The rules are read at the start only: a rule written into the file
  while the app runs holds from the next start. One made with `!` holds
  at once, and asks nothing: no duration, the default level; the file
  has its keys to change, for the next start. `!` again and `R` find
  the rules whose band holds the channel's or the event's centre (the
  decision of 2026-12-03 in section 12); of two narrow rules there, or
  two wide ones, they act on both. `R`
  takes hold with the rule's next alert — a carrier on already when it
  is pressed gives none, so it is not recorded until it ends and comes
  again.
- The status line names the latest rule alone, with its count and the
  count of all; which other rules gave alerts is not shown, and alerts
  are neither kept in the database nor marked in the log (the user did
  not take the mark).
- A rule is held against an event's centre — that of its strongest
  frame so far — as channels are: a wide signal that reaches into the
  band with its centre outside it gives no alert.
- An event gives a rule's alert once, told by the detector's number for
  it; two events that join go on under the number of the one found
  first, so if only the other had given its alert, the joined one gives
  it again.
- Bright and dim, and the tone's 10 s, are counted in stream time: for a
  recording played unpaced (a snapshot) its seconds, not the clock's.
- The tone is `aplay`'s, at the loudness the device's mixer has; nothing
  in the app sets it. Without `aplay` the status line says so at the
  first alert, and no tone is tried again in that run.

Known limits of the alerts' recordings as built:

- A recording's band is fixed at its first alert: the event's centre and
  width as when the rule was met, no wider than the rule's band. A
  signal that drifts or grows later goes partly out of it; the marks are
  the events as their rules were met, not as they ended. A rule wider
  than its signals (over a whole band) still takes the splash of a burst
  keyed hard, when it has no `min_ms` to wait past the first frame.
- A recording has no length of its own: a carrier that never ends is
  recorded until the limit, a retune or the end of the stream.
- The samples come through the 8-bit ring: narrowed by 48, the steps of
  8 bits are a floor 17 dB lower than in the whole band (−68.5 dBFS with
  the generator, whose own noise is below one step). The generator's
  carrier, quantised without noise to shake it, has products all over
  the band: one lands 18 kHz below its burst at −76.7 dBFS in the
  burst's recording (the downconverter itself leaves that carrier at
  −193 dB). The RTL-SDR's samples are 8 bits from the start.
- Each event in another channel is a recording of its own, and at most
  4 run at once (a guard of the build, approved by the user on
  2026-11-20; each costs the reader a copy of every read and the
  worker its narrowing): a rule that records over a hopper's whole band
  gets the first hops' and not those that come while 4 run; the status
  line says so once a run.
- With `--iq-buffer 0` nothing is recorded (the status line says so
  once); the second before an event is what the ring still holds.
- The limit counts what is in `alerts/` at the start and what this run
  writes: files removed while it runs count until the next start.

Known limits of the channel strip as built:

- Channels are edited only in the file, and the file is read only at the
  start: nothing on the screen renames, hides or merges a channel. The
  one thing the screen does to the list is `X` twice: the channels
  without a name or `hide` and without a signal on at that moment go,
  from the file too (asked for by the user after a radio beside the
  receiver had left 98 of them; "on at that moment" rather than
  "recently" — the rubbish of an overload is recent too).
- `X` twice on the log (the user's wish, 2026-11-14) erases every ended
  event, in the database too, and every session but the one going on.
  An event that ended in the half second around the key press may stay
  in the database and not on the screen, or the other way round. The
  file does not shrink; SQLite reuses the pages.
- The receiver's spike is told by its place and width alone (peak within
  rate/1000 of the centre, no wider than rate/400 — 2.4 and 6 kHz at
  2.4 MS/s; on the user's device it is 3.5 kHz wide, 15 dB over the
  noise): a real carrier that narrow on the centre is not counted. The
  log still lists the spike as an event.
- A transmitter that overloads the receiver makes channels all over the
  band (its splash is real energy in those bins); nothing tells them
  from signals. `X` twice is the remedy for now.
- A made channel sits where its first event was: on a grid of channels
  its centre may be a kilohertz or two off the grid's.
- Two channels made for one wide signal's parts, or a channel 14 kHz wide
  for a pure carrier (the detector's width is down to the threshold), are
  the user's to mend in the file.
- The strip knows this run only: occupancy is not kept, and the events of
  earlier runs in the database are not put on it.
- Time is the stream's: nothing says what o'clock a column was.
- A retune does not change the list: the channels of every band visited
  are rows, those outside the received band dimmed.
- Rows are in the order of frequency only.
- On the device's recording (10 s of LPD433) 81 channels are made: the
  hopper's 25 kHz grid, each within a kilohertz or two of its place, and
  a dozen weak ones between grid channels (433.593, 433.618, 433.643 MHz
  — 0.2% busy each) that a person would remove. The strip there costs
  22–23% of a CM4 core.
- On the air the user tried it on 2026-11-14 with a handheld radio beside
  the receiver (PMR446), found the two kinds of sticking that were then
  fixed, and approved the result by eye; nothing was measured there.

Known limits of the Meshtastic pulse as built (5.6):

- The pulse starts with the last day of what earlier runs kept (up to
  100 000 packets): their ticks, the names their node info told, the
  times they listened. The card counts a node's packets in the last 24
  hours, or since `m` (until 2026-11-20 it counted this run's). Of what
  no run of the app got, the node's database gives each node's last time
  heard, its SNR and hops; they are taken when newer than what was heard
  here.
- Only what the node hands this app is kept: what it heard while another
  client was connected (a phone app on its API) went to that client.
  `X` twice on the pulse erases every node and all the mesh's packets,
  in the database too; on the log, the events alone. After the pulse's,
  the node's own database still knows the nodes: one heard before the
  erasing comes back as a row only when it is heard again, by its name.
- What a packet says is read for node info (the name), texts, positions,
  the device's telemetry (battery, voltage, the channel's utilisation and
  the node's own airtime) and the node's local stats; anything else is
  told by its kind ("environment" telemetry, "neighborinfo",
  "encrypted"). Compressed texts (`TEXT_MESSAGE_COMPRESSED_APP`) are
  not read; a reaction is a text of its emoji, without what it reacts to.
- The feed holds the last 200 texts (at the start those of the last week
  in the database), in the order the node heard them; `m` starts it
  afresh too. A direct message to the node is "→ this node". While a
  node is selected, the feed is its texts alone: of a quiet node only
  those among the last 200.
- A node's battery, airtime and position are the last its packets told,
  or the node's database at a connection when it tells another (then
  without a time: "2 m ago" is only for what came here). A position is
  often rounded by its sender on purpose (the channel's position
  precision): the card says by how much ("±365 m").
- The distance is from where the node itself last told it was; it has
  no GPS of its own, so without a fixed position set on the node there
  is none. The uConsole's GPS (`gpsd`, phase 8) would give one.
- `meshtasticd` hands a client the packets it kept while none was
  connected — up to 100 (`MaxMessageQueue`) — at the next connection;
  once 100 wait it drops the new ones, so of a long absence only the
  first 100 packets are seen. Their times are the node's; the pulse
  draws no dots where the app was not listening.
- Many packets on the user's air are on channels the node has no key for
  (on 2026-11-15 mostly hash 0x18, then 0x80, 0xc0, 0x99): their senders
  are rows by number, without names, until they send node info on a
  channel the node reads. Adding a channel's key is the node's setting.
- The relay of a packet is known by the last byte of its number only;
  it is named when one known node alone ends in it.
- The node's own packets measure nothing. What it makes for its clients
  alone — its device telemetry every minute and its local stats every
  15, which `meshtasticd` hands a connected client (firmware 2.7.26,
  `DeviceTelemetry.cpp`, `sendToPhoneIntervalMs`, not a setting) — is a
  dim `•` on its row, not a tick, and counts neither as heard nor among
  its packets; the card says "to this app only, not on the air" (the
  user's decision in section 12: until 2026-11-20 they were ticks,
  "telemetry to all", and the user took them for transmissions). It is
  told by the hops a packet starts with: the firmware sets `hop_start`
  only on what it transmits (`Router::send`), so the node's own packet
  without one was never sent.
- What the node sends of its own is a tick in its colour: `meshtasticd`
  tells a client every packet it queues for the air through
  `MeshService::sendToMesh` with a `QueueStatus` that carries the
  packet's number (its node info, its replies, positions, texts sent by
  another client), and hands a copy of some of them over too
  (`ccToPhone`); one number is one tick. The time is the app's, when it
  was told (the transmission follows within a second, unless the channel
  is busy). Acknowledgements go from the router itself (`sendLocal`),
  untold: on 2026-11-20 between 10:28 and 10:43 the node's own count went
  from 3 to 7 while it acknowledged texts and sent one for a phone app.
  The card gives that count, every 15 minutes, from its local stats
  (`num_packets_tx`, acknowledgements and relays too): since the count
  before, and since it started.
- The node keeps two queue statuses for a client that is not connected
  and hands them over at the next connection, undated: the app drops
  those of the first 2 s after the configuration. A packet the node
  queues in those 2 s is not a tick.
- `meshtasticd` serves one API client: a new connection closes the one
  before ("Force close previous TCP connection" in its log). The app
  connects again after 5 s, so beside a phone app on the node's API the
  two take turns; a `--snapshot` from another machine takes the user's
  connection for its seconds.
- The frequency in the header is worked out from the region, preset and
  slot the node tells (the firmware's own arithmetic, 2.7.26); the
  region table is the firmware's.
- Times are the node's clock and the app's: from another machine
  (`--mesh=HOST`) a clock that is off moves the ticks.

Known limits of the periodicity as built:

- The envelope is on or off: a carrier whose level changes without ever
  going under the detector's threshold has no period. The level of the
  channel's bins, 100 times a second, would show it; that was the other
  way offered and not taken.
- Nothing is finer than the detector's 10 ms frame: the shortest period
  seen is 20 ms, and the timing inside a burst (the bits of a keyfob) is
  not this screen's.
- A channel not being received — after a retune elsewhere — reads as
  silent, and so does the time before the app made the channel: a period
  across such a gap is weakened, not marked.
- A period near the far end of a range is seen only in the next range,
  more coarsely; one longer than 10 minutes is not seen at all.
- A hopper's channel has the hopper's revisits, not its hop rate: the
  period of a signal that moves between channels is not put together.
- Two events of one channel at once count twice in a coarse step until
  the step is full.
- Only this run: like the strip, nothing is read from the database's
  earlier events.
- The cursor only stands on the main peak; it cannot be moved to read
  another delay.

Known limits of the density as built:

- The half-life (30 s) cannot be changed from the keyboard, and nothing
  of the picture is kept between runs.
- A change of gain shifts every level: the old picture fades over a
  couple of half-lives beside the new one (`m` clears it at once).
- The level is that of a 10 ms detector frame: a burst shorter than that
  reads lower than it was.
- "busy" in the header is held against the detector's threshold as it is
  now, not as it was when the frames were counted.
- On the device it was measured on the recording (33–34% of a core at
  160×45, the spectrum's cost; gathering adds nothing measurable) and
  looked at as a text snapshot: the hopper's channels stand as columns
  over the noise. The user has seen it on the air since (2026-11-14) and
  made no remark on it.

Nothing is left of phase 3's list. Done from that list:

- The noise-floor line — the detector's floor per bin comes to the
  interface with every screen frame (`Levels`) and is drawn as the
  threshold line (the decision "The floor on the spectrum" in section 12).
- The IQ ring buffer and "save IQ" (the decision in section 12).
- The overload indicator and the count of lost samples, in the status
  line: `clip N%` is the share of samples with a part at full scale over
  the last half second (told from 0.1%, red from 1%); `lost N s` is what
  the RTL-SDR driver dropped because its queue to the app was full
  (`dropped_chunks` × the transfer's size), since the start. `--snapshot`
  prints both.
- The reference recording: `testdata/lpd433.cu8`, 0.16 s (768 kB) of the
  device's LPD433 recording, with the detector's regression tests on it —
  the 24 events it finds, the strongest burst to the frame and the
  decibel, and the clear ones on the 25 kHz grid.
- The waterfall fragment of the selected event: a spectrogram under the
  log's list, time across and frequency up, made from the ring buffer by
  the thread that also saves — one 2048-point spectrum per 0.85 ms, at
  most 512 of them, cropped to four widths of the event (40 kHz at
  least).

Known limits of what phase 3 has built so far:

- The log's time of day uses the UTC offset taken at the start: a change
  to or from summer time while the app runs is not followed.
- Without a database (a recording, the generator) the log shows stream
  time and has no history.
- The log holds the 10 000 newest events in memory; older ones are only
  in the database, and nothing in the app pages through them yet.
- The classifier label of screen 5.5 does not exist: nothing classifies.
- Samples can be saved only while the ring buffer holds them (30 s by
  default, and only since the last retune), and only by hand: an event
  nobody was watching is in the log without its samples.
- The ring buffer is 8 bits a part. A source finer than that — the
  generator, a `.cs16` or `.cf32` recording — is saved coarser than it
  was: the generator's noise is below one step, and its saved cut shows
  spurs that were not on the "air".
- A saved open event ends where the held list last saw it, not at "now".
- The picture of an event shows its first 3 s, at 0.85 ms and 1.17 kHz a
  pixel at best: a 10 ms burst is a dozen columns. It is made once, when
  the row is selected, and gone with the samples: nothing of it is kept
  with the event.
- On the air the phase was checked by the user's eye (2026-11-13, "works
  well"); nothing was measured there. The numbers of this phase — CPU,
  what the ring and the pictures cost — are from the recording played on
  the device. Whether `lost` ever leaves zero with the receiver is not
  known: the one counted reception (3 s at 433.92 MHz, 2026-11-14) lost
  nothing.
- `lost` counts what the driver dropped on its way to the app. Transfers
  the kernel or the USB bus lost before the driver are not counted by
  anyone; the measured rate (`rx`) falling below the nominal one is the
  only sign of those.

Left out of phase 2 on purpose, with where it goes:

- **Bookmark labels and the frequency plan on the spectrum** — phase 8
  with bookmarks, as section 8 says; needs the TOML config, which nothing
  has needed yet.
- **The average trace** — not built, and still to be decided whether it
  is wanted: the bars are a 0.1 s average already. (The noise-floor line
  that stood here is done in phase 3.)
- **An overload indicator and the count of dropped transfers** — done in
  phase 3, in the status line.
- **The terminal emulator's cost on the device** — not measured (the smoke
  has no window); the user reports the picture does not stutter at 10
  frames a second.
- **A short reference recording in the repository** — done in phase 3:
  `testdata/lpd433.cu8`.

How the detector works (`crates/sdr-detect`), as built:

- One pass of FFTs: 12 to a detector frame (10.24 ms at 2.4 MS/s), 10 of
  those averaged into a screen frame (102.4 ms, so 9.8 rows a second).
- The floor: the median of each of 32 segments of the spectrum, followed
  over time with a 10 s rise and a 0.5 s fall, interpolated per bin. A
  signal wider than half a segment (37 kHz) lifts it, slowly.
- An event: bins more than 8 dB above the floor, joined when closer than
  5 kHz, followed until silent for 100 ms. Its band and peak are those of
  its strongest frame. It goes on only in what touches the bins it filled
  in the last 100 ms and is within 40 dB of its strongest frame. (Until
  2026-11-14 it was matched against every bin it had ever touched: a
  transmitter beside the receiver splashed over the whole band, and its
  event then lived on for minutes in every weak carrier left in that
  width — found by the user on the air, 111 s and 510 s in their
  database.)
- A carrier keyed inside an FFT block splashes over the whole band; what
  is weaker than a signal of the same frame by 10 dB + 20 dB per decade of
  bins is dropped as its splash. This hides weak signals next to a strong
  one while it is on.
- Known limits: a signal that fades or grows by more than 40 dB without
  a pause becomes two events; the width is measured down to the threshold, so a strong
  pure tone reads ~10 kHz wide (the window's skirts); a signal that never
  ends is one open event forever.

On the device's recording (`capture-433.cu8`, 10 s) it finds 915 events
(824 while an event was matched against every bin it had ever touched;
which 91 were split off was not looked at one by one):
most are 40–50 ms long and ~9 kHz wide, exactly on the 25 kHz LPD grid
over some 66 channels — a frequency hopper nobody had noticed on the
waterfall. 90 are one bin for one frame at 8–10.5 dB above the floor: more
than Gaussian noise gives at this threshold, so either the edges of weak
bursts or noise that is not Gaussian. Decided (section 12): the log hides them with a
filter, the threshold stays.

What phase 3 started from: `SpectrumFrame`s at 10 a second from any
source; 100 ms frames average a short burst down (a 10 ms burst reads
10 dB low), so the detector will likely want its own, faster frames from
the same `Analyzer` — measure on the CM4 first.
