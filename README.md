# SDR Viewer

A console app that watches the air through an RTL-SDR receiver and shows
what a person would otherwise miss: when, where and how often something
was transmitted. It runs on Linux, on a Mac and on Windows with an
RTL-SDR on USB ([which ones](#supported-devices)), and was made for the
[ClockworkPi uConsole](https://www.clockworkpi.com/uconsole) with the
HackerGadgets AIO V2 board.

- **See the band**: the spectrum and the waterfall, tuned from the
  keyboard; a panorama that sweeps a range wider than the receiver's.
- **See what happened**: every signal detected goes to a log and a
  database, with its picture and its samples; each channel's occupancy
  over time, its period, how often each frequency was at each level.
- **Be told**: alerts on your rules, with a tone and a recording of the
  signal; a mark on what was not there before at that time of day.
- **Read it**: sensors, remotes and car tyres (`rtl_433`), aircraft
  (ADS-B, the app's own decoder) and their messages (ACARS, VDL Mode 2), ships (AIS),
  radio amateurs' packets
  (APRS), pagers (POCSAG), weather balloons (radiosondes), the broadcast
  stations' names and texts (RDS).
- **Hear it**: AM, narrow FM and broadcast FM, with a squelch.
- **Know where it is**: aircraft, ships, stations and Meshtastic nodes on
  an offline map of the world, with their distances when there is a GPS.
- **Watch a Meshtastic network**: every node's packets on one time axis,
  its texts, battery and position.

It works on recordings too, and on a built-in signal generator, without a
receiver. It transmits nothing.

![The spectrum and the waterfall of a busy 433 MHz band](docs/screenshots/spectrum.png)

## Screenshots

A frequency hopper on the 433 MHz LPD channels, recorded from the air,
and the built-in generator for the rest
([scripts/screenshots.sh](scripts/screenshots.sh) makes them again).

| | |
|---|---|
| ![The channel strip](docs/screenshots/channels.png) | ![The periodicity of a channel](docs/screenshots/periodicity.png) |
| **2 Channels** — the channels one can listen to, how busy each was every second, its period | **3 Periodicity** — how a channel repeats: here every 801 ms |
| ![The spectral density](docs/screenshots/density.png) | ![The signal log with the picture of an event](docs/screenshots/log.png) |
| **4 Density** — how often each frequency was at each level | **5 Log** — every signal detected, and the picture of the one selected |
| ![The panorama sweeping 430–440 MHz](docs/screenshots/panorama.png) | ![The decoders: aircraft, their altitudes, speeds and distances](docs/screenshots/decoders.png) |
| **7 Panorama** — a sweep wider than the receiver's band | **8 Decoders** — the devices of the band's decoder, here aircraft (ADS-B), with distances from the GPS |

![The map: aircraft with their vectors and trails, and the GPS fix, over New York](docs/screenshots/map.png)

**`v`, the map** — the sources that told where they are, where each goes and was, the colour its altitude; the GPS fix and the cities. The traffic is made up, over New York.

## Supported devices

**Receivers**: the USB ones with an RTL2832U chip and a Rafael Micro
tuner, R820T, R820T2 or R828D — most "RTL-SDR" sticks sold today. They
hear 24–1766 MHz.

| Receiver | |
|---|---|
| RTL2838 stick with an R820T | tried on a Mac and on Linux |
| HackerGadgets AIO V2, the uConsole's board (R820T) | tried; the app was made on it |
| RTL-SDR Blog V3, V4, V4 Lite; NooElec's and other sticks with these tuners | the driver knows them, not tried; short waves, which the V3 and V4 can receive, the app does not tune to |
| sticks with another tuner (E4000, FC0012, FC0013, FC2580) | no |
| HackRF, Airspy, SDRplay, LimeSDR and other SDRs | not live; [their recordings](#run) play |

**Computers**:

| Computer | How |
|---|---|
| ClockworkPi uConsole (CM4) | the `arm64` package; tried |
| Raspberry Pi and other 64-bit ARM with Linux | the `arm64` package, or its static binary; not tried on others than the uConsole |
| PC with Linux, x86-64 | the `amd64` package, or its static binary; tried, an Atom N450 netbook is enough |
| Mac, Apple silicon, macOS 11 or later | the archive; tried |
| Mac, Intel | from source; not tried |
| PC with Windows 10 or later, x86-64 | the zip; its decoders and sound are checked, the receiver has not been tried yet |
| 32-bit systems | no build |

The receiver needs a USB port of 480 Mbit/s (USB 2.0 High Speed).

**Beside them**, when there is one: any GPS that `gpsd` reads, for the
[distances](#gps), and a Meshtastic radio run by `meshtasticd`, for the
[pulse](#6-meshtastic).

## Install

### On a Mac

Any RTL2832U receiver on USB works as it is plugged in: macOS has no
driver of its own for it, so there is none to install or to remove. The
archive of a [release](https://github.com/dmitryweiner/sdr-viewer/releases)
is for Apple silicon, macOS 11 or later (not every release has one: then
build it from source, below):

```sh
tar -xzf sdr-viewer_*_macos-arm64.tar.gz
cd sdr-viewer_*_macos-arm64
xattr -d com.apple.quarantine sdr-viewer decoders.sh   # when a browser downloaded it
mkdir -p ~/.local/bin && cp sdr-viewer ~/.local/bin/
sdr-viewer --center 433.92M --gain 30
```

The binary has no Apple developer's signature, so macOS refuses one that
came through a browser until `xattr` takes its quarantine off ("No such
xattr" says there was none). `~/.local/bin` is to be on the `PATH`
(`export PATH=~/.local/bin:$PATH` in `~/.zshrc`).

From source — on an Intel Mac too, which has not been tried — with
[Rust](https://rustup.rs) and Xcode's command line tools (`xcode-select --install`):

```sh
git clone https://github.com/dmitryweiner/sdr-viewer && cd sdr-viewer
cargo install --path crates/sdr-viewer     # into ~/.cargo/bin
```

The app itself needs nothing more. What it runs when it is there:

| For | Program | How to get it |
|---|---|---|
| listening, the alerts' tone | sox | `brew install sox` |
| ISM sensors, remotes, tyres | rtl_433 | `brew install rtl_433` |
| APRS | direwolf | `brew install direwolf` |
| RDS, pagers, ships, radiosondes, airliners' messages | redsea, multimon-ng, AIS-catcher, rs41mod, acarsdec, dumpvdl2 | `./decoders.sh` (in the sources `scripts/decoders.sh`): not in Homebrew, it builds them into `~/.local/bin`, with what the build needs from Homebrew |
| aircraft (ADS-B) | — | the app's own |
| distances, with a USB GPS | gpsd | `brew install gpsd`; without a GPS no distances are told |

Use a terminal with 24-bit colour, 79 columns by 20 rows or more: iTerm2, WezTerm, Ghostty and kitty
have it, Apple's Terminal only since macOS 26. `scripts/term-check.sh`
shows what yours draws. For a long watch keep the Mac awake: `caffeinate
-i sdr-viewer …`.

There is no LoRa radio on a Mac: the Meshtastic pulse (screen 6) shows a
node on the network, `--mesh=HOST`.

### On Debian, Ubuntu and their kin

The package of a [release](https://github.com/dmitryweiner/sdr-viewer/releases),
for x86-64 (`amd64`) or 64-bit ARM (`arm64`, Raspberry Pi OS among them):

```sh
sudo apt install ./sdr-viewer_*_amd64.deb
```

The receiver works as it is plugged in, with no reboot: Linux takes it as
a TV tuner, and the app takes it from that driver when it starts (plug it
in anew to watch TV with it). Along with the app apt installs what it
recommends — `rtl-433`, `direwolf` and `multimon-ng` for the decoders,
`alsa-utils` for the sound: some 60 MB on a fresh Ubuntu, as `rtl-433`
brings other receivers' libraries (`--no-install-recommends`: none of
them). `gpsd` and `meshtasticd` are yours to add. For the broadcast
stations' names (RDS), the ships (AIS), the radiosondes and the airliners'
messages (ACARS, VDL Mode 2), which Debian has no decoders for:

```sh
/usr/share/sdr-viewer/decoders.sh      # builds redsea, AIS-catcher, rs41mod, acarsdec and dumpvdl2 into ~/.local/bin
```

It asks for the password to install what the build needs. If it made
`~/.local/bin`, log in again so that the shell finds it.

A slow machine is enough: a netbook of 2010 (Atom N450) keeps up, on
about one of its two threads with a decoder running. The made-up signals
of `--demo` cost it more than the air and run slower than time there.
With other programs busy give it `--rate 1.2M` (see [Listening](#listening)).

### On Windows

Windows 10 or later, x86-64. From a
[release](https://github.com/dmitryweiner/sdr-viewer/releases) take
`sdr-viewer_*_windows-x64.zip` and unpack it where it is to stay; there
is nothing to install.

Windows takes the receiver for a TV tuner, so it is given another driver,
WinUSB, once — as for every SDR program:

1. Plug the receiver in and start [Zadig](https://zadig.akeo.ie).
2. *Options → List All Devices*, and choose `Bulk-In, Interface
   (Interface 0)`, or `RTL2838UHIDIR`: its USB ID is `0BDA 2838` or
   `0BDA 2832`. Not another device: it would lose its own driver.
3. Choose `WinUSB` at the right of the arrow, and *Replace Driver* (or
   *Install Driver*).

On another USB port Windows may want it once more. Then, in
[Windows Terminal](https://aka.ms/terminal) (Windows 11 has it; the old
console window draws slower and has fewer characters), in the app's
folder:

```powershell
.\sdr-viewer --center 433.92M --gain 30
powershell -ExecutionPolicy Bypass -File decoders.ps1    # the decoders, once
```

The program has no signature, so Windows may ask once whether to run it:
*More info → Run anyway*. Sound and the alerts' tone need nothing more.
`decoders.ps1` fetches rtl_433 (sensors, remotes, tyres), AIS-catcher
(ships), direwolf (APRS) and multimon-ng (pagers) from their own releases
into the folder `decoders` beside the app; one on the `PATH` does too.
Aircraft (ADS-B) are decoded by the app itself. What Windows does not
have:

- **RDS**, the broadcast stations' names, the **radiosondes**,
  **ACARS** and **VDL Mode 2**: redsea, rs41mod, acarsdec and dumpvdl2 have
  no build for it;
- **APRS without a sound output**: direwolf does not start where there is
  none, though it plays nothing;
- the LoRa radio: the Meshtastic pulse (screen 6) shows a node on the
  network, `--mesh=HOST`; and `gpsd`, so distances are told only with
  another machine's, `--gps HOST`.

What the app keeps is in `%LOCALAPPDATA%\sdr-viewer` (the database, the
saved samples) and `%APPDATA%\sdr-viewer` (the channels, the alerts):
the places told below as `~/.local/share` and `~/.config`.

From source, with [Rust](https://rustup.rs) and Visual Studio's C++ build
tools: `cargo install --path crates/sdr-viewer`.

### On the uConsole

The `arm64` package, as above. The AIO V2's modules have no power until
something switches them on: [docs/hardware.md](docs/hardware.md) tells
how on the device the app was made on, and what its USB hub needed; for
another one begin with the [hardware check](docs/hardware-check.md).

### On another Linux

The binary in the package is static and runs on any Linux of its
architecture: take it out, or build it (`cargo install --path
crates/sdr-viewer`, with a C compiler). In a desktop session the receiver
opens as it is; over ssh or on a console it needs the package's udev
rule, which lets the `plugdev` group open it, or `sudo`.

### Between releases

The newest code is built from the sources, as told above for each system.

## Run

```sh
sdr-viewer                                   # the RTL-SDR, at 433.92 MHz
sdr-viewer --center 100M --gain 10           # tuned elsewhere, its gain set
sdr-viewer --demo                            # no receiver: made-up signals
sdr-viewer capture.cu8 --rate 2.4M --center 433.92M          # a recording
sdr-viewer --help
```

(From the sources without installing: `cargo run --release --` in place
of `sdr-viewer`.) Without a recording or `--demo` the app opens the first
RTL-SDR, and says so when there is none: it never shows made-up signals
unasked. `--demo` is the built-in signal generator — an aircraft called
`DEMO1`, two stations, a pager and more, none of them on the air. The
source is named at the left end of the status line: `rtl-sdr r820t,
29.7 dB`, or `generator`. The receiver is driven by the pure-Rust
`rtl-sdr-rs`; no `librtlsdr` is needed.

Recordings: raw interleaved IQ as `rtl_sdr` writes it (`.cu8`, also `.raw`
and `.bin`), or `.cs8`, `.cs16`, `.cf32`; `--format` names it otherwise,
`--loop` plays it again and again.

A cheap receiver's crystal may be off by 100 millionths and more: all it
hears is then seen beside its true frequency, 45 kHz at 446 MHz. `--ppm`
takes that into account, for as long as the app runs:

```sh
sdr-viewer --ppm 100                         # the crystal is 100 ppm fast
```

The number is by how much the crystal is fast (slow: with a minus), as
`rtl_fm -p` takes it. Where there are GSM 900 base stations,
[scripts/crystal-ppm.py](scripts/crystal-ppm.py) (Python with numpy, and
`rtl_sdr`) measures it by them in a minute, to some tenths. Elsewhere tune
to a station whose frequency you know: the true one less the one it is seen
at, over the true one, times a million (446.00625 seen at 445.961: 101).
Give the receiver some minutes to warm up first. `rtl_test -p` measures
against the computer's clock, and on a Mac was 50 ppm wrong. What was kept before stays at the
frequencies it was seen at: the app's old channels go with `X` twice on
[screen 2](#2-channels), and the [usual](#what-is-new) signals, or
everything is new for a week, with `X` twice on the [log](#5-log).

When the receiver does not open, the app says why:

| It says | What to do |
|---|---|
| `none is connected` | look for it with `lsusb`, on a Mac with `ioreg -p IOUSB`, on Windows in the Device Manager; try another port or cable, or no hub |
| `it is in use` | another program receives with it — another `sdr-viewer`, `rtl_tcp`, an SDR app: one at a time can |
| `it is on a port of 12 Mbit/s or less` | its samples need a faster port |
| `it has not the WinUSB driver` | on Windows, Zadig: see [On Windows](#on-windows) |
| `permission denied` | on Linux, the udev rule: see [On another Linux](#on-another-linux) |

### Keys everywhere

| Key | What |
|---|---|
| `1`–`8`, `Tab` `Shift+Tab` | switch screens, walk them |
| `l` | listen (see [Listening](#listening)): to the selected channel or event, at the panorama's cursor, elsewhere at the spectrum's; again: silence |
| `f` | type a frequency in MHz: `433.92` (or `433,92`); another unit by its letter: `144800k`, `1.09G`; one beyond the tuner's 24–1766 MHz is refused. The screen stays, for the new band; on the panorama a range may be typed too (`430-440`), and a frequency ends the sweep |
| `g` `G` `A` | the receiver's gain: up, down a step of the tuner, automatic |
| `?` | the open screen's keys |
| `Esc` | put away the help, the cursor or the selection; say no to a question. It never quits |
| `q` | quit |

The letters work in a Russian and a Hebrew keyboard layout too, by the
place of the key.

What went wrong, what was done and what the app asks before it erases
stand whole above the status line, over the screen's last rows, until the
next key.

### The status line

The status line at the bottom names the source, its frequency and the rate
samples arrive at — yellow, with the rate they should, when that is over 5%
less: samples are lost, or the machine is too slow. Beside it, only when there is something to tell: `clip 2.4%` —
the share of samples at full scale, the receiver is overloaded (yellow
from 0.1%, red from 1%: lower the gain with `G`); `lost 0.05 s` — samples
the receiver delivered and the app did not take in time, since the start.
In a narrow terminal the rate goes first; an error, `clip` and `lost` stay.

## Screens

### 1 Spectrum

The spectrum of the band received, with its max hold, over the waterfall.
Under the spectrum are the round frequencies, each right of its tick; left
of the waterfall, how long ago its rows were.

| Key | What |
|---|---|
| `←` `→` | move a frequency cursor (`Shift` — faster, `Esc` puts it away); from the edge it goes on: zoomed in, in the next part of the band, and from the band's own edge in the band beside, on the same frequency |
| `Enter` | tune to the cursor |
| `d` | `rtl_433` hears around the cursor (see [Decoders](#8-decoders)) |
| `[` `]` | tune down, up by half of what is visible |
| `+` `-` | zoom in, out (up to ×16) around the cursor |
| `M` | the sound's modulation: chosen by itself (auto), NFM, AM, WFM, USB, LSB, CW |
| `,` `.` | tune the sound by 50 Hz down, up, the cursor with it: its frequency over the spectrum is told to 10 Hz |
| `Space` | pause |
| `m` | reset max hold |

At the right end of the header is the name of the band the middle of the
view is in — `airband`, `amateur 2 m`, `marine VHF`, `PMR446`,
`ISM 433 / LPD` — and when the cursor has crossed into another band, that
band's name stands beside the cursor's frequency. The names come from a
table in the app (ITU Region 1 as commonly used, `crates/sdr-core/src/bands.rs`):
a hint, not a licence — national plans differ, and between the bands it
knows the app says nothing.

The dotted line over the noise is the detector's threshold, 8 dB above the
noise floor it follows: a bar that crosses it becomes an event in the log.
The header says how far above that floor the peak, or the cursor, is.

### 2 Channels

The channel strip (`2`) answers "what is there to listen to here, and what
happened while I wasn't looking?". It lists the channels of the band
received that can be listened to: AM, narrow FM, a sideband, Morse, and
broadcast stations. The rest is found and counted all the same — the header
says how much of it carries data and how much is not told —, and `a` shows
it. A channel you named, or one with an alert of its own, is always there.

One row per channel, the lowest frequency at the top, and all rows on one
time axis with now at the right. A column is a second; the bar in it is
the share of that second the channel was busy, and the shortest burst
still leaves the lowest bar. On the right: the channel's period when it
repeats for sure (see [Periodicity](#3-periodicity)), the share of the
shown time the channel was busy, and how long it has been quiet (`now`
while a signal is on). Before the name, `!` marks a channel with an alert on its band,
`!R` one whose alert records (see [Alerts](#alerts)), and a yellow `✦` one that
had something new in the 4 hours the strip keeps; the columns it was new
in are yellow (see [What is new](#what-is-new)).

After the name is what the channel carries: `NFM`, `AM`, `USB`, `LSB` or
`CW` when it can be listened to in that mode, `data` when it cannot, and
`?` until that is told. It is told of the samples of a signal that lasts a
second or more. One second of a voice is a guess, `NFM?`, and has a row at
once; another that agrees makes it sure, and only then is the channel kept
in the file. Short bursts, bare carriers — a radio keyed without a word is
one — and signals wider than a voice's channel stay `?`. With
`--iq-buffer 0` nothing can be told, and every channel is shown. Broadcast
stations (`WFM`) are found by the spectrum, a row each, and go by the name
they tell by RDS once it is received (it takes `redsea`, see
[RDS](#broadcast-stations-rds)).

```
 3 channels · 4 data, 63 not told (a) · 1 with new · 1 s a column · the last 34 s · l listens
!R  LPD 17       ?    ····▂····▂····▂····▂····▂····▂····  5.00 s  6.0%   4 s
  ✦ 433.700 MHz  AM   ····████████████████████··········           59%  10 s
    434.100 MHz  NFM  ······················▄███████████           34%   now
```

| Key | What |
|---|---|
| `↑` `↓` `PgUp` `PgDn` `Home` `End` | select a channel (`Esc` lets go) |
| `+` `-` | fewer, more seconds to a column: 1, 10, 60, 300 |
| `l` | listen to the selected channel: the spectrum opens with the cursor on it (see [Listening](#listening)); on the channel listened to, silence |
| `a` | every channel of the band, or only those to listen to again |
| `n` | only the channels with something new (`✦`), whatever they carry, or not |
| `Enter` | show the selected channel on the spectrum, the cursor on it. The receiver is retuned only when its band does not hold the channel, and then beside it: on the band's very centre is the receiver's own spike |
| `d` | `rtl_433` hears around the selected channel (see [Decoders](#8-decoders)) |
| `!` | an alert on the selected channel; again, none (see [Alerts](#alerts)) |
| `R` `R` | its alert records (it asks once); `R` once, it records no more |
| `X` `X` | let go of the channels the app made in this band, shown or not (it asks once): from the strip and from the file; those with a name or `hide` stay, and so do those with a signal on at that moment, and other bands' |

The last 4 hours of this run are remembered.

A transmitter in the same room overloads the receiver, and its harmonics
fill the band with rows of their own. While that lasts only the strongest
signal is told what it carries, so the harmonics are among what is not
shown; a fixed lower gain (`--gain 10`) helps.

The receiver's own spike — a few bins wide, exactly on the centre
frequency — is not counted: it is not on the air, and would sit on a
channel tuned to exactly. A real carrier that narrow,
exactly on the centre, is not counted either while it is there: tune a
little aside to watch it.

### 3 Periodicity

The periodicity screen (`3`) answers "does this signal repeat, and with
what period?" for the channel selected on the strip (the selection is one
for both screens, but here `↑` `↓` go through every channel of the band:
sensors and remotes are what repeats). At the top is the channel's envelope — when it was on,
now at the right, like its row of the strip. Under it is how like itself
that envelope is after a delay (its autocorrelation): delay runs across,
and a peak at 2.04 s says that what was on is on again 2.04 s later. The
cursor stands on the main peak — the shortest of the strongest — and
names it; the line above lists it with its strength, the share of the
signal that came again after that time, and then the other periods found
(a rhythm inside the rhythm), without their multiples.

| Key | What |
|---|---|
| `↑` `↓` `PgUp` `PgDn` `Home` `End` | select a channel (`Esc` lets go) |
| `+` `-` | shorter, longer delays: up to 1 s, 10 s, 60 s, 10 min |
| `Enter` | show the selected channel on the spectrum, as on the strip |

The envelope is made of the detector's events, so it is on or off in
10 ms steps, and is six times as long as the longest delay shown: delays
up to 10 s are looked for in the last minute, delays up to 10 min in the
last hour, in steps of half a second. A range shows the period the
channel has in it until `+` or `-` chooses another. Periods are read only
out of an envelope long enough (6 s for the two short ranges, 30 s and
5 min for the long ones), and the strip tells a period only from 60%
strength: two bursts are not yet a rhythm. A carrier that never goes off
has no period here — its level is not looked at — and a channel that was
not being received reads as silent.

### 4 Density

The spectral density (`4`) answers "which frequencies are busy at all?":
frequency runs across and level up, as on the spectrum, and a point is the
brighter, the more of the time the signal was at that level. The noise is
a bright band at the bottom, a carrier a bright spot above it, and a short
burst that an eye on the waterfall misses stays as a faint mark over its
frequency. Brightness grows with the logarithm of the share of time: from
one hundredth of a second in a hundred seconds to "always". The picture
forgets: what happened 30 s ago weighs half of what happens now. It is
gathered from the start, whichever screen is open.

The band, the zoom, the cursor and the scale are the spectrum's, and so
are its keys. With the cursor on, the header tells how much of the time
the frequency under it was above the detector's threshold (`busy 4.1%`).
`m` starts the picture afresh; `Space` holds it still.

### 5 Log

The signal log (`5`) has one row per signal the detector found: when it
began, how long it lasted, where, how wide, how strong, and after that
who sent it when a decoder read it (`Toyota d78481b0`: a message of
screen 8 that began within 100 ms of when the event began, in its band
or within 10 kHz of it; earlier runs' too, with the database). A signal
on the band's very centre is lost in the receiver's own spike there, an
event that lasts as long as the reception: to see the sensors of 433.92
MHz as events of their own, receive off it (`--center 434.2M`; `rtl_433`
still hears 433.92):

| Key | What |
|---|---|
| `↑` `↓` `PgUp` `PgDn` `Home` `End` | select an event; the list holds still until `Esc`, and the event's picture appears under it |
| `+` `-` | raise, lower the level above the noise below which events are hidden (10 dB at the start); hidden events are kept |
| `s` | sort by time, level, duration, frequency |
| `n` | only the new events (`✦`, see [What is new](#what-is-new)), or all again |
| `Enter` | show the selected event's frequency on the spectrum, as on the strip |
| `w` | write the selected event's IQ samples to a file |
| `!` | an alert on the selected event's band; again, none (see [Alerts](#alerts)) |
| `X` `X` | erase the log (it asks once): every ended event, those of earlier runs too, and with a database from the database as well; the events on now stay |

The picture of the selected event is a small spectrogram made of its
samples: time runs across, from 50 ms before the event to 50 ms after it
(of a long one, the first 3 s), frequency runs up, four widths of the
event and at least 40 kHz; `▲` marks where the event begins and ends. It
needs the samples to be still held (see [Saving an event's samples](#saving-an-events-samples)), like
saving.

### 6 Meshtastic

The Meshtastic pulse (`6`) answers "is my mesh network alive?". It
talks to `meshtasticd` over its API (TCP port 4403) — `--mesh` on the
same machine, `--mesh=HOST[:PORT]` on another; the app transmits nothing
itself. `meshtasticd`, with a LoRa radio of its own, is to run first:
while it does not answer, the pulse says so, gives the command that
starts it where that is this machine's to do (`systemctl`, or the
`scripts/lora.sh` beside the app, which powers the uConsole's radio too),
and connects by itself once it is up.

One row per node the daemon knows or that was heard in the last day —
the node itself first, then the last heard — with its short and long
name, a tick for each of its packets on one time axis of the wall clock
(those of earlier runs too, from the database, before the node answers),
and on the right how long ago it was last heard (`heard`), and the SNR, RSSI
and hops of its last packet. The axis is on top: what a column stands
for (a minute at first), the time of day, and now at the right edge. The
columns begin on whole minutes (or whatever a column stands for), so at
a minute a column the whole pulse steps left once a minute; `+` makes a
column 30 or 10 s, and it moves faster. A dot is a column the app was
listening in and heard nothing from that node; where there is no dot
the app was not connected. Ticks there are what `meshtasticd` kept for
it meanwhile: at most 100 packets, the first ones — after that it drops
what it hears (`ToPhone queue is full, drop packet` in its log), so a
gap there is not silence.

The node never hears itself. On its own row a tick (in its colour) is a
packet of its own it queued for the air — its node info, a reply, a
text another client sent through it — as `meshtasticd` tells the app;
its acknowledgements go untold. A dim `•` is what `meshtasticd` handed
the app alone, over the API — the node's own telemetry, about every
minute: it was not on the air. The node's card adds its own count of
what it sent on the air, acknowledgements too, which it tells every 15
minutes. `meshtasticd` serves one client at a time: a phone app on the
node's API and the pulse take turns.
The card counts a node's packets in the last 24 hours, or since `m`, and
tells what the node last told of itself: its battery (or "powered"),
voltage, how busy the channel is and its own airtime; where it is (to
the metre or, when its sender rounded it, "±365 m"), and how far that is
from us while the GPS has a fix (see [GPS](#gps)), else from where the
node itself is, when it has told that.
Under the list are the last texts of every channel the node reads, the
newest last — those of the last week in the database too:
`09:59  HG1 → all · MediumFast  the gate is open`. While a node is
selected, they are its texts alone.
Packets on a channel the node has no key for count too: their header is
in the clear. The selected node's card names its id, hardware and role,
and tells its last packet: what it was, to whom, on which channel (or the
channel's hash, without a key), how it arrived and which node relayed it
last.

| Key | What |
|---|---|
| `↑` `↓` `PgUp` `PgDn` `Home` `End` | select a node (`Esc` lets go) |
| `v` | the nodes on a map, or the list (see [The map](#the-map)): on the map the arrows move it (Shift: a view), `PgUp` `PgDn` select, `c` fits every source once, `F` always (again: no more) |
| `+` `-` | less, more time to a column: 10 s, 30 s, 1 m, 5 m, 15 m, 1 h; on the map, closer and further |
| `s` | sort by the last heard, or by hops: the fewest first (0 is heard directly), the unknown last |
| `a` | only the nodes heard in the last 15 minutes, or all |
| `m` | start the list afresh: only the nodes heard from now on, and their packets, as if the app had started now (nothing is forgotten; names stay known) |
| `X` `X` | erase every node (it asks once): the list, the ticks, the texts, and the mesh's packets in the database too. The moment is kept: after a new connection or start only the nodes heard again come back, by their names |

The node itself stays on top whatever is chosen; under the rows a line
tells what the list shows when it is not everything.

`--mesh` alone opens no receiver, and the screens of the receiver say so;
with a recording or `--rtlsdr` both run.

```sh
sdr-viewer --mesh                                      # meshtasticd on this machine
sdr-viewer --mesh=192.168.1.20                         # another machine's
```

### 7 Panorama

The panorama (`7`) answers "where is anything at all?" over a
range wider than the receiver's 2.4 MHz: the sweep tunes to one piece of
it after another — 1.92 MHz each, the middle of the band, heard for 50
ms after 5 ms to settle; an RTL-SDR's retune takes some 75 ms more, so
a piece is some 135 ms — and goes over the range again and again. On
top is the max hold of every pass so far, under it a row of how busy
each frequency was (the share of the pieces in which it was 10 dB over
that piece's floor: `·` never, `░` `▒` `▓` `█` up to always), under that
the passes as a waterfall, the newest on top, two passes to a row. The
header says the range, the pass, how long a pass takes, and at the
cursor its frequency, max hold and how busy.

The sweep is a mode of its own: while it runs, the detector, the log,
the channel strip, the alerts and the novelty detector stand still (the
status line says `sweeping` in place of the frequency) — a tenth of a
second of each band would make only fragments of events — and the
receiver's band is not counted as listened to. It sweeps the band of the
table around the frequency being received (430–440 MHz around 433.92),
one typed with `f`, one stepped to with `[` `]`, or `--sweep LOW-HIGH`
from the start; the header names a band of the table. A new range while
it sweeps is swept at once. A recording cannot be swept: it cannot be
retuned. Only this run is kept, in memory.

| Key | What |
|---|---|
| `Space` | sweep the range; again, stop and listen where the receiver was before |
| `f` | a range too: `430-440` in MHz, or with units (`430M-440M`, `1.2G-1.3G`) |
| `[` `]` | the band of the table before, after — those at least 1 MHz wide, as far as the tuner reaches — and after the highest the tuner's whole 24–1766 MHz |
| `←` `→` | move the cursor (`Shift`: faster; `Esc` puts it away) |
| `Enter` | the sweep stops, the spectrum shows the cursor's frequency |
| `m` | start the picture afresh |

```sh
sdr-viewer --sweep 430M-440M                 # 6 pieces: some 0.8 s a pass
sdr-viewer --sweep 24M-1766M                 # the whole tuner: some 2 minutes
sdr-viewer --demo --sweep 430M-440M --snapshot 160x45 --screen 7 --secs 10
```

The receiver's own spike, on the centre of every piece, is filled from
the bins beside it: a real carrier that narrow exactly there is lost
too.

### 8 Decoders

The decoders' screen (`8`) answers "what exactly is being sent?". The
app hands [`rtl_433`](https://github.com/merbanan/rtl_433) — which knows
hundreds of sensors, remotes and meters — the samples it receives: only
one program can open the RTL-SDR. `rtl_433` hears a window of 250 kHz,
the width it takes by itself, cut out of the band and narrowed: around
433.92 MHz while the band holds it (`--rtl433 FREQ` names another: 315M
or 915M for North America's sensors), otherwise around the band's
middle; `d` on the spectrum, the density or the channel strip moves it to the
cursor or the selected channel (as long as the band holds it there). It
runs whenever the app receives, unless `--no-rtl433`, and needs
`rtl_433` installed (see [Install](#install); the screen says how when it is
missing). While the panorama sweeps it hears nothing, like the detector.

One row a device, by its id — for what `rtl_433` reads, its model too: a tick for each message on the wall
clock's axis, now at the right, how long ago it was last heard, how many
messages in the last day and what its last one said, short (`23.4°C
61% batt ok`). A transmitter's copies of one transmission — a remote
sends its code five times a press — are one message, and so is one
transmission two of `rtl_433`'s decoders read as two models. A car's
tyres' pressure sensors are one row: sensors of one model heard within
a minute whose ids differ in the last three digits alone
(`Hyundai-VDO 413468·· ×4`), its feed naming each tyre. Under the rows the
latest messages with their frequency, level and every field, of the
selected device alone while one is — each whole, a long one (a page)
wrapped under its text. With the event database (see [The
event database](#the-event-database)) every message is kept for 7 days and the screen starts
with the last day of them; erasing the log (`X` `X` on screen 5) leaves
them, `X` `X` here erases them.

The screen — its rows, its feed and its map — shows the messages of one
decoder, the one that hears the band the receiver is tuned to: ships at 162
MHz, aircraft at 1090. The others' are kept, and are there again when their
band is (`[` `]`).

| Key | What |
|---|---|
| `↑` `↓` `PgUp` `PgDn` `Home` `End` | select a device (`Esc` lets go) |
| `v` | the devices on a map, or the list (see [The map](#the-map)): on the map the arrows move it (Shift: a view), `PgUp` `PgDn` select, `c` fits every source once, `F` always (again: no more), `t` hides and shows where they were |
| `[` `]` | tune to the decoders' next band down or up, round: RDS (100 MHz), ACARS (130.94 MHz), VDL Mode 2 (137.1125 MHz), APRS (300 kHz above `--aprs`), AIS (162 MHz), POCSAG (300 kHz above `--pocsag`), a radiosonde (300 kHz above `--sonde`), `rtl_433` (300 kHz above `--rtl433`, its window put back there), ADS-B (1090 MHz) — beside a channel, so the receiver's spike is not on it |
| `+` `-` | less, more time to a column: 10 s, 30 s, 1 m, 5 m, 15 m, 1 h; on the map, closer and further |
| `X` `X` | erase the devices of the decoder on the screen (it asks once): the rows, the feed, and with a database its messages there too; the other decoders' stay. What is decoded from then on is caught afresh. The log's events stay |

The built-in generator has a remote at 433.95 MHz, pressed every 7 s
from 3.5 s on, which `rtl_433` reads as a `Generic-Remote`:

```sh
sdr-viewer --demo --snapshot 160x45 --screen 8 --secs 12   # its two presses
```

#### Aircraft: ADS-B

Tuned to 1090 MHz (`f 1090M`, `--center 1090M`; the band's
centre within a tenth of the rate of it, at 2 MS/s or more), the
decoders' screen hears aircraft instead: the app's own decoder of Mode
S extended squitters reads the whole band, and `rtl_433` is silent
there. A row an aircraft, by its address (`738de0`), says what its
frames told, each as last told: the callsign, the barometric altitude,
the speed and track over the ground (or the airspeed and heading), the
climb, and the position, from an even and an odd frame within 10 s, and
how far it is while the GPS has a fix (see [GPS](#gps)). The messages are
kept like `rtl_433`'s. ADS-B is decoded with `--no-rtl433` too. The
generator has an aircraft at 1090 MHz, `DEMO1`, four frames a second:

```sh
sdr-viewer --demo --center 1090M --snapshot 160x45 --screen 8 --secs 5
```

An aircraft wants an antenna for 1090 MHz and a sky the walls do not
hide: with an ordinary antenna indoors, two minutes brought no frame.

#### Ships: AIS

Tuned to 162 MHz (`f 162M`, `--center 162M`: both channels,
161.975 and 162.025 MHz, in the band, at a multiple of 96 kS/s — 2.4
MS/s is), the screen hears ships through
[AIS-catcher](https://github.com/jvde-github/AIS-catcher) (see
"Install"). The app narrows the band to 96 kS/s around 162 MHz and serves it to AIS-catcher
as an rtl_tcp server on this machine; AIS-catcher sends each message
back as a datagram, and shares nothing with aiscatcher.org (`-X off`).
A row a ship, by its MMSI: its name, speed, course, heading, status and
position as last told. AIS-catcher decodes blocks of 1.4 s, so a ship
shows up to 1.4 s after it called, and its messages have no place in
the samples: they are of when they came, and mark no event of the log.
Kept like `rtl_433`'s. Within reach of a port a minute at 162 MHz (gain
40 dB) brought 214 messages of 44 ships:

```sh
sdr-viewer air-162.cu8 --rate 2.4M --center 162M --snapshot 160x45 --screen 8 --secs 60
```

#### Radio amateurs' packets: APRS

With the APRS channel in the band — 144.800 MHz, Europe's,
Africa's and the Middle East's, or another named with `--aprs FREQ`
(`--aprs 144.39M` in North America) — at a multiple of 24 kS/s, as 2.4
MS/s is, the screen hears radio amateurs' packets through [direwolf](https://github.com/wb2osz/direwolf)
(see [Install](#install)). The app narrows the channel to 24 kS/s,
takes the receiver's own offset out, demodulates FM and hands direwolf
the sound; direwolf's own network ports stay off. A row a station, by
its callsign (an object or an item by its name): speed, course,
altitude and comment, the position; in the feed also the path the
packet came by and the station's software. A packet shows as soon as it
ends. The generator has a station at 144.8 MHz, `N0CALL-9`, beaconing
every 10 s from 2.5 s:

```sh
sdr-viewer --demo --center 144.8M --snapshot 160x45 --screen 8 --secs 15
```

#### Pagers: POCSAG

With the pager's channel in the band — 166.350 MHz, or
another named with `--pocsag FREQ` — the screen hears its pages through
[multimon-ng](https://github.com/EliasOenal/multimon-ng) (see
"Install"). The app narrows the channel to 24 kS/s,
demodulates FM, lets the channel's own offset go and hands multimon-ng
the sound at its 22 050 S/s; every rate, 512, 1200 and 2400 baud, is
listened for. A row a pager's address: its last page's text (a page
with none is a tone). Pages are of when they came. multimon-ng reads a
codeword of zeros as a page to an address under 8: those are left out.
Pages are people's messages; receiving them is subject to the law of
where you are. A network's channel is local: the panorama's peaks with
how busy each was (`--snapshot --screen 7`) show what comes and goes,
and `scripts/find-pagers.py` tells which of them are pagers. On one
network 30 minutes brought 21 pages to some seven addresses. The
generator pages `1234567` every 10 s from 1.5 s:

```sh
sdr-viewer --demo --center 166.35M --snapshot 160x45 --screen 8 --secs 12
```

#### Airliners' messages: ACARS

With 131.550 MHz in the band, the channel the whole world uses, at a
multiple of 12 kS/s, as 2.4 MS/s is, the screen hears the short messages
airliners and their companies exchange, through
[acarsdec](https://github.com/f00b4r0/acarsdec) (see
[Install](#install)). It is given the whole band and hears every channel
it holds of the eleven known from 130.025 to 131.850 MHz at once: at
130.94 MHz (`f 130.94M`, `--center 130.94M`) all of them. A row an
aircraft, by its registration: its flight, the text of its last message,
the message's label, `from ground` when it was sent to it, the route when
it is told, and the altitude and place when the text is a position report
libacars reads (ADS-C). Many messages have no text: a label alone, as `Q0`,
the test of the link. A near aircraft is read on several channels at once:
the loudest is told. Messages are of when they came. Airliners go over to
VDL Mode 2, so there may be little: an antenna that sees the sky helps.
They are others' messages: receiving them is subject to the law of where
you are. The generator has an aircraft at 131.725 MHz, `N738DE`, every 10 s
from 2 s:

```sh
sdr-viewer --demo --center 130.94M --snapshot 160x45 --screen 8 --secs 5
```

#### Airliners' messages: VDL Mode 2

The digital link airliners go over to from ACARS's old channels. With the
channels from 136.650 to 136.975 MHz in the band, at a multiple of 600
kS/s, as 2.4 MS/s is (`f 137.1M`, `--center 137.1M`), the screen hears ten
of them at once through [dumpvdl2](https://github.com/szpajder/dumpvdl2)
(see [Install](#install)): the app narrows the band to 600 kS/s and
resamples it to the 420 dumpvdl2 takes. A row an aircraft, by its address
as ADS-B's (`738de0`): its flight, registration and the text of its last
message, as ACARS goes over this link too; a controller's message by its
elements; where it is and the airport it goes to, when it comes to a
ground station. A ground station that calls all has a row of its own, with
its airports: hearing one tells that the link is in reach. Frames that only
keep the link up are not told. `X` on this screen, the rows and the feed are
of VDL2 alone, as of every decoder. The generator has an aircraft at
136.975 MHz every 5 s from 1 s:

```sh
sdr-viewer --demo --center 137.1M --snapshot 160x45 --screen 8 --secs 8
```

#### Weather balloons: radiosondes

With a radiosonde's channel in the band — 405.300 MHz, or another named
with `--sonde FREQ`: every weather station's balloons have a frequency of
their own in 400.15–406 MHz, which [SondeHub](https://sondehub.org) knows
— at a multiple of 48 kS/s, as 2.4 MS/s is, the screen hears Vaisala's
RS41, the sonde most of the world's stations fly, through rs41mod of
[rs1729/RS](https://github.com/rs1729/RS) (see [Install](#install)). A row
a sonde, by its serial number: its height, climb, the speed and direction
it drifts with the wind, the temperature and the humidity — from up to a
minute after it is first heard: the sensors' settings come in pieces — and
its position, on the map too (`v`), and how far it is while the GPS has a
fix. A sonde sends a frame a second for some two hours, up to 30 km and
back; one of each ten is told and kept, at the moment it came. They fly
twice a day, begun about an hour before 00 and 12 UTC. A receiver up to 5
kHz off is followed (12 parts per million); one further off wants the
frequency where the spectrum shows the sonde in `--sonde`. The generator
has a sonde at 405.3 MHz, `SDR00001`:

```sh
sdr-viewer --demo --center 405.6M --snapshot 160x45 --screen 8 --secs 12
```

#### Broadcast stations: RDS

Tuned to the FM broadcast band (87.5–108 MHz, `f 101M`,
`--center 101M`), the screen hears what its stations send beside their
programme through [redsea](https://github.com/windytan/redsea) (see
"Install"). The app goes round the band's stations: a
spectrum of the band shows where they are (the mean power within 50 kHz
of each point of a 50 kHz raster, 6 dB over the band's median, the
strongest within 100 kHz: an FM station's power is its carrier's,
whatever it plays), and each is heard in turn — narrowed to 171 kS/s,
redsea's own rate, FM-demodulated and handed to a redsea of its own —
until its name and RadioText are read: 4 s for a station with no RDS,
3 s for one that sends its name alone, 12 s at most; then the band is
looked at again. A row a transmitter, by its frequency (its PI is its
id): its name, programme type and RadioText. A visit is one message,
kept when it says something new or a minute after the station's last.
Broadcast transmitters near by are strong: there, at gain 15 a third of
the samples were at full scale; at `--gain 1` none, and 20 s at 101 MHz
read five stations:

```sh
sdr-viewer fm-101.cu8 --rate 2.4M --center 101M --snapshot 160x45 --screen 8 --secs 20
```

The generator has two stations: `SDR DEMO` at 99.6 MHz with a
RadioText and `SDR NEWS` at 100.4 MHz with its name alone
(`--demo --center 100M`).

### The map

`v` on the pulse (6) and on the decoders (8) shows, in place of the list,
the nodes, aircraft, ships and APRS stations that told where they are, and
our GPS fix (`⊕ here`): a node `●` (the one the app talks to `◉`), an
aircraft `▲` and a radiosonde `○`, a ship `◆`, an APRS station `■`, each
named beside it, dimmed when its position is old (15 minutes for a node, 5
for the decoders). A source that moves has a light blue line ahead of it to
where it will be at its speed: in half a minute an aircraft or a radiosonde,
in 5 minutes a ship, an APRS station or a node — the faster, the longer, and
never shorter than a dash; one that stands, or was heard long ago, has none.
An aircraft or a radiosonde is in the colour of its altitude, red at 0 over
yellow to green at 10 km and above, as the scale at the bottom shows; one
that told no altitude is blue. A dimmer line is where what flies was in the
last hour and a ship in the last day, earlier runs of the app included, each
piece in the colour of the altitude there; it breaks where the source was
not heard for 5 minutes (a ship for 30). `t` turns these trails off and on
(on screen 8).

The land is filled and the sea dark, with the cities:
the larger, the further out they show (at the closest every one of some
50 000 people), no name over another. The map is fitted to every source
and the fix once, the first time there is a source (at least 200 km across
when one of them flies), and stands still from then on: the sources move on it, and `v` twice opens it where it was
left (on screen 8 every decoder has a map of its own). `c` fits it once
more. `F` turns the automatic scale on — `auto` beside the map's scale —
and it is fitted all the time, until `F` again, an arrow, `+` or `-`.
`+` and `-` go closer and further around the selected source, or around
the fix. The arrows move the map, a tenth of the view (with Shift a whole
view); from then on `+` and `-` are around its middle. `PgUp` and `PgDn`
select
the source before or after, in the list's order, `Esc` lets go; `v`
again is the list. Under the map the latest messages keep a size of
their own — a quarter of the screen on screen 8, between 3 and 10
lines — so the map does not jump as they come. The scale is at the bottom
left, with how many sources are out of sight and how many of the list
told no position. The map is compiled in — the whole world, offline,
1.7 MB of the binary: Natural Earth's 1:10m land, minor islands and
populated places (public domain, <https://www.naturalearthdata.com>),
packed by `scripts/make-map.py`. The generator's aircraft (`--demo --center
1090M`) and APRS station (`--demo --center 144.8M`) are over New York, so the
map has something to show without a receiver.

## Listening

`l` listens at the cursor — in the middle of the view when there is
none — to the headphones or the speaker; the sound follows the cursor,
and after a retune (`Enter`, `[` `]`, `f`) it is where the cursor goes, the
middle; after `Enter` on another screen, on the signal shown. `l` again is
silence, on every screen.
The channel listened to is marked under the spectrum (`━▲━`) and named
on the status line of every screen: `♪ NFM 433.92000 MHz`.

On the [channels' screen](#2-channels) `l` listens to the selected channel,
in the mode it was told to be sent in, and shows it on the spectrum. The
receiver is retuned only when its band does not hold the channel whole. Back
there, `l` on another channel moves the sound to it, and on the same one is
silence.

The mode is chosen by itself (`♪ auto NFM …`): at first it is the band's —
broadcast FM (WFM) in 87.5–108 MHz, AM in the airband (118–137 MHz), narrow
FM (NFM) elsewhere — and after a second of a transmission the one it is
sent in: NFM, AM, USB, LSB or CW, a sideband and Morse tuned to as well.
A transmission shorter than a second, a carrier without a voice and data
change nothing, nor is anything judged in the broadcast band. `M` chooses
by hand: auto → NFM → AM → WFM → USB → LSB → CW → auto. Listening afresh,
or at another frequency, begins with the band's again.

A single sideband (USB, LSB) has no carrier to find it by: put the cursor
beside the voice — below it for USB, above for LSB — and bring it to its
own pitch with `,` and `.`, 50 Hz a press; the frequency, over the
spectrum and on the status line, is told to ten hertz. The amateurs use USB above 10 MHz (28, 50, 144
and 432 MHz), CB some of both. Morse (CW) tuned to exactly is a tone of
700 Hz.

| Mode | The channel | The sound |
|---|---|---|
| NFM | ±10 kHz heard, its offset let go: a channel a few kHz off the cursor is heard whole | voice's band; 5 kHz of deviation is 0.7 of full scale |
| AM | the same | the envelope over the carrier's level (an AGC), voice's band |
| WFM | ±80 kHz | the programme de-emphasised (50 µs; the Americas' stations use 75, a little brighter here), mono |
| USB, LSB | 300 to 2 800 Hz above the frequency, or below it; the other sideband is not heard | the voice, levelled by its own strength (an AGC) |
| CW | ±200 Hz | a tone of 700 Hz, higher or lower with the tuning, levelled the same |

NFM and AM have a squelch, the detector's: the sound is on while the
channel has a bin over the detector's threshold — the dotted line — that
is neither the splash of a stronger signal keyed beside it nor the
receiver's own spike on the centre, and a quarter of a second after.
Nothing to set: what the spectrum shows over the line is heard. On auto
every mode but WFM has it; chosen by hand, USB, LSB
and CW have none, like WFM: between the voices is the noise. The
receiver's own spike on the band's centre is a tone in CW there: listen
beside the middle. The
volume is the system's.

The sound goes to `aplay` (`alsa-utils`), or to sox's `play` where there
is no `aplay` (a Mac), 16-bit at 48 kHz; neither installed, the status
line says so. On Windows the app plays it itself. The sound is half a second late, so that it does not break
off when the machine is busy for a moment. While the panorama sweeps, nothing is heard. On a CM4 the
app takes some 6 points of a core more while it listens to NFM, 13 to
WFM.

When the sound breaks off, look first at what else keeps the processor
busy (`top`). On a slow machine halve the band: `--rate 1.2M` takes a
quarter less of the processor, and a netbook of 2010 then plays without a
break even with another program at full load. Ships (AIS) and aircraft
(ADS-B) want the 2.4 MS/s.

Around 433 and 868 MHz there is little to listen to: sensors and remotes
send bursts of some hundredths of a second, and with the squelch shut
between them the sound is clicks, not a voice cut up. `8` decodes them.

## Alerts

A rule says what is worth an alert: a band the signal's centre is in, how
long it must have been on, how far its peak stands above the noise. The
moment an event meets a rule — while it is still on — the status line
says so, red: the rule's name and how many alerts it gave
(`! gate ×3`, or `! gate ×3 of 5` when other rules gave some too), bright
for 10 s, then dim. A tone, two short beeps, plays through the speaker
(with `aplay`, or sox's `play` where there is none, on Windows by the
app itself; without either the status line says so): at most once in 10 s a rule, so a rule over a busy
band does not beep without end. An event gives a rule's alert once,
however long it goes on.

With a receiver the rules are in `sdr-viewer/alerts.toml` under
`$XDG_CONFIG_HOME` or `~/.config`, on Windows `%APPDATA%` (`--alerts FILE` elsewhere — and for a
recording or the generator, which have none otherwise; `--no-alerts`
reads none). A file that is not there is made, with this example in its
comments:

```toml
record_limit_mb = 2000 # what the alerts' recordings may take, all together

[[alert]]
name = "gate"          # optional; without it the alert shows the frequency
from_mhz = 433.9       # the band the signal's centre must be in;
to_mhz = 434.0         # or freq_mhz = 433.95 with width_khz = 100
min_ms = 1000          # optional: on for at least this long (0)
min_db = 20            # optional: its peak this far above the noise (10)
record = true          # optional: record the signal (false)
```

A rule with `record = true` records what meets it: the signal's own
band, not the whole 2.4 MHz, nor more than the rule's — moved to zero and
narrowed to at least two and a half times the signal's width, 50 kS/s
for a narrow one (a 200 kHz recording a second against 4.8 MB) — from a second before the event (the
samples held in memory, see [Saving an event's samples](#saving-an-events-samples)) to a second
after it ends. The next alert of the same rule in that band while it
runs goes into the same recording. The recordings go to `alerts/` in the
directory where `w` saves (`--iq-dir`), as SigMF pairs of `ci16_le`
samples, each alert marked with the event as it was when its rule was
met; when one is done the status line says so. Once they take
`record_limit_mb` together (counting those already there), no new one is
made and the status line says `recordings full`; nothing is ever
deleted — the files are yours. The app plays one back as it would any
recording:

```sh
sdr-viewer ~/.local/share/sdr-viewer/iq/alerts/20261120T143012.250Z_433.475MHz.sigmf-data \
  --format cs16 --rate 50k --center 433.475M
```

`!` on the channel strip makes a rule for the selected channel (by its
name, or its frequency); in the log, for the selected event's band (at
least 10 kHz wide). It holds at once, and goes to the end of the file
with every key written, ready to be changed: `min_ms = 0`, `min_db = 10`,
`record = false`.

A channel, or an event, has the rules whose band holds its centre — its
own, or one made in the log for a band a little off the channel's, or one
written over a whole band. `!` on it then removes them instead of making
another, from the file too, whatever their keys say: first those that
watch no other channel; a rule over a wider band, which holds other
channels' centres too, only after `!` asks once (`! again removes the
alert on ISM: it watches 40 other channels too`).

On the strip, `R` twice on a channel with a rule makes it record
(`record = true` in the file: the line changed, or added); `R` once on
one that records stops it at once. A recording going on then goes on to
its end; one asked for begins with the rule's next alert, not with a
signal that is on already. The strip marks a channel that has a rule with
a red `!` before the name, `!R` when one of its rules records; a rule over
a whole band marks every channel in it. `R` acts on the same rules as
`!`: those that watch no other channel, or else the wider ones.

Apart from what `!` and `R` do — a rule's `[[alert]]` table added or
removed, its `record` line set — the app never changes the file: what
you wrote stays as it is, byte for byte, comments too. Edit it while the
app is not running, or your changes hold only from the next start. A rule that does not read —
a key mistyped too — stops the app at the start with what is wrong.

## What is new

With the [event database](#the-event-database) the app learns what is usual on each
frequency at each time of day, and the log marks with a yellow `✦` an
event that was not: one on a frequency where, on the days before, in the
same hour of the day (±1 h), the app listened and heard nothing. The
header counts them (`3 new`); `n` shows them alone. The channel strip
marks such an event's channel with `✦` and draws the columns it was in
yellow, for as long as it keeps them (4 hours of this run); its header
counts the channels (`2 with new`), and its `n` leaves only those. Until the app has
listened at a frequency at that time of day for 30 minutes in all on the
days before, the frequency is learning and nothing there is marked: the
first marks come on the second day of listening at the same hours.

What counts is an event at least 10 dB above the floor and longer than
one detector frame (10 ms): one frame of that level is mostly noise. The
receiver's own spike on the centre of the band does not count. Signals
within some 5 kHz of each other are on one frequency. What is usual is the
week the database keeps; `X` `X` on the log erases it with the events, and
the app learns afresh. An event is judged when it ends, so one still on
has no mark yet.

To see it without waiting a day, on a database of a check (never your own
`events.db`): `scripts/novelty-yesterday.py test.db` moves what it holds a
day back and makes every band listened to 40 minutes long; the next run
with `--db test.db` within an hour of the same time of day marks what the
first did not hear.

## Saving an event's samples

The app holds the last 30 s of samples in memory (`--iq-buffer SECS`;
2 bytes a sample, 144 MB at 2.4 MS/s; `0` holds none), so an event can be
saved after it was seen: `w` on a selected row of the log writes its
samples, with 50 ms before and after, as a [SigMF](https://sigmf.org) pair
of files into `sdr-viewer/iq` under `$XDG_DATA_HOME` or `~/.local/share`
— on Windows `%LOCALAPPDATA%` — (`--iq-dir DIR` elsewhere):

```
20261112T170451.250Z_433.925MHz.sigmf-data   # cu8, the whole received band
20261112T170451.250Z_433.925MHz.sigmf-meta   # rate, frequency, time; the event as an annotation
```

The name is when the event began (UTC) and its centre; for a recording or
the generator, which do not run by the wall clock, the time in the stream
(`at-12.345s_…`). The data file is what `rtl_sdr` would have written, so
`rtl_433 -r`, `inspectrum` or `sdr-viewer FILE --format cu8` read it.

Only what is still held can be saved: an event older than the buffer, one
from before a retune, or one of an earlier run in the log's history has no
samples. A source finer than 8 bits (a `.cs16` or `.cf32` recording, the
generator) is saved in 8.

## GPS

The app asks `gpsd` on the same machine for where it is
(`--gps HOST[:PORT]` another one, `--no-gps` none), and asks again every
5 s while there is none: start `gpsd`, or power the GPS, whenever you
like. Once it has told a fix, the status line says `GPS 3D·7` — a 3D
fix of seven satellites —, `GPS no fix`, or `GPS silent` when it has
told nothing for 5 s; before that it says nothing. While there is a
fix, the Meshtastic card measures a node's distance from it, and the
decoders' screen tells how far an aircraft, a ship or an APRS station
is right after its name (`DEMO1  1.1 km away  12000 ft …`). Without
`gpsd` the app works as it does without a GPS.

A machine without a clock of its own, or a network, may start with the
wrong time. The session's first fix holds the clock against the GPS's
time: when they are more than 10 s apart the status line says so
("this machine's clock is 8 d behind the GPS: the session's times are
the GPS's"), and the session's times — its events and messages in the
database, the log, the decoders' screen, saved samples — are the GPS's
from then on, those before moved with them. The system's clock is not
changed, and the Meshtastic pulse keeps the node's times. A snapshot asks `gpsd`
only when given `--gps`, and waits up to 3 s for its fix:

```sh
sdr-viewer --demo --center 1090M --snapshot 160x45 --screen 8 --secs 5 --gps localhost
```

## The files it keeps

### The channels file

A channel is made by itself where a signal is found that is in none: for
an event at least 10 dB above the noise, as wide as the event, at least
10 kHz and at most 600 (500 are made in a run at most; then a new one takes
the place of one with nothing to hear, silent for the longest). Once it is
told how it can be listened to, it is that wide, where it is heard, and
with a receiver it is kept in `sdr-viewer/channels.toml` under `$XDG_CONFIG_HOME` or `~/.config`,
on Windows `%APPDATA%` (`--channels FILE` elsewhere — and for a recording or the generator, which
keep none otherwise; `--no-channels` reads and writes no file). The file
is yours to edit:

```toml
[[channel]]
name = "LPD 17"      # optional; without it the row shows the frequency
freq_mhz = 433.475   # the centre
width_khz = 12.5
mode = "NFM"         # optional: NFM, AM, WFM, USB, LSB or CW, as told
hide = true          # optional: no row, and no new channel made there
```

The app reads the file when it starts, adds new channels to its end, and
writes `mode` into those it made itself: your channels, names, order and
comments stay as they are. A channel with a `mode` is on the strip at once
at the next start. Edit it while
the app is not running, or your changes show only at the next start. To
get rid of a row — the receiver's own spike at the centre frequency, say —
hide the channel instead of removing it, or it is made again. `X` pressed
twice on the strip removes the band's channels that have neither a name nor
`hide` and no signal on at that moment — after a transmitter beside the
receiver has left dozens of them; give a name to what is to stay. A file that
does not read as TOML stops the app at the start with the line that is
wrong; it is never overwritten.

### The event database

With a receiver every detected event is also kept in a SQLite file:
`sdr-viewer/events.db` under `$XDG_DATA_HOME`, or under `~/.local/share`,
on Windows under `%LOCALAPPDATA%`;
with `--mesh` every packet the node hands the app is kept in the same
file. `--db FILE` names another file — and keeps the events of a recording
or of the generator too, which are not kept otherwise; `--no-db` keeps
nothing. Events and packets are written once a second; events still on
when the app quits are ended there and written. What is older than 7 days
is deleted when the app starts. A file this build has brought up to date
(the mesh's tables were added to it, and when it was erased) is refused
by older builds: they say so, and run with `--no-db`. The novelty
detector's layout (4) is such a change too, and so is the decoders'
(5).

With a database the log shows the local date and time of day instead of
the time in the stream, and starts with what earlier runs found in the
last 7 days (up to the 10 000 newest).

```sh
sqlite3 ~/.local/share/sdr-viewer/events.db "
  SELECT datetime(start_unix_ms / 1000, 'unixepoch', 'localtime'),
         duration_us / 1000 AS ms, round(peak_hz / 1e6, 3) AS mhz,
         round(above_floor_db, 1) AS db
  FROM events ORDER BY start_unix_ms DESC LIMIT 20"
```

`sessions` has one row per run (when it began, the source, its frequency
and rate); `events` has the session, the wall-clock start (the session's
start plus the time in the stream), the duration, the band, the peak and
its level above the noise floor, and whether it was new (`novelty`: 2 new,
1 usual, 0 learning, NULL not judged — weak, one frame, the spike, or
found before the novelty detector). `listened` has the bands the app
listened to and when, Unix milliseconds (`until_unix_ms` moves on while it
listens); `heard` the judged events as the detector keeps them: the
10-minute bucket each began in and the 5 kHz cells of its band.

`decoded` has what the decoders read: the session, the wall-clock start
(the session's start plus the time in the stream) and the stream's time,
the decoder (`decoder`: `rtl_433`, `ADS-B`, `AIS`, `Radiosonde`…), the device (`model`, `channel`, `device_id`), where and how strong
(`freq_hz`, `rssi_db`, `snr_db`), and the decoder's line as `rtl_433`
writes one (`json`, every field; ADS-B's, AIS-catcher's, direwolf's and
redsea's are written so). They go after 7 days, or with `X` `X` on screen 8:

```sh
sqlite3 ~/.local/share/sdr-viewer/events.db "
  SELECT datetime(start_unix_ms / 1000, 'unixepoch', 'localtime'), model,
         device_id, json_extract(json, '$.pressure_PSI') AS psi
  FROM decoded ORDER BY start_unix_ms DESC LIMIT 20"
```

The mesh's tables, times in Unix seconds: `mesh_listened` — when the app
was connected to which node (`until_s` moves on while it is);
`mesh_packets` — each packet's header (when the node heard it by its
clock, from, to, channel or its hash, number, SNR, RSSI, hops taken and
allowed, the last byte of the relay, via MQTT, made for the app alone)
and what it carried as the node decrypted it: its kind (`port`,
Meshtastic's `PortNum`: 1 a text, 3 a position, 4 node info, 67
telemetry) and its `Data` message (`data`), both NULL without the
channel's key; `mesh_sent` — the packets the node queued of its own.

```sh
sqlite3 ~/.local/share/sdr-viewer/events.db "
  SELECT datetime(received_s, 'unixepoch', 'localtime'),
         printf('!%08x', from_node), port, snr, hops
  FROM mesh_packets ORDER BY received_s DESC LIMIT 20"
```

## Without a terminal

`--snapshot COLSxROWS` opens no interface: it prints the screen as text,
the strongest signals and the detected events of the first `--secs`, of a
recording, the receiver or the generator — for a script, or a look over
ssh:

```sh
sdr-viewer capture.cu8 --rate 2.4M --center 433.92M --snapshot 160x45 --secs 10
```

`--screen 2` prints the channel strip (and what each long signal was told
to carry) instead of the spectrum, `--screen 3`
the periodicity of the channel that repeats most surely, `--screen 4` the
density; `--channels FILE` gives a snapshot its channels (it adds none to
the file), `--alerts FILE` its rules, and their alerts are listed after
the events. `--screen 6` with `--mesh` prints the Meshtastic pulse after
`--secs` of the node's talk, and the packets heard; it fails when
`meshtasticd` does not answer. `--screen 7` prints the panorama after
`--secs` of sweeping (`--sweep`, or the band around `--center`), and how
many pieces it took. `--screen 8` waits for `rtl_433` to decode the
`--secs` and lists its messages in the stream's time — ADS-B's at
`--center 1090M`.

## Develop

```sh
./scripts/check.sh      # fmt + clippy + tests, the same as CI on a pull request
scripts/deb.sh TARGET   # the .deb of a release build (cargo-deb)
scripts/mac-archive.sh  # the Mac's archive of a release build
scripts/windows-archive.sh  # Windows' (in Git Bash there)
```

How the app is built and why is in [plans/PLAN.md](plans/PLAN.md), what
is not done in [plans/BACKLOG.md](plans/BACKLOG.md), the commands, the
scripts and the measured costs in [AGENTS.md](AGENTS.md).

## License

GPL-3.0-or-later, see [LICENSE](LICENSE). The map's data is Natural
Earth's, in the public domain.
