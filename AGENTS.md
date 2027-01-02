# Agents guide

SDR Viewer: a Rust TUI, made for the uConsole (CM4, aarch64) with the AIO
V2 board, and for a Mac with a USB RTL-SDR. It watches the air through an RTL-SDR and shows what a person would
miss. The agreed plan is [plans/PLAN.md](plans/PLAN.md) — read it before
changing behaviour; agreed decisions go into its section 12. Docs, UI
strings and code comments are in English; the user talks to agents in
Russian. The shared conventions are in `~/projects/CLAUDE.md` (written for
web apps: TDD, scripts, docs, license and branches apply here too).

## Where things stand

Phases of the plan (its section 14 has the detail):

| Phase | State |
|---|---|
| 0 Hardware check | done — `docs/hardware.md` |
| 1 Skeleton | done |
| 2 Spectrum and waterfall | done on the generator, recordings and the RTL-SDR |
| 3 Detector and log | done, and found working on the air on the device by the user (2026-11-13): the noise floor, the detector, the log screen, the SQLite event database (7 days kept), the log's history with wall-clock time, the detector's threshold line on the spectrum, the IQ ring buffer, the picture of the selected event and "save IQ" in the log work; the detector's regression tests on a piece of real air (`testdata/lpd433.cu8`) pass; the status line tells overload and lost samples |
| 4 Accumulators | done: the spectral density (screen 4) and the channel strip (screen 2) were tried by the user on the air on the device and approved (2026-11-14) — with what that trial asked for: the detector's stuck events fixed, the receiver's spike kept off the strip, `X` twice on the strip and on the log, the band's name in the spectrum's header. Periodicity (screen 3, and the period in the strip's rows), built as the user decided (the plan's section 12), was tried by them on the air and "works well" (2026-11-15); its tab was then moved right after the channels', which it reads (it was screen 4, the density 3) |
| 5 Meshtastic | done (2026-11-20), every part tried and approved by the user on the device. `meshtasticd` runs on the device's LoRa radio and the node is set up (`docs/hardware.md`, section 6); the user's decisions for the app are in the plan's section 12. Built: the client (`sdr-mesh`) and the pulse (`--mesh`, screen 6), tried by the user on the device (2026-11-15); what that trial asked for is built (the plan's section 12: the reminder to start `meshtasticd`, the axis on top with the time of day, the pulse stepping at once, no dots where the app was not listening, `s` `a` `m`; PR #32, merged into #31's branch) and the user found it "working great" (2026-11-20). On `main` (PR #31). The node's own row as the user decided (2026-11-20): what the node hands the app alone is a dim mark, not heard; what it sends of its own a tick in its colour, its own count of it in the card (PR #34, seen working by the user on the device, ticks too; merged). The mesh's packets in the database, as the user decided: `events.db` layout 2, on by default with `--mesh`, the pulse starting with the last day of it (PR #35, the history seen by the user on the device; merged). Texts, telemetry and positions as the user decided: the card's battery, airtime, position and distance, the feed of texts under the list; with what the user asked after seeing it on the device: `X` twice erases every node (layout 3 keeps when), and the feed has the selected node's texts alone (PR #36, "works great"; merged) |
| 6 Sweep and novelty | alerts and recording on an event done (2026-12-03), as the user decided (the plan's section 12), and checked by the user on the device ("functionality checked"): the rules of `alerts.toml`, the status line and the tone (PR #38); `!` on the strip and the log appends a rule (#39); recording the event's own band, narrowed, no wider than the rule's, with the limit and 4 at once (#40); `!` again removes a rule, `R` twice makes it record, `R` once stops it, the strip marks `!` and `!R` (#41) — all merged. The novelty detector as the user decided (2026-12-03): the log's marks (`✦`, "N new", `n`; layout 4 of `events.db`) — PR #42, merged, tried by the user on the device with `novelty-yesterday.py` ("works beautifully"; nothing new on the air yet: it needs a second day at the same hours); the strip's marks (`✦`, yellow columns, `n`) — PR #44, merged (2026-12-03); with #43 between them (a channel's alert rules found by its centre, after the user could not remove a rule made in the log). The panorama as the user decided (2026-12-03): the sweep and the screen — PR #45, merged, tried by the user on the device with the receiver ("works great"); the range keys (`f`, `[` `]`) — PR #46, merged ("works awesome"). **Phase 6 done** (2026-12-03) |
| 7 Decoders | done (started 2026-12-03, the last merged 2026-12-06): the user's decisions are in the plan's section 12 ("The decoders") — the `rtl_433` bridge on a 250 kHz window, screen 8 as devices with their ticks and a feed, the messages in `events.db` for 7 days, the log's mark; then ADS-B. The first pull request, the bridge with screen 8 in memory and `d`, is merged (PR #47). The user heard nothing decoded on the air (2026-12-04); on the same 150 s the bridge read tyres' sensors where `rtl_433` on the whole band read nothing (the recording `air-433-150s.cu8`; PR #48, merged). The messages in `events.db` (layout 5): PR #49; the log's mark: PR #50, branched from #49's — merged; ADS-B: PR #51, merged. A car's tyres as one row and a transmission two decoders read as one message, as the user decided after a morning on the air (2026-12-04): PR #52. AIS through AIS-catcher, as the user decided: PR #53, with #52 — both merged; the user tried AIS live on the device: "ships decode excellently" (2026-12-04). APRS through direwolf, as the user decided: PR #54, merged; nothing on the air at 144.800 MHz in 32 minutes, checked on the generator's station. `X` twice on screen 8, the user's ask (2026-12-04): PR #55, merged. RDS and the pagers both, in parallel, as the user decided (2026-12-04): the air searched for pagers — the panorama's snapshot lists its peaks with how busy each was, and `scripts/find-pagers.py` hands every channel of a recording to multimon-ng — PR #56, merged; RDS through redsea, every station of the band in turn — PR #57, merged (2026-12-06); the air at 101 MHz read five of Haifa's stations through the app, and six live on the device. POCSAG as the user decided (2026-12-06): a longer listen at 166.350 MHz first, then multimon-ng through the bridge on by the band, its texts kept — PR #58, with #59 (`--aprs`, `--rtl433`), merged (2026-12-06): every decoder of the plan's section 7.1 is built, and the user went on to phase 8 |
| 8 Polish | **done** at the user's word (2026-12-27); the two parts not built, bookmarks with the frequency plan and occupancy by time of day, are ideas of the backlog now. It started (2026-12-06) with sound, as the user decided (the plan's section 12, "Sound"): the spectrum's cursor heard with `l`, the band's modulation with `M` to change it, the detector's squelch, the system's volume — PR #60, checked on the device with the generator and recordings through a stand-in `aplay` (`scripts/heard.py`), the real `aplay` started there; merged (2026-12-06). GPS next, as the user chose (2026-12-06): the device set up, `gps.sh` (PR #61); in the app as the user decided (2026-12-17; the plan's section 12, "GPS in the app"): our position and the distances — the status line's `GPS 3D·7`, the mesh card's distance from our fix, screen 8's to aircraft, ships and APRS stations, after the name — PR #62; #61 and #62 merged, the interface checked by the user on the device (2026-12-17: "works"). The time without a network, in the app alone as the user decided: the session's first fix holds this machine's clock against the GPS's time and, more than 10 s off, puts the session's times right — the store's rows of it, the novelty detector's, the saved samples', the log's and screen 8's; the pulse keeps the node's — PR #63, merged (2026-12-17). The `.deb` as the user decided (2026-12-17; the plan's section 12, "The `.deb`"): amd64 and arm64, built by CI on every run and installed on its runners, a GitHub release of both on a tag `vX.Y.Z`; the decoders and the player recommended — PR #64, merged; the first release, `v0.1.0`, tagged at the user's word (2026-12-17). The user's asks of 2026-12-21 (the plan's section 12, "Screen 8's stops, the map, long messages"): `[` `]` on screen 8 through the decoders' bands and the feed's messages whole — PR #66; the map (`v` on screens 6 and 8, the crate `sdr-map` with Natural Earth compiled in), moved by the arrows a tenth of the view, its feed of a fixed size, the generator's sources over New York — PR #67; both tried by the user on the device ("everything works great") and merged (2026-12-21). README's screenshots (`scripts/screenshots.sh`) on `main`. Release `v0.1.1` tagged at the user's word (2026-12-21); the version raised to 0.1.2 (PR #68) |

**On a Mac** (2026-12-27, the user's ask;
[plans/2026-12-27-mac.md](plans/2026-12-27-mac.md)): PR #69, tried by
the user on this Mac with their receiver (RTL2838, R820T) and merged the
same day. Not told yet: what the app does when the receiver is pulled
out, or the Mac sleeps, while it receives. **On a Linux computer**
(2026-12-27; [plans/2026-12-27-linux.md](plans/2026-12-27-linux.md)):
PR #70, tried by the user on their netbook
and merged the same day. **On Windows** (2026-12-28, the user's ask;
[plans/2026-12-28-windows.md](plans/2026-12-28-windows.md)): PR #73,
checked on GitHub's Windows — the interface in its console, the four
decoders, the sound through a virtual card — and not yet with a receiver:
the user will try it on their Windows computer before the merge. **`v1.1.0` released** at the user's
word (2026-12-28; <https://github.com/dmitryweiner/sdr-viewer/releases/tag/v1.1.0>):
Windows, radiosondes, ACARS, VDL2, the map that stands still, USB, LSB and
CW, the sound's mode chosen by itself (PR #81, #82). **`v1.2.0`
released** at the user's word (2026-12-30;
<https://github.com/dmitryweiner/sdr-viewer/releases/tag/v1.2.0>;
[plans/2026-12-30-map-motion.md](plans/2026-12-30-map-motion.md)): `f` in
megahertz, the map's vectors, altitudes' colours and trails (`t`), screen 2
with only what can be heard — PR #88, its look settled by the user on
aircraft from the air. Screen 2
with only what can be heard, as the user decided
([plans/2026-12-28-channels-screen.md](plans/2026-12-28-channels-screen.md)):
each channel told what it carries (PR #84, #85), the list (PR #87), both
merged; the last step, `l` on screen 2, is PR #91 (2026-12-30), checked on
the Mac, not tried by the user yet. **`v1.0.0` released** at the user's word
(2026-12-27; <https://github.com/dmitryweiner/sdr-viewer/releases/tag/v1.0.0>),
with everything above, both `.deb`s and the Mac's archive. `v0.1.2` was released the
same day at the user's word, with both `.deb`s and no archive for a Mac:
GitHub gave no machine, and the user said not to wait.

Next: the interface, in seven steps as the user decided (2027-01-02;
[plans/2027-01-02-ui-ux.md](plans/2027-01-02-ui-ux.md)): step 1, the traps
(PR #92), step 2, reading and 79×20 (#93), and step 3, the keys, are built,
not tried by the user yet; next step 4, the hints and the wording. After them the user picks from
[plans/BACKLOG.md](plans/BACKLOG.md): every phase of the plan is done. On the uConsole a release's package is not
installed yet;
installing one on the device changes the system there
(`/usr/bin/sdr-viewer`, the udev rule; before v1.0.0 a blacklist of the
DVB driver too): ask first.
POCSAG (PR #58) wants
`--center 166.35M --gain 30` (21 pages in 30 minutes to some seven
addresses on 2026-12-06). RDS (PR #57) wants `--gain 1` in Haifa. **Being
built** (2026-12-28, the user's word;
[plans/2026-12-27-more-decoders.md](plans/2026-12-27-more-decoders.md)):
screen 8 by the band's decoder (PR #74), radiosondes (#75), ACARS (#76) and
VDL Mode 2, each on the one before; checked on the generator and on others'
recordings, not on the air: a better antenna is coming. Their cost on the
CM4 is not measured. `rtl_433` is installed on the
device (25.02) and on the Mac (25.12); AIS-catcher on the device (0.70,
its `.deb`) and on the Mac (built from source in
`~/.local/src/AIS-catcher`, the binary in `~/.local/bin`, linked from
`/opt/homebrew/bin`); direwolf on the device (Debian's 1.7) and on the
Mac (Homebrew's 1.8.1); redsea 1.3.1 built from source on both (in
`~/.local/src/redsea`; on the device `meson install`ed to
`/usr/local/bin`, on the Mac linked from `~/.local/bin` and
`/opt/homebrew/bin`, with Homebrew's liquid-dsp, meson and
nlohmann-json); multimon-ng on the device (Debian's 1.3.1, no `--json`)
and on the Mac (1.6.2 built in `~/.local/src/multimon-ng`, linked the
same way). The user allows installing whatever is needed,
on the Mac and on the device (2026-12-04).
Open questions are in the plan's section 13. SDR and LoRa stay apart
(asked again on 2026-11-20: never together).

## Commands

- `./scripts/check.sh` — `fmt --check` + `clippy -D warnings` + tests, the
  same as CI. Must pass before any work is called done.
- **Without arguments the app opens the receiver** (the user's word,
  2026-12-27) and keeps what it hears in the user's own files; `--demo`
  is the generator, never run unasked. What this file measured or
  checked "with the generator" before that date had no `--demo`, and the
  builds of then (those on the device) do not know it.
- `cargo run --release -- --demo` or `-- FILE --rate 2.4M --center 433.92M [--loop]` —
  the app on the generator, or playing a recording.
- `cargo run --release -- [--rtlsdr] --center 433.92M [--gain 30] [--rate 2.4M]`
  — receive from an RTL-SDR. Events go to
  `~/.local/share/sdr-viewer/events.db` (`--db FILE` elsewhere, and for a
  recording or the generator too; `--no-db` nowhere). The channels made
  for new signals go to `~/.config/sdr-viewer/channels.toml` (`--channels
  FILE` elsewhere, and for a recording or the generator too;
  `--no-channels` nowhere). The alerts' rules are read from
  `~/.config/sdr-viewer/alerts.toml`, made with an example when missing
  (`--alerts FILE` elsewhere, and for a recording or the generator too;
  `--no-alerts` none). On the user's
  uConsole only through `sdr-viewer-rx.sh` (see "The user's device"); on
  the Mac as it is — no script, no hub, nobody's keyboard. Checks there
  with `--db`, `--channels`, `--alerts` of their own, or the `--no-`
  ones: the files in `~/.config` and `~/.local/share` are the user's.
- `--ppm N` (a receiver alone): by how much its crystal is fast; the
  user's on the Mac wants `--ppm 100.9`. Give it in checks there, or every
  frequency is 100 ppm low.
- With any source: `--iq-buffer SECS` (30; 0 = none) is the IQ ring in
  memory, `--iq-dir DIR` (default `~/.local/share/sdr-viewer/iq`) is where
  `w` in the log saves an event's samples as SigMF.
- `cargo run --release -- [FILE … | --demo | --rtlsdr …] --snapshot 160x45 [--secs 10]`
  — no terminal: analyses the start of the stream (unpaced for files and
  the generator), prints the spectrum screen as text, the max-hold
  peaks and the detector's events. The way to look at a recording, at the air, or at the picture from
  a script. Below 79x20 it prints only "too small". `--screen 2` prints the channel strip, `--screen 3` the
  periodicity of the channel that repeats most surely (or of the first
  row), `--screen 4` the density screen instead. `--alerts FILE` lists
  the alerts of its rules after the events, and the strip marks the
  channels of their bands (`!`, `!R`).
- `SDR_SPEECH=x.wav SDR_RECORDINGS=DIR cargo test --release -p sdr-dsp
  table_ -- --ignored --nocapture` — how often each modulation is told for
  what, at 8 to 30 dB; without the variables, on a made-up voice (the
  test's comment has the formats and how a Mac makes `x.wav`).
- `cargo test --release -p sdr-core -p sdr-dsp -- --ignored --nocapture
  bench_` — cost of the generator, of the IQ ring and of the
  downconverter of an alert's recording per sample.
- `cargo run --release -- [--demo | --rtlsdr …] --sweep 430M-440M` — the panorama
  (screen 7) sweeping that range from the start; `--snapshot 160x45
  --screen 7 --secs 10` prints it after the seconds (a range by
  `--sweep`, or the band around `--center`), and its max hold's peaks
  with how busy each was (a station 100%, a pager now and then).
- `SDR_RECORDING=FILE,CENTRE,HZ cargo test --release -p sdr-viewer
  seconds_of_a_recording -- --ignored --nocapture` (MHz; `cu8` at 2.4 MS/s)
  — what is told of every second of a recording at one frequency, a tenth
  apart, a letter each: the first thing to look at when a signal is not
  told, or told wrong.
- With any source `rtl_433` (when installed) decodes a 250 kHz window of
  the band for screen 8, around `--rtl433 FREQ` (433.92M by default)
  while the band holds it; `--no-rtl433` runs none. At `--center 162M`
  AIS-catcher (when installed) decodes AIS instead, `--no-rtl433` or
  not; with the APRS channel in the band (`--aprs FREQ`, 144.8M by
  default; North America's is 144.39M) direwolf APRS (the generator's `N0CALL-9`
  every 10 s from 2.5 s); in 87.5–108 MHz redsea RDS, the band's
  stations in turn (the generator's `SDR DEMO` at 99.6 MHz and `SDR
  NEWS` at 100.4: `--center 100M`); with the pager's channel in the
  band (`--pocsag FREQ`, 166.35M by default) multimon-ng POCSAG (the
  generator pages `1234567` every 10 s from 1.5 s: `--center
  166.35M`); with the radiosonde's (`--sonde FREQ`, 405.3M by default)
  rs41mod (the generator's `SDR00001`, a frame a second: `--center
  405.6M`); with 131.550 MHz in the band acarsdec ACARS (the generator's
  `N738DE` at 131.725 MHz every 10 s from 2 s: `--center 130.94M`), with
  136.650–136.975 MHz dumpvdl2 VDL Mode 2 (its `738de0` at 136.975 MHz
  every 5 s from 1 s: `--center 137.1M`); at
  `--center 1090M` the app's own ADS-B. `--snapshot 160x45
  --screen 8 --secs 12` waits for it and lists what it decoded (the
  generator's remote: at 3.5 and 10.5 s).
- `cargo test -p sdr-decode -- --ignored --nocapture live_` — the demo
  through the bridge to the `rtl_433` installed (one message a press),
  and `testdata/tpms433.cu8`, a tyre's sensor from the air, and
  `testdata/ais162.cu8` through AIS-catcher, four ships, the
  generator's APRS station through direwolf, its two broadcast
  stations through redsea, its pager through multimon-ng, and its
  radiosonde through rs41mod, its ACARS aircraft through acarsdec
  and its VDL2 one through dumpvdl2; `cargo test -p sdr-core -- --ignored
  live_` — the generator's RDS bits through `redsea -i bits`;
  `cargo test --release -p sdr-decode -- --ignored --nocapture bench_` —
  the bridge's cost a sample (`cat` in place of `rtl_433`), and the
  listener's in each mode (`bench_listener`).
- `cargo run --release -- --mesh[=HOST[:PORT]]` — the Meshtastic pulse
  from `meshtasticd`'s API (4403); alone it opens no receiver, beside a
  file or `--rtlsdr` both run. The device's node answers the Mac too:
  `--mesh=192.168.1.246`. `--snapshot 160x45 --screen 6 --secs 20`
  prints the pulse and the packets heard, and fails without an answer
  (with the command that starts `meshtasticd`, when it is this
  machine's).
- `SDR_MESH_ADDR=192.168.1.246 cargo test -p sdr-mesh -- --ignored
  --nocapture live_` — what 15 s of a real node bring, as the client's
  updates.
- With any source, and with `--mesh` alone, the app asks this machine's
  `gpsd` (`--gps HOST[:PORT]` another, `--no-gps` none; a snapshot
  only when given `--gps`, waiting up to 3 s for the fix), again every
  5 s while there is none. Once it has told a fix the
  status line tells `GPS 3D·7` (the satellites used), `GPS no fix`, or
  `GPS silent` after 5 s without a report; with a fix the mesh card's
  distance is from it and screen 8's rows tell theirs. The session's
  first fix holds this machine's clock against the GPS's time: more
  than 10 s off (`sdr_gps::clock::TOLERANCE_MS`), the status line tells
  it ("this machine's clock is 8 d behind the GPS: the session's times
  are the GPS's") and the session's times are put right.
  `SDR_GPS_ADDR=localhost cargo test -p sdr-gps -- --ignored --nocapture
  live_` — what 10 s of a real `gpsd` bring; on the device the test
  binary is built as `bench-on-device.sh` builds one, the GPS on.

CI (`.github/workflows/ci.yml`) runs `check.sh` on Linux x86-64 on pull
requests and on `main`, and nothing else (the user's word, 2026-12-28;
[plans/2026-12-28-ci.md](plans/2026-12-28-ci.md)). Everything else is
`.github/workflows/release.yml`, on tags `v*` and by hand on any branch,
`gh workflow run release.yml --ref BRANCH`: **run it before a tag is
pushed**, and for a change that Linux's tests do not see — the decoders
(their `live_` tests), a Mac, Windows, the packages. It is `check.sh`
again; on macOS (Apple silicon)
`check.sh`, a release build and its archive (`scripts/mac-archive.sh`),
the app unpacked from it decoding the generator's remote through
Homebrew's `rtl_433`; for `aarch64` and `x86_64`, each
on a native runner, the tests and a static `…-unknown-linux-musl` release
build, its `.deb` (`scripts/deb.sh`), installed there with what it
recommends from Ubuntu's archive and run (the rule through `udevadm
verify`, no blacklist, the generator's
remote decoded by Ubuntu's `rtl_433`). On Windows (x86-64, MSVC, the C runtime in the binary)
`check.sh` in Git Bash, the zip (`scripts/windows-archive.sh`), the app
out of it with the decoders of `decoders.ps1`; and `windows-sound`, with
a virtual sound card, which a release does not wait for: the tone, and
direwolf, which needs a sound output to start. Artifacts: `sdr-viewer-aarch64` —
the binary for the device —, `sdr-viewer-x86_64`, `sdr-viewer-deb-arm64`,
`sdr-viewer-deb-amd64`, `sdr-viewer-macos-arm64` and
`sdr-viewer-windows-x64`: a branch's binary is a run by hand away.

A release: the crate's version (`[workspace.package]` in `Cargo.toml`)
is the release's; push the tag `vX.Y.Z` of it on `main`, and CI makes
the GitHub release with both packages and Windows' zip (`version.sh` refuses a tag that
is not the crate's version). It does not wait for the Mac's archive (the
user's word, 2026-12-27): `release-mac` adds that when the `mac` job has
made it; GitHub is often short of Macs and gives the job up after 15
minutes — `gh run rerun RUN --failed` then. Then raise the version on `main` at once
(0.1.0 → 0.1.1): the builds between are `X.Y.Z~git<commit time>.<sha>`,
below the release they lead to. A tag is pushed only at the user's
word. No test names the version as text (`env!("CARGO_PKG_VERSION")`):
the SigMF test did, and the raise to 0.1.1 broke it.

## Scripts

- `scripts/check.sh` — above.
- `scripts/deb.sh TARGET` — the `.deb` of the release build of TARGET
  (`aarch64-unknown-linux-musl` → `arm64`, `x86_64-…` → `amd64`) with
  cargo-deb (`cargo install cargo-deb`) from `[package.metadata.deb]` in
  `crates/sdr-viewer/Cargo.toml` and `crates/sdr-viewer/deb/` (the udev
  rule); prints its path, in `target/debian/`. The
  version is `scripts/version.sh`'s, as "A release" above says. On the Mac it packs a binary
  without stripping it: CI's artifact `sdr-viewer-aarch64` put in
  `target/aarch64-unknown-linux-musl/release/` makes one to look into
  (`brew install dpkg`: `dpkg-deb --info`, `--contents`).
- `scripts/mac-archive.sh` — the Mac's archive of the release build
  (`target/mac/sdr-viewer_VERSION_macos-arm64.tar.gz`): the binary
  stripped, its ad hoc signature proved, `decoders.sh`, README, LICENSE.
- `scripts/windows-archive.sh` — Windows' archive of the release build
  made there (`target/windows/sdr-viewer_VERSION_windows-x64.zip`), in
  Git Bash with 7-Zip: the program, `decoders.ps1`, README, LICENSE;
  fails when the C runtime is not in the program.
- `scripts/decoders.ps1 [-Dir DIR] [rtl_433|AIS-catcher|direwolf|multimon-ng]…`
  — for Windows: the decoders from their own releases, pinned by version
  and SHA-256, into `decoders\` beside itself, where the app looks before
  the `PATH`. In the zip. No `pwsh` on the Mac: CI's jobs run it.
- `scripts/version.sh` — the version of a package of this commit, for
  both of them.
- `scripts/decoders.sh [--prefix DIR] [redsea|multimon-ng|AIS-catcher|rs41mod|acarsdec|dumpvdl2]…`
  — builds the decoders Homebrew does not have, at commits pinned in it,
  into `~/.local/bin`; 30 s on this Mac. In the Mac's archive too, so it
  uses nothing else of the repository, and in the `.deb`
  (`/usr/share/sdr-viewer/`); on Debian it builds all but multimon-ng
  with apt's packages (sudo asks). A new version: raise the tag and
  the commit there, then `PATH=DIR/bin:$PATH cargo test -p sdr-decode --
  --ignored live_`, which CI's job `decoders` does on Ubuntu.
- A Windows build from the Mac, to see that it compiles: `cargo zigbuild
  --release --target x86_64-pc-windows-gnu -p sdr-viewer`, half a minute;
  what is released is CI's.
- A Linux x86-64 build from the Mac, without waiting for CI: `cargo
  zigbuild --release --target x86_64-unknown-linux-musl -p sdr-viewer`
  (`brew install zig`, `cargo install cargo-zigbuild`; installed
  2026-12-27), a minute.
- `scripts/smoke.py [--size 80x24] [--keys '12?'] [--secs 5] [-- ARGS]` —
  the release binary in a real pty: presses keys, quits with `q`, fails on
  a crash or non-zero exit, prints the CPU used and the bytes sent to the
  terminal. Enter is `\r` (`--keys $'f100M\r'`). `--bin PATH` runs a given
  binary; on the uConsole it needs only Python 3. `--words` prints the
  pieces of text the app wrote, to grep for what must be on the screen. An
  escape sequence in `--keys` is one key (`$'5\x1b[Bw'`: log, down, save
  IQ). The default keys walk all eight screens and end on the
  spectrum under the help: to measure a screen pass its digit alone
  (`--keys 1` spectrum, `2` channels, `4` density, `5` log;
  `--keys $'3\x1b[B'` periodicity with the first channel selected), and compare
  builds side by side in one sitting. Builds before PR #29 have the
  density on `3` and the periodicity on `4`, as the table below was
  measured.
- `scripts/bench-on-device.sh CRATE [FILTER]` — a crate's `bench_` tests
  built here for `aarch64-unknown-linux-musl` (linked by `rust-lld`; once:
  `rustup target add aarch64-unknown-linux-musl`) and run on the device
  in `~/sdr-viewer-check/`, twice; no receiver. The Mac's numbers do not
  scale to the CM4: measure DSP there.
- `scripts/term-check.sh` — can this terminal show truecolor, bars, half
  blocks, Braille.
- `scripts/hub-speed.sh` — for the user's device, installed there as
  `/usr/local/sbin/sdr-hub-speed` (root): `high [--while-pid PID]` powers
  the RTL-SDR (GPIO 7), puts the hub at 480M for it, waits for it on the
  bus and unbinds the kernel's DVB driver, `full`
  returns to 12M, `status`.
- `scripts/sdr-viewer-rx.sh ARGS` — on the device: `high` for as long as
  `sdr-viewer --rtlsdr ARGS` runs, then back, however the app exits; a
  running `meshtasticd` is stopped meanwhile and started again after.
- `scripts/rec-iq.sh FREQ GAIN SECS FILE` — on the device: the
  receiver's samples with `rtl_sdr`, 2.4 MS/s `cu8`, the hub at 480M
  meanwhile (the keyboard dead); refuses while `meshtasticd` runs.
  Record beside a signal, not centred on it (the receiver's spike).
- `scripts/listen-aprs.sh [--pocsag] FREQ GAIN SECS OUT` — on the
  device: `rtl_fm` into direwolf for SECS, the hub at 480M meanwhile;
  every packet's monitored and log lines to OUT. With `--pocsag`,
  `rtl_fm` at 22 050 S/s into multimon-ng (POCSAG 512, 1200, 2400,
  FLEX), each page's line with its time.
- `scripts/lora.sh on|off|status` — on the device (root for on and off;
  without it the script refuses): LoRa power (GPIO 16), the SPI1 overlay
  if missing (fails if `spidev1.0` does not come), systemd's give-up of
  an earlier crash cleared, `meshtasticd` (re)started after the power,
  waits for port 4403; `off` stops it and cuts the power.
- `scripts/gps.sh on|off|status` — on the device (root for on and off):
  GPS power (GPIO 27) and `gpsd` (re)started on `/dev/ttyS0`, read-only,
  waits 10 s for its first report; `off` stops `gpsd` and its socket and
  cuts the power; `status` — the power, `gpsd`, the fix, the time from
  the satellites, the satellites used and heard (gpsd lists none before
  it knows where they are; the GSV sentences tell them). Never starts
  `gpsd` itself.
- `scripts/hs-probe.sh` — the first 480M probe with `rtl_sdr`/`rtl_test`;
  kept as a cross-check against librtlsdr.
- `scripts/crystal-ppm.py [--gain 30] [FILE --center FREQ]` — how far off
  the receiver's crystal is, for `--ppm`: by the tones of GSM 900 base
  stations, recorded with `rtl_sdr` in a minute, or in a recording. Python 3
  with numpy. The Mac's receiver: 100.9 (2026-12-30).
- `scripts/find-pagers.py FILE --center FREQ [--above 15] [--only FREQ]
  [--text]` — pagers in a `cu8` recording: every channel that comes up
  narrowed, FM-demodulated and handed to multimon-ng (POCSAG, FLEX);
  prints per channel what decoded and the addresses, the texts only
  with `--text`. Python 3 with numpy, so on the device too.
- `scripts/heard.py [--secs 4] [--keys l] [--tones 400,1100] [--keep
  FILE] [--bin PATH] -- ARGS` — what the sound was, without a speaker:
  `smoke.py` with a stand-in `aplay` on the PATH that keeps it; prints
  its length, its level every 100 ms (the squelch is 0.00) and the
  tones asked for. Python 3 with numpy, so on the device too, where
  nothing is then played. The generator's station: `--tones
  400,1100,2900,7300 -- --demo --center 99.6M` (WFM; 0.17, 0.13, 0.075, 0.022);
  its pager: `--secs 6 -- --demo --center 166.35M` (NFM: silence, 1.7 s of the
  page from 1.5 s, silence).
- `scripts/make-air.py SPEECH.wav OUT.cu8 MODE:OFFSET[:SNR]…` — a band
  with speech on it as nfm, am, usb, lsb, and cw or a carrier, noise
  under it: what is not on the air when a check needs it (a Mac's `say`
  makes the speech). Then `scripts/heard.py --speech SPEECH.wav --pause
  0.05 --secs 13 --keys …` tells how like it the sound is: some 0.6 in the
  right mode, 0.1 in a wrong one (Auto's check, 2026-12-28). The cursor's
  first key only puts it in the middle: N steps are N + 1 arrows.
- `scripts/cut-channel.py FILE --center F [--freq F [--out DIR]]` — a
  channel's transmissions in a cu8 recording: level, overload, how far a
  voice moves the frequency; cut out for the classifier's table
  (`SDR_RECORDINGS`). Without `--freq`, the strongest signals.
- `scripts/fake-gpsd.py [--port 2948] [--at LAT,LON] [--ahead SECS]
  [--no-fix]` — a stand-in `gpsd` for checks without a GPS: a TPV and a
  SKY a second to every client, a 3D fix of 7 satellites at the place
  (by default some 1.4 km from the generator's aircraft and 1.9 km
  from its APRS station, both over New York), the clock's
  time, or `--ahead` of it (`691200`: a clock eight days behind); `--gps
  localhost:2948`. Python 3 alone. With `--ahead 691200` and a `--db` of
  its own, the app's session and events in it are eight days on.
- `scripts/fake-traffic.py DB` — writes a few made-up aircraft and ships,
  up to this moment, into a check's database (one the app made; refuses
  the user's own): vectors, altitudes and trails on screen 8's map
  without a receiver, with `--demo --center 1090M` or `162M`.
- `scripts/make-map.py DIR [--out …] [--min-people 50000]` — the map
  compiled in, `crates/sdr-map/data/world.map`, from Natural Earth's
  GeoJSON in DIR (`ne_10m_land`, `ne_10m_minor_islands`,
  `ne_10m_populated_places_simple` of
  github.com/nvkelso/natural-earth-vector); Python 3 alone. 9633 rings
  of 472 042 points and 4235 cities: 1.67 MB.
- `scripts/screenshots.sh [--recording FILE] [main|strip|panorama|decoders]`
  — README's screenshots in `docs/screenshots/`: the release binary in
  a terminal recorded by VHS (`brew install ttyd` and `brew install
  --ignore-dependencies vhs`: a plain install fails on the tap's ffmpeg
  and upgrades x265 under it first, which broke that ffmpeg once —
  2026-12-21, put back by relinking x265 4.3). The main session on the
  device's `capture-433.cu8` copied here (`--recording`), else the
  generator; the strip on a band of voices made by `say` and `make-air.py`
  (numpy); the panorama and screen 8 on the generator — with
  `fake-traffic.py`'s aircraft — beside `fake-gpsd.py`. Some 3 minutes; nothing of the user's touched.
- `scripts/novelty-yesterday.py DB [--days 1] [--listened-min 40]` —
  moves what a check's database holds back by whole days and makes every
  band listened to 40 minutes long, so the next run within an hour of
  the same time of day marks what is new at once (refuses the user's
  own `events.db`; Python 3 alone, so on the device too).

## The user's device

**Temporarily unavailable (since 2026-12-28, the user's word): check
nothing on the uConsole for now** — no ssh, no benchmarks, no live runs;
check on the Mac, and say in the pull request what is left to measure
there. Remove this note when the user says the device is back.
Waiting for it: the cost of listening to USB, LSB and CW (PR #81,
`scripts/bench-on-device.sh sdr-decode bench_listener`).

`ssh dmw@192.168.1.246` (key login; `sudo` works without a password).
Allowed without asking: read-only checks, our files in
`~/sdr-viewer-check/`, and installing `aiov2_ctl`, `rtl-sdr`,
`meshtasticd`, `gpsd`. Anything else that changes the system — ask first.
Everything found there is in `docs/hardware.md`; read its section 5 before
touching USB.

- **The hub is defective and deliberately held at 12 Mbit/s** by the user's
  udev rule; at 480M the built-in keyboard and trackball die, at 12M the
  RTL-SDR delivers nothing. Receive only through
  `~/sdr-viewer-check/sdr-viewer-rx.sh ARGS`; it switches the hub for the
  time the app runs (about 6 s each way). Tell the user before every run:
  their keyboard drops.
- Never run plain `rtl_*` tools or `sdr-viewer --rtlsdr` at 12M: they get
  no data and reset the hub.
- A new binary: make and download the branch's `sdr-viewer-aarch64` artifact
  (`gh workflow run release.yml --ref BRANCH`, then `gh run download RUN
  -n sdr-viewer-aarch64`) and `scp` it to
  `~/sdr-viewer-check/sdr-viewer`. `smoke.py` and `heard.py` there are
  PR #60's; `fakebin/aplay` there drops the sound it is given
  (`PATH=~/sdr-viewer-check/fakebin:$PATH` to measure listening without
  a sound). The user has run phase 3, the density and the channel strip on
  the air there and found them working. Saving IQ was tried there on the recording with
  `--iq-dir iq-test`, removed afterwards; the default
  `~/.local/share/sdr-viewer/iq` does not exist yet.
  Since 2026-12-21 (later) `sdr-viewer` there is PR #67's build of
  e0f8aa8 (the map moved by the arrows a tenth of the view, the feed
  under it of a fixed size; the generator's sources over New York);
  ef82777's (a quarter a step, the feed's size changing) is
  `sdr-viewer.before-feed`, and the map's first build, without the
  arrows, `sdr-viewer.before-pan`.
  That first build replaced the one before the map,
  `sdr-viewer.before-map` (measured there on the generator alone, no
  receiver).
  Before, since 2026-12-17 (later) `sdr-viewer` there was PR #63's build (the
  clock: with `fake-gpsd.py --ahead 691200` beside it, on port 2948,
  and `--db test-clock.db` — removed after — the session and its events
  were eight days on and the status line said "this machine's clock is
  8 d behind the GPS"; with the real GPS and the NTP-set clock, nothing
  was told, the fix 0.87 s late); PR #62's is `sdr-viewer.before-clock`,
  and `fake-gpsd.py` is there too. The GPS was switched off after.
  Before, `sdr-viewer` there was PR #62's build (GPS: its
  snapshots with `--gps localhost` told the AIS recording's ships'
  distances and the generator's aircraft's, the status line `GPS 3D`);
  PR #60's (`main` then) is `sdr-viewer.before-gps`. The GPS was
  switched off after (`gps.sh off`).
  Since 2026-12-06 (afternoon) `sdr-viewer` there was PR #60's build
  (sound: `heard.py` there heard the generator's station at 99.6 MHz —
  its tones at the Mac's levels — its pager at 166.35 MHz between
  silences, and `fm-101-g1.cu8`'s station, 7.5 s of sound in 7.5 s; the
  real `aplay` started with `l` and ended with the app, playing the
  squelch's silence); PR #58's is `sdr-viewer.before-sound`.
  Before, since 2026-12-06 `sdr-viewer` there was PR #58's build (POCSAG:
  the generator's page there through Debian's multimon-ng 1.3.1, the
  page of `vhf-167.cu8` through the app, and live with the receiver,
  `sdr-viewer-rx.sh --gain 30 --center 166.35M --snapshot 120x24
  --screen 8 --secs 180`, a page to 2000043 at 147.6 s — one read of
  65 536 samples lost, 0.33% of them at full scale); PR #57's is
  `sdr-viewer.before-pocsag`. `pocsag-30min.txt` there is the listen
  of 2026-12-06 (people's pages: the user's, keep it there).
  Before, since 2026-12-04 (evening) `sdr-viewer` there was PR #57's build
  (RDS: live with the receiver, `sdr-viewer-rx.sh --gain 1 --center
  101M --snapshot 150x24 --screen 8 --secs 30`, it read six stations,
  none of the samples at full scale); PR #56's (the panorama's peaks)
  is `sdr-viewer.before-rds`, and the one before it, PR #55's,
  `sdr-viewer.before-peaks`. Recordings there for them, all at
  2.4 MS/s: `fm-101-g1.cu8`, `fm-107-g1.cu8`, `fm-98-g1.cu8` (20 s of
  the FM band at gain 0.9 at 101.0, 107.0 and 98.6 MHz),
  `vhf-167.cu8` (90 s at 167.1 MHz, gain 30: the pager at 166.350
  MHz, one page), `mpx-97.8-20s.s16` (a station's MPX at 171 kS/s, for
  timing redsea), `sweep-vhf.txt`, `sweep-uhf.txt` (the panoramas of
  138–175 and 400–470 MHz) and `pagers.txt` (`find-pagers.py` over
  five recordings; the four with no pager were removed).
  Before, `sdr-viewer` there was PR #55's build (`X`
  twice on screen 8: with `--db test-x.db`, removed after, two of the
  generator's beacons kept, then `8XX` — "1 device erased"); PR #54's
  is `sdr-viewer.before-erase-decoded`.
  Before, `sdr-viewer` there was PR #54's build
  (APRS: its `--center 144.8M --snapshot --screen 8 --secs 15` there
  decoded the generator's `N0CALL-9` at 3.290 and 13.285 s with
  direwolf 1.7, no configuration left in `/tmp`); PR #53's is
  `sdr-viewer.before-aprs`. `air-144-120s.cu8` there is 120 s at
  144.800 MHz, gain 40, centred on the channel (no packet), and
  `aprs-30min.txt` what `listen-aprs.sh 144.8M 40 1800` brought: none.
  Before, `sdr-viewer` there was PR #53's build,
  with #52's (AIS: its `--snapshot --screen 8 --secs 60` of
  `air-162-60s.cu8` there read 214 messages of 44 ships); PR #52's is
  `sdr-viewer.before-ais` (cars: on a copy of the user's `events.db`,
  `test-cars.db`, removed after, screen 8 showed `413468·· ×4` and the
  others as one row each); PR #51's is `sdr-viewer.before-cars`.
  `air-162-96k.cs16` there is that minute narrowed to 96 kS/s around
  162 MHz, for AIS-catcher alone (`-r cs16 FILE -s 96000`).
  Before, `sdr-viewer` there was PR #51's build (ADS-B: its
  `--center 1090M --snapshot --screen 8` there decoded the generator's
  DEMO1); PR #50's — `main` with #49 and #50 — is
  `sdr-viewer.before-adsb`, and PR #47's is `sdr-viewer.before-decoded-db`.
  Before, `sdr-viewer` there was PR #47's build (the `rtl_433`
  bridge and screen 8: its `--snapshot --screen 8 --secs 12` there
  decoded the generator's remote at 3.501 and 10.501 s with Debian's
  `rtl_433` 25.02); PR #46's — the same code
  as `main` once it was merged (2026-12-03) — is
  `sdr-viewer.before-decoders` (the panorama's
  range: `smoke.py --keys "7]]f902-928⏎"` there with the generator
  stepped to ISM 433 and TV and took 902–928 MHz); PR #45's, with the
  sweep's clock, is `sdr-viewer.before-range` (af71e51; its generator snapshot of 430–440 MHz there:
  6 pieces, 0.4 s a pass, 3.0 s of samples in 3.0 s). Its first build
  swept on the air there with `--snapshot --screen 7`, 430–440 and
  902–928 MHz, at the user's word — the numbers are in "What costs what"
  — and was replaced; PR #44's is `sdr-viewer.before-panorama` (novelty on the
  strip: with `--db test-strip.db` made "yesterday" by
  `novelty-yesterday.py`, the recording looped showed `65 with new`, `n`
  leaving those; removed after); PR #43's is `sdr-viewer.before-strip` (a channel's
  rules by its centre: its `--snapshot --screen 2` with a rule of
  434.199 MHz, 18.8 kHz, marked the generator's 434.200 MHz channel `!`,
  the build before did not); PR #42's is `sdr-viewer.before-centre` (novelty in the
  log; its first run with `--rtlsdr` or `--mesh` brings the user's
  `events.db` to layout 4, which the older builds below then refuse —
  they run with `--no-db`). Tried there with `--db test-novelty.db`: the
  generator for 10 s, `novelty-yesterday.py` (beside it there), then
  `capture-433.cu8` looped for 15 s — 931 events new, 25 usual, 411 not
  judged; removed after; the script refused the user's own
  `events.db`. PR #41's build — the same code
  as `main` once #40 and #41 were merged (2026-12-03) — is
  `sdr-viewer.before-novelty` (`!` again and
  `R`: tried there with the generator, `--alerts test-toggle.toml` and
  `--iq-dir iq-test` — `!` and `R R` on the burst's channel wrote
  `record = true` and its next bursts were recorded at 50 kS/s; `R` and
  `!` again left the file with its header alone; removed after); PR
  #40's first build is `sdr-viewer.before-toggle` (recording on
  an alert: tried there on `capture-433.cu8` with `--iq-dir iq-test` and
  a rule on 433.475 MHz — a file per return of the hopper, read back
  with `--format cs16 --rate 50k`; removed after); PR #39's is
  `sdr-viewer.before-recording` (`!` on the
  strip, tried there with the generator and `--alerts test-key.toml`:
  the rule appended, the file removed after); PR #38's is
  `sdr-viewer.before-key` (alerts: its
  first run with `--rtlsdr` makes `~/.config/sdr-viewer/alerts.toml`
  with the example; with the generator and a rule on its burst it showed
  `! burst ×1` and `aplay` played without a word against it); PR #36's,
  with `X` twice on the pulse and the selected node's feed (its first
  run brings `events.db` to layout 3), is `sdr-viewer.before-alerts`;
  its first commit's (texts, telemetry and
  positions) is `sdr-viewer.before-erase`, PR #35's (the mesh's
  database: its first run with `--mesh` or `--rtlsdr` brings the user's
  `events.db` up to layout 2, which the older builds below then refuse —
  they run with `--no-db`; `events.db.before-mesh-db` there is a copy of
  the user's file before it, 3.9 MB) is `sdr-viewer.before-texts`. PR #34's (the node's own
  row: its `--snapshot --screen 6 -- --mesh` there showed the node's
  minute telemetry as `•` and `→ this app`, not heard) is
  `sdr-viewer.before-mesh-db`; PR #32's (the
  pulse as its first trial changed it; with `meshtasticd` down it
  names `sudo /home/dmw/sdr-viewer-check/lora.sh on`) is
  `sdr-viewer.before-own-row`; PR #31's (the
  pulse as first tried) is `sdr-viewer.before-trial`; PR #29's (periodicity on `3`, no mesh) is
  `sdr-viewer.before-mesh`; PR #26's (`main` before periodicity) is
  `sdr-viewer.before-period`, and `sdr-viewer.before-x` is older still. With the
  receiver it makes `~/.config/sdr-viewer/channels.toml`: the user's, like
  the database — our checks use `--channels test.toml` and remove it. The user
  allows replacing `sdr-viewer` there with a newer build without asking.
- `~/.config/sdr-viewer/alerts.toml` there is the user's. On
  2026-12-03, at their word, its rule "913.835 MHz" (made with `!` in the
  log, not removable from the strip before PR #43's fix) was removed by
  hand; the file before is `~/sdr-viewer-check/alerts.toml.before-913835`.
- `~/.local/share/sdr-viewer/events.db` exists there (1.1 MB on
  2026-11-14): the user's own receptions. It is theirs — read it, do not
  remove it; the device has no `sqlite3`. Our own checks with a database
  use `--db test.db` in `~/sdr-viewer-check/` and remove it.
- `/usr/local/sbin/sdr-hub-speed` is `scripts/hub-speed.sh` as of PR #19
  (installed 2026-11-14 at the user's word; the one before is
  `~/sdr-viewer-check/sdr-hub-speed.before-pr19`). Tried from a cold
  start: pin low, no receiver on the bus → 3 s received, hub back at 12M.
- **SDR and LoRa are never used at the same time** (the user's decision,
  not the board's: the radio is on SPI1, GPIO 7 is only the SDR's power).
- `~/sdr-viewer-check/air-433-150s.cu8` — 150 s at 433.92 MHz, 2.4 MS/s,
  gain 30, recorded with `rtl_sdr` on 2026-12-04 (720 MB). Through the
  bridge (`--snapshot --screen 8 --secs 150`) `rtl_433` read 11 messages
  of 6 transmissions there, all tyres' pressure sensors (Toyota, Citroen,
  Renault, Hyundai-VDO) at 433.90–433.93 MHz; `rtl_433` on the whole
  2.4 MHz of it read none — the LPD hopper. `testdata/tpms433.cu8` is
  cut from it. Centred on 433.92 the tyres are part of the receiver's
  spike's event; received at `--center 434.2M` for 150 s (PR #50's
  build, 2026-12-04) 13 messages of 11 tyres came, 9 on events of their
  own (`--snapshot --screen 8` names each one's event).
- `~/sdr-viewer-check/capture-433.cu8` — 10 s at 433.92 MHz, 2.4 MS/s,
  gain 30 dB, antenna on: LPD433 activity over a −71 dBFS floor. The
  detector finds 915 events in it (824 before PR #24, which stopped an
  event taking in neighbours it had once touched): mostly 40–50 ms bursts ~9 kHz wide on
  the 25 kHz LPD grid (433.075 MHz + n × 25 kHz) over some 66 channels — a
  frequency hopper: the strip's period column says it comes back to each
  channel every 2.92 s (18 of the 80 channels have a period for sure
  after 10 s). `testdata/lpd433.cu8` in the repository is 0.16 s of
  it, from 4.96 s.
- `meshtasticd` 2.7.26 is installed (the Meshtastic OBS repository) and
  set up there since 2026-11-15, as `docs/hardware.md` section 6 says:
  not started at boot (after the device's reboot that day it was down) —
  `sudo ~/sdr-viewer-check/lora.sh on` starts it, `off` stops it; the node is the user's (US, MediumFast, slot 70,
  `CLIENT_MUTE`), do not change its settings without asking. Its API is
  `192.168.1.246:4403`, open to the LAN: the Mac reaches it, and the
  Meshtastic CLI in a venv on the Mac is how the node was set up.
- GPS set up on 2026-12-06 (`docs/hardware.md`, section 7): `sudo
  ~/sdr-viewer-check/gps.sh on` powers it and starts `gpsd` on
  `/dev/ttyS0`, read-only (`-b`), `off` stops both, `status`; not
  powered at boot, the user's choice. The kernel's console is off
  `ttyS0` (`/boot/firmware/cmdline.txt.before-gps` is the file before;
  `~/sdr-viewer-check/gpsd.default.before-gps` is `/etc/default/gpsd`'s).
- Not set up yet: `aiov2_ctl`, the RTC.
- The terminal there: lxterminal, truecolor; the user sets the font size.

## The user's Linux computer

`ssh dmw@10.63.31.135` (since 2026-12-27; key login, `sudo` asks for a
password: what installs is the user's to run). A netbook: Atom N450 (one
core, two threads), 2 GB, Ubuntu 26.04, amd64, the receiver on a 480
Mbit/s port, a desktop session logged in — over ssh the receiver opens
thanks to it. Our files are in `~/sdr-viewer-check/`: `sdr-viewer` (CI's
static binary, replaced freely), `smoke.py`, `heard.py`, `lpd433.cu8`,
`deb/` (`all/`: rtl_433, direwolf and multimon-ng 1.3.1 with their
libraries, unpacked, not installed — `PATH=~/sdr-viewer-check/deb/all/usr/bin:$PATH
LD_LIBRARY_PATH=~/sdr-viewer-check/deb/all/usr/lib/x86_64-linux-gnu`; and
multimon-ng 1.3.0), `dvb.py
[attach]` (detaches the kernel's driver as the app does, or gives the
receiver back). The app detaches the driver and nobody gives it back
until the receiver is plugged in anew. The generator is slower than time
there (10 s take 26): measure on the air or on a recording.

## Plans and docs

| File | What |
|---|---|
| [plans/IDEA.md](plans/IDEA.md) | The original idea, as first written |
| [plans/PLAN.md](plans/PLAN.md) | The agreed plan: screens, architecture, phases, decisions (12), open questions (13), progress (14) |
| [plans/2026-12-27-mac.md](plans/2026-12-27-mac.md) | The app on a Mac with a USB RTL-SDR: what works as it is, the decisions, the steps; Linux computers after it |
| [plans/2026-12-27-linux.md](plans/2026-12-27-linux.md) | The app on a Linux computer: the user's netbook, what stands in the way, the decisions, the steps |
| [plans/2026-12-28-windows.md](plans/2026-12-28-windows.md) | The app on Windows: what stands in the way, the decisions, the steps |
| [plans/2026-12-28-ci.md](plans/2026-12-28-ci.md) | What CI runs and when: one check on a pull request, the rest for a release or by hand; how often each job failed before |
| [plans/2026-12-27-more-decoders.md](plans/2026-12-27-more-decoders.md) | Radiosondes, ACARS, VDL2, DSC, Mode S, HFDL, NAVTEX, Weatherfax: what is heard on the air is built, the rest goes to the backlog; what was listened to and how |
| [plans/2026-12-28-edges-and-still-map.md](plans/2026-12-28-edges-and-still-map.md) | The spectrum's cursor over the band's edge, the map that stands still: the decisions |
| [plans/2026-12-28-listening-and-channels.md](plans/2026-12-28-listening-and-channels.md) | USB, LSB, CW; the modulation told by itself; screen 2 with only what can be heard: findings, decisions, steps |
| [plans/2026-12-28-channels-screen.md](plans/2026-12-28-channels-screen.md) | Screen 2 with only the channels one can listen to — the decisions, how it is built, the steps |
| [plans/2026-12-30-map-motion.md](plans/2026-12-30-map-motion.md) | A frequency typed in megahertz; the map's vectors, colours of altitude and trails; the decisions |
| [plans/2026-12-30-crystal.md](plans/2026-12-30-crystal.md) | `--ppm`: the receiver's crystal taken into account; how far off the user's is and how that was measured |
| [plans/2027-01-02-ui-ux.md](plans/2027-01-02-ui-ux.md) | The interface reviewed: its traps, keys, reading, 79×20, the mouse, settings, the log's summary; the decisions, seven steps |
| [plans/BACKLOG.md](plans/BACKLOG.md) | What is not done (2026-12-17, after `v0.1.0`), gathered from the plan, this file and the hardware notes; an item built is removed from it |
| [docs/hardware.md](docs/hardware.md) | What phase 0 found on the device, and what is installed there |
| [docs/hardware-check.md](docs/hardware-check.md) | The phase 0 checklist, for another device |
| [testdata/README.md](testdata/README.md) | The recordings tests run on: what they are and how they were cut |

## Layout

A Cargo workspace under `crates/` (the plan's section 4 lists them all;
a crate is added in the phase that needs it):

- `sdr-core` — `Source` trait (`read`, `tune`, `set_gain`,
  `lost_samples`) and `Iq` samples; `clip` (samples at full scale); `generator` (seeded tones, gated bursts, noise; `Code`s: carriers keyed pulse by pulse with 20 µs edges, `Code::ev1527` a remote — the demo presses one at 433.95 MHz every 7 s from 3.5 s; `Code::mode_s` Mode S frames, keyed hard — the demo's aircraft at 1090 MHz, 738DE0 `DEMO1` over New York (40.75 N 73.98 W), four frames a second; a code's pulses come round its period; `Fm`: a carrier frequency-modulated by a sound, `Fm::aprs_demo` the demo's APRS station `N0CALL-9` at 144.8 MHz, at 40.725 N 74.0 W, every 10 s from 2.5 s — `aprs-demo.s16`, a packet's sound from direwolf's `gen_packets` (the WAV of a file with the packet's line, its 44-byte header cut); `Fm::pocsag_demo` the demo's pager at 166.35 MHz, `DEMO_PAGER` (`1234567`, "sdr-viewer demo page") every 10 s from 1.5 s, ±4.5 kHz, a sample of sound a bit; `Fm::rds` a broadcast station, ±75 kHz, its MPX looped — `DEMO_STATIONS`, `SDR DEMO` at 99.6 MHz with a RadioText and `SDR NEWS` at 100.4 MHz without, their MPX worked out once a process (`DEMO_MPX`); a tone beyond its band is not heard, as a receiver's filters keep it out), `rds` (the generator's RDS: `block` with its checkword and offset, `groups` — a cycle of 19, so it loops whole at 2.4 MS/s: the name in 0A, 60 characters of RadioText in 2A — `bits`, `mpx`: programme tones, the pilot and the data, differential biphase on 57 kHz), `pocsag` (the generator's pager: `codeword`, BCH(31,21) and parity; `page`: idle up to the address's frame, the address, the 7-bit text, sync words a batch; `bits` after the 576-bit preamble; `sound`, a 1 the lower frequency), `rs41` (the generator's radiosonde: `frame` of a
  `Sonde` — header, two Reed-Solomon words, blocks with their CRC, proved on a
  frame heard — and `sound`, a frame a second), `acars` (the generator's ACARS
  `Block`: `bytes` with parity and CRC, `sound`, MSK; sent as a `Baseband`, a
  carrier whose level and phase are given), `vdl2` (the generator's VDL Mode 2:
  `baseband` of an ACARS block in an AVLC frame, stuffed, checked,
  scrambled, D8PSK), `reed_solomon` (`Code::check`, the sonde's and
  VDL2's), `file` (raw IQ
  formats, looping), `pace` (real-time playback, `Clock` trait), `platform` (`System`: Mac or
  Linux, `here()`), `rate`
  (`RateMeter`), `units` (parse/format Hz), `bands` (`band_at`: the name of the band a
  frequency is in, from a table compiled in), `frame` (`SpectrumFrame`: dBFS
  per bin, lowest frequency first; `Hop`: what a piece of a sweep
  showed), `ring` (`IqRing`: the newest samples
  as `cu8` pairs, numbered from the start of the stream; `skip` counts
  those a sweep did not keep).
- `sdr-dsp` — `ddc` (`Downconverter`: a signal moved to zero and
  narrowed — a third-order CIC's taps, then a Blackman sinc for the last
  factor of up to 4, each sum in eight lanes; `exactly` a decimation
  asked for (AIS-catcher's 96 kS/s, direwolf's and the pager's 24 kS/s,
  redsea's 171.4); `decimation_for` a width,
  `decimation_to` and `to_rate` a least rate), `resample` (`Resampler`: a
  rate by a ratio, a windowed sinc in polyphase rows), `analyzer`: Hann window, FFT, power averaged over a number
  of blocks into one `SpectrumFrame` (2048 bins); `average`:
  `FrameAverager`, fast frames into slow ones (`clear`); the analyser's
  `skip` moves the time of the frames after samples not analysed; `mode` (`Mode`, how a
  channel is listened to: NFM, AM, WFM, USB, LSB, CW), `modulation`:
  `tell`, the modulation of 0.9 s of a signal and where to tune for it — a
  carrier, AM, FM, FSK, OOK, Morse, USB, LSB — by its envelope, its
  strongest line and its frequencies, over the whole 12.5 kHz channel (cut
  narrower, FM looks like AM), a voice's sound by its coming and going (a
  spur's hum is a carrier); `period`:
  `autocorrelation` of an envelope (by FFT) and its `peaks` (the main
  period first, no multiples).
- `sdr-detect` — `floor` (`NoiseFloor`: per-segment medians followed over
  time, slow up and fast down, and fast up what the whole band rises by) and `detector` (`Detector`: bins above the
  floor joined across frequency and time into `Event`s; keying splash of a
  strong signal masked; `Levels`: its floor per bin and its threshold,
  for the screen), `density` (`Density`: how often each bin was at each
  level, forgetting with a half-life; `DensityMap`: that as plain numbers,
  for the screen), `channel` (`Channel`; `Channels`: which channel an
  event is in, and making one where it is in none; `settle`, one told how
  it is heard), `alert` (`Rule`: a
  band, a duration, a level; `Alerts`: the events going on held against
  the rules, an `Alert` once per event and rule, with its rule's band;
  a band's rules removed, or made to record). The detector numbers
  its open events (`open_numbered`) for that. `novelty` (`Novelty`:
  where and when signals were heard, as 5 kHz cells and 10-minute
  buckets, and the bands listened to (`Listening`); `judge`: an event
  against the same time of day (±1 h) of the 7 days before — `Verdict`
  `Learning` below 30 minutes listened there, `Usual`, `New`; `counts`:
  ≥ 10 dB and longer than a frame; `listenings` and `shift_listenings`,
  those told by a clock put right later). An `Event` carries its `novelty`
  (none until judged) and tells whether it is the receiver's spike of a
  band (`is_spike_of`). `squelch` (`Squelch`: the channel listened to,
  open while `Detector::hears` a signal in it — a bin of the latest
  frame over the threshold that is neither the splash of a stronger one
  of the frame (`is_splash`, the rule events are found by, bin by bin)
  nor within a thousandth of the rate of the centre — and `HANG`, 250 ms,
  after).
- `sdr-store` — `Store`: the SQLite event database (`rusqlite`, SQLite
  compiled in), `sessions` and `events`, the layout's version in
  `user_version` (`LAYOUTS`: what each adds; an older file is brought
  up to date), `shift_session` (a session's start put right, and its
  events', messages' and bands' times with it; what is added after is
  timed from its row); `novelty`: layout 4 — an event's verdict, `heard` (the
  judged events as cells and buckets, kept beside them by `add_events`,
  so `usual` reads a week in a moment), `listened` (`begin_band`,
  `band_until`); `mesh`: the mesh's tables (`mesh_listened`,
  `mesh_packets` with the decrypted `Data`, `mesh_sent`, `mesh_erased`)
  and `MeshHistory`, what they hold of a time; `decoded`: layout 5 — the
  decoders' messages, layout 6 the decoder of each by its name, which so
  never changes (`add_decoded`, `erase_decoded`, `decoded_since`: a `StoredMessage`,
  its fields read again from the kept JSON by `sdr_decode::rtl433::parse`;
  pruned after 7 days; a session they are of is never deleted, not by
  erasing the log either); `sigmf`: a recording as a `.sigmf-data` + `.sigmf-meta`
  pair (the JSON is written by hand); `channels`: the channels file
  (TOML read with the `toml` crate, additions written by hand to the end
  of the text as it is; `tables` and `without`, a text's tables and the
  text without some, for both files); `alerts`: the alerts file
  (`HEADER` with the example, `parse`, `parse_file` with
  `record_limit_mb` (`AlertsFile`), `load`, `make`, `append` and `add`
  — every key written; `remove_band` and `remove`, `set_record` and
  `record`, a band's rules); `sigmf::Meta`
  and `write_meta`, for samples written elsewhere as they come.
- `sdr-rtl` — `RtlSource`: the RTL-SDR through `rtl-sdr-rs` (pure Rust on
  `nusb`), queued transfers, gain along the tuner's own steps, retuning;
  samples of a driver's generation before the latest change are let go;
  `kernel` (Linux: which driver has the receiver, from sysfs; the DVB one
  is detached before opening);
  `OpenError`: none connected, in use, not permitted, on a port of 12
  Mbit/s or less (not opened there: on the uConsole that resets the
  hub), or the driver's words.
- `sdr-mesh` — `meshtasticd`'s TCP API: `proto` (Meshtastic's protobuf
  files of `proto/`, tag v2.7.26, compiled by `build.rs` with `protox`
  and `prost-build`, no `protoc`), `frame` (0x94 0xC3 + length;
  `Deframer`), `lora` (`Radio`: region, preset, slot and its frequency,
  worked out as the firmware does), `session` (`Session`: the request
  for the configuration, the heartbeat, `FromRadio` → `MeshUpdate`s),
  `update` (the plain types the interface gets: `MeshUpdate`, `Ready`,
  `Node`, `NodeUser`, `Packet` — `app_only`: made by the node for its
  clients alone; `Payload`: its port and its `Data` encoded again, what
  is kept — `Content` (a text, a `Position`, `DeviceMetrics`, the
  node's `LocalStats`, or the kind), `Sent`: a packet of its own
  queued for the air), `session::read` (a kept `Payload`'s `Content`),
  `client` (`run`: connect,
  read, heartbeat a minute, connect again after 5 s; `tcp`).
- `sdr-gps` — `gpsd`'s client: `report` (`parse` a line: a TPV is a
  `Fix` — `Mode`, `place`, `altitude_m`, `time_unix_ms` (`unix_ms`, the
  satellites' time, told before a fix) — a SKY that counts the
  satellites a `Sky`; `GpsUpdate`), `client` (`run`: `?WATCH` for JSON,
  whole lines, a line over 64 KiB let go, connect again after 5 s;
  `tcp`, `with_port`: 2947), `place` (`Place`, `distance_m`: the
  haversine; `ahead`: a place so far in a direction), `clock` (`offset_ms`: a fix's time against this machine's
  clock, with a fix only; `TOLERANCE_MS`, 10 s; `shifted`).
- `sdr-map` — the world map: `data` (`world()`: Natural Earth's 1:10m
  land, minor islands and cities, `data/world.map` compiled in — made by
  `scripts/make-map.py` — read once: `Ring`s of degrees with their
  bounds, `City`s the most people first; `parse`), `view` (`View`: a
  centre, metres a pixel, the pixels; equirectangular around the centre,
  a pixel square — half a cell; `fit` every place, at least
  `LEAST_ACROSS_M` across, `zoomed`, `bounds`), `land` (`land`: which
  pixels are land, the rings in sight filled row by row even-odd;
  `LandCache`, the last view's again).
- `sdr-decode` — `Message` (its decoder, a device — model, channel, id — its fields
  as text, frequency, level, the decoder's JSON line, its start in the
  stream, and whether that start is its place in the samples, `placed`
  — AIS-catcher's, direwolf's and redsea's are of when they came), `fm` (`Fm`: the
  receiver's offset let go, the phase's step as 16-bit sound, a
  deviation full scale — direwolf's and redsea's; `frequency`, a
  sample's), `rtl433` (`args`: 16-bit samples from stdin, the window given
  as a file's name, JSON with the level, least level −50 dB; `parse`),
  `window` (`WIDTH_HZ`, `holds`, `center`: a window chosen, the one
  named (`DEFAULT_HZ`, 433.92 MHz), or the band's middle), `timeline` (`Timeline`: the decoder's positions
  against the stream's samples, through gaps), `repeats` (`Repeats`: a
  transmission's copies within 1 s are one message, and its reading by
  a second decoder, another model within 5 ms and 5 kHz, none), `adsb` (`hears`:
  the band centred on 1090 MHz; `frame`: `crc24`, `Frame` — DF 17, 18
  whole; `me`: `report`, a frame's `Report` — callsign, altitude,
  velocity, half a position; `cpr`: `position` of an even and an odd
  half; `demod`: `Demodulator`, the search on powers, the first pulse
  first, the noise a median of every 16th sample's power, a frame read
  in magnitudes at fractions of a sample; `Adsb`: frames to `Message`s
  of `MODEL` "ADS-B", their JSON rtl_433's kind), `bridge` (`Feed`: the
  reader's end, `hand` without waiting, counting what is left out,
  `hand_waiting` for snapshots, nothing handed that no decoder hears;
  `decoder_of` a band; `Frequencies`: the APRS and the pager's
  channels, the radiosonde's and `rtl_433`'s window, the region's or the user's
  (`channel(depth, frequencies)`, `Feed::window`); `run`: ADS-B in the thread itself for the band
  of 1090 MHz, else narrows each `Piece` to its window — AIS-catcher's
  around 162 MHz (`Downconverter::exactly`, to 96 kS/s), in the FM
  band the station the `rds::Tour` is at, `rtl_433`'s elsewhere — and
  writes it to `rtl_433`'s input or to AIS-catcher's rtl_tcp
  connection, a thread per process reads its lines or its datagrams
  (redsea's into the shared `Visit`, its message when it ends, through
  the shared `Told`); `Decoder` (`name`, `program`, `slot`: its place
  among the processes that may be missing), `DecoderUpdate` — `Off`
  (the session's sound: FM, or the pager's)
  without `rtl_433`; a new window or band starts it afresh; `Launch`
  (decoder, window, rate, arguments) to a `Spawn`, `spawn_decoders`;
  `MISSING` leaves ADS-B going; `Launch::dir`, where a decoder is
  started), `aprs` (`hears`: 144.800 MHz in the band at a multiple of
  24 kS/s; ±6 kHz full scale; `CONFIG` and `args`: sound from
  stdin, none out, no ports, `LOGFILE /dev/stdout`, written by the
  bridge as a file of the session's own in the temp directory and
  removed after; `Lines`: the monitored line and the log's CSV line make
  a `Message` of `MODEL` "APRS", by the station's or the object's name,
  not placed), `ais` (`hears`: both channels in the
  band at a multiple of 96 kS/s; `args`: the rtl_tcp input, `LOSSLESS`,
  each message a datagram of JSON, `-X off`; `HEADER`, the rtl_tcp
  greeting; `parse`: a ship's fields, its JSON rtl_433's kind, of
  `MODEL` "AIS"; a message has no place in the samples, `placed`
  false), `rds` (`hears`: the band's centre in 87.5–108 MHz;
  `decimation` to 171 kS/s at least, redsea's own rate; `args`: `-r`,
  `-p` for the name and the text before they are whole; `stations` of
  a `SpectrumFrame`: the mean power within 50 kHz of each point of a
  50 kHz raster, the receiver's spike left out, 6 dB over the band's
  median, the strongest within 100 kHz; `Tour`: the band's spectrum
  (64 FFTs of 2048), then each station for its visit, then again, a
  band without stations again after 5 s; `Heard` and its `done`: 12 s
  at most, 4 s with nothing read, 3 s with the name and no text
  begun, at once with both; `Visit`: redsea's lines, a `Message` of
  `MODEL` "RDS", the frequency its channel (`channel`, "101.3"), the PI
  its id, `ps`, `prog_type`, `radiotext` — whole, or as far as they
  came, a text with "…"; `Told`: a visit told when it says something
  new, a minute after its station's last, or as its first), `pocsag`
  (`hears`: the pager's channel in the band at a multiple of 24 kS/s;
  `FREQ_HZ` 166.35 MHz; `args`: raw sound from stdin, POCSAG 512, 1200
  and 2400; `Sound`: FM, the channel's offset let go over 0.1 s, to
  22 050 S/s by straight lines; `parse`: a page of `MODEL` "POCSAG",
  its address the id, `message` or `kind` "tone", `function`, `baud`;
  an address under 8 is a codeword of zeros, no page), `sonde`
  (`hears`: the radiosonde's channel in the band at a multiple of 48 kS/s;
  `args`: 16-bit pairs from stdin, `--dc` follows the receiver's error,
  some 5 kHz; `Frames::read`: rs41mod's JSON a frame, one of ten told, a
  `Message` of `MODEL` "RS41", its place only with satellites), `acars` (`hears`: 131.550 MHz in the band
  at a multiple of 12 kS/s; `args`: the whole band from stdin, no
  `Downconverter`, every of `CHANNELS` it holds, `-i ""` so that it does not
  tell the machine's name; `parse`, `told`, the fields of `Parts`; `Loudest`:
  a near aircraft is read on several channels in the same moment, so a
  message is told `SETTLES` after the last copy, on the loudest's), `vdl2`
  (`hears`: the channels in the band at a multiple of 600 kS/s; narrowed to
  that, then `resampler` to dumpvdl2's 420 kS/s; `args`; `parse`: a JSON
  line a frame, told when it is ACARS, a controller's message or a link's
  with something of the aircraft or the station), `auto` (`Auto`:
  a channel's first second of a transmission judged, the mode to hear it in
  told; another mode after it wants two seconds that agree), `listen` (the
  sound listened to: `Mode` — NFM, AM, WFM, USB, LSB, CW; `of` a frequency's band,
  `next`, `width_hz`, `squelched` (NFM and AM alone), `finely_tuned` — `Listen`, a channel and its mode
  (`band`, `heard_in` a band whole); `Listener`: the channel narrowed
  (`Downconverter::to_rate`, 24 kS/s at least, WFM's 200), demodulated —
  NFM's frequency with its offset let go, AM's envelope over its
  carrier, WFM's de-emphasised (50 µs) and narrowed again to 40 kS/s, a
  sideband's or Morse's narrowed once more around its middle (`ddc::LowPass`)
  and moved to where it is heard, levelled by its own strength; `tune`, to
  another channel with the sound going on —
  through voice's band (3 kHz, one pole) for NFM and AM, to 16-bit sound
  at `SOUND_RATE` (48 kHz) by straight lines, 0.7 of full scale a full
  deviation; silence while the squelch is not open).
- `sdr-tui` — `app` (state, keys and the `Command`s they ask of the
  source; no drawing), `ui` (frame of the interface, `render_text`),
  `axis` (`TimeAxis`: the wall clock's columns on round times, their
  counts, the clock's marks, the scale — the pulse's and the decoders'),
  `axis_ui`, `ticks` (round frequencies under a spectrum, ages beside the
  waterfall), `style`, `layout` (another keyboard layout's letters as keys),
  `decoders` (`DecodersView`: the devices — a car's tyres'
  sensors one row (`CAR_WITHIN_S`, `DeviceRow::sensors`, `name` — a
  broadcast station's its frequency) — each one's ticks
  of the last day and last message, the feed in time order, the link,
  `behind_s`, the selection; `load_history`, earlier runs' messages with
  their wall-clock times; `erase`, `kept`; `summary`, `id_of`;
  `summary_from`: with our fix (`set_here`), how far a device that told
  its place is, right after its name (`NAMES`): the row cuts its end), `decoders_ui` (the feed's messages whole: `feed_lines`, `wrap` —
  a field on one line when it fits one), `gps` (`GpsView`: the latest
  fix and when it came, the satellites; `here` while it is fresh,
  `STALE_S`; `state` for the status line; `format_metres`,
  `format_span`), and in
  `log` the decoders' messages as marks of its events (`on_decoded`,
  `load_decoded`, `decoded_of`; `decoded_in`: begun within 100 ms of
  when the event began — not anywhere in a longer one — and within 10
  kHz of its band, on the wall clock with a database, the stream's
  without),
  `alerts` (`AlertsView`: the rules, those whose band holds a
  channel's or an event's centre (`covering`; which of them `!` and `R`
  act on — the narrow ones first — is `App::rules_at`), what `!` and `R`
  changed of them for the file (`Change`);
  the alerts by rule, the latest, its brightness and whether a tone is
  due, in stream time),
  `spectrum` (the spectrum screen's state and arithmetic: columns, scale,
  zoom, palette, `across_view`), `spectrum_ui` (drawing it; the channel
  listened to under it, `LISTENED`; `App::listening`, what `l` listens
  to: a frequency set by the cursor's keys and by every tune), `log` (the signal log's
  state: the last 10 000 events, the level filter, the order, a held
  list while a row is selected), `log_ui`, `fragment` (`Fragment`: the
  spectra around one event, and their reduction to pixels; `Picture`:
  waiting, gone or ready), `density` (a `DensityMap` reduced to the
  pixels of a plot, a share of time as a brightness), `density_ui`, `channels` (`ChannelsView`: the channels, each one's
  busy milliseconds per second of the last 4 h and which of those
  seconds a new event was on in (`has_new`, `news`), the selection, the
  time scale, `only_new`, `all`, the stations on the air; each channel's
  `Bursts` and its period),
  `channels_ui` (the marks four columns wide: `!R✦ `), `kind` (`Kind`:
  what a channel carries, heard in a mode or data; `Carried`: its latest
  transmission — signals with gaps up to 0.25 s —, the second of it worth
  judging (`Question`), what the `Answer`s come to), `period`
  (`Bursts`: when a channel was on; the envelope of a range of `DELAYS`,
  its `Analysis`, the channel's `Period`), `period_ui`, `mesh`
  (`MeshView`: the link, what the node told, a `NodeRow` per node with
  the times of its packets of the last day — of the node itself, what it
  sent and handed the app alone, and its `TxCount` — when the app was listening
  (`load_history`: what earlier runs kept, a `History`, before the node
  answers), the counts of the last 24 h, each node's last position and
  device metrics, the feed of texts (all, or one node's), the distance
  from our fix (`set_here`), else from the node itself, `erase` (the names kept for nodes heard again),
  the order and what is shown, the selection, the time scale of the wall
  clock and its marks), `mesh_ui`, `panorama` (`PanoramaView`: the
  sweep's range in 4096 bins — max hold, how busy, 200 passes — the
  cursor, `default_range` from the band table, `format_range`,
  `parse_range` ("430-440" in MHz), `ranges` and `step_range` for `[`
  `]`, `range_name`),
  `panorama_ui`, `map` (`MapView`, each of the pulse's and screen 8's
  `map`: shown or not, `auto` (`F`: fitted at every drawing) or still
  at its `Spot` — the view last drawn, which `pan` and the zoom move;
  `fit_again` with `c`, `swap_spot`: a decoder's own; `Marker`s — a place, a
  name, a `Kind`, its `Motion` (`heads_to`: the vector's end), the
  altitude of what flies, its trail's `Leg`s — that `MeshView::markers` and
  `DecodersView::markers` make of their rows, with how many told no
  place; `view`; `scale_m`), `trail` (`Trail`: a row's
  positions, an hour of what flies and a day of a ship, thinned; `legs`,
  broken by a silence), `lines` (`Lines`: lines of Braille dots over a map,
  clipped to it; `dot`, `symbol`), `map_ui` (`▀` two pixels a cell, the
  cities by their people and the metres a pixel, the sources' names
  where free, the selected's always, the scale), `stops` (the decoders' bands `[` `]` on screen 8
  tune to: `stops` of the region's `Frequencies` — a channel's decoder
  `BESIDE_HZ` above it — and `next`; `App::frequencies`, from the
  command line).
  Snapshot tests in
  `src/snapshots/`.
- `sdr-viewer` — the binary: `cli` (arguments → source), `pipeline`
  (samples → detector frames at 100 a second → events, and their averages
  → screen frames at 10 a second, each with the detector's `Levels`; the
  density gathered from every detector frame; the open events held
  against the rules with every detector frame, and the channel listened
  to against its squelch; one pass of FFTs), `reader` (the source
  thread: carry out `Command`s, read, fill the IQ ring, run the pipeline,
  send `Update`s, hand ended events (and the word that the log was
  erased, and the bands listened to: `Kept`) to the store and an event's samples
  (`Cut`, as a `Job`) to the worker — its `Sinks`), `judge` (`Judge`:
  the reader's side of the novelty detector — the usual picture, the
  stream's wall clock, the band for the spike; judges ended events and
  learns them, follows the bands listened to; `shift`: the clock put
  right, this run's listening with it), `jobs` (the worker
  thread: saves a cut, or makes its picture; of pictures that piled up
  only the last), `save` (a `Cut` to a SigMF pair), `fragment` (a `Cut`
  to a `Fragment`), `classify` (what the channels carry: `cut`, the seconds
  asked about out of the ring; `answers`, each narrowed and told — one that
  looks wide, a strong signal's skirts, where its power is), `keep` (open the database, read the
  week's history and what is usual, start the writer thread, which first deletes what is
  older; `keep_mesh`: the same for the mesh, the last day read and the
  week's texts before it, the writer told `MeshKept`: the client's
  updates with their time, and the erasing), `writer` (the loop of a thread that writes: one write a second),
  `record` (`Recorder`: the reader's side of recording on an alert —
  which samples of the ring go to which recording, from a second
  before its event to a second after, `AT_ONCE` (4) at most; `Step`s), `recordings`
  (`Recordings`: the worker's side — narrowing, `ci16_le` SigMF in
  `alerts/` of the IQ directory, the limit counted with what is there),
  `channels` (read the channels file; the thread that adds to it),
  `alerts` (read, or make, the alerts file; the thread that carries out
  on it what `!` and `R` changed, one write a change; the tone's WAV and
  its thread, which plays it with the player there is),
  `speaker` (Windows: the sound card itself — `Queue` between the
  sound's thread and the card's, tested anywhere, `Sink` its writer's
  end, `Speaker` with `cpal`),
  `player` (`start`: the first installed of the players named — `aplay`,
  sox's `play` — for the tone and for listening), `platform` (what the
  user is told to do, by the `System`: the receiver that did not open, a
  player, `meshtasticd`),
  `gps` (the GPS's client's thread, its updates as `Update::Gps`),
  `mesh` (the client's thread, its updates as `Update::Mesh`;
  `for_the_pulse`: the kept history as the view takes it; the pulse's
  snapshot), `sweep` (`Sweep`: the range cut into pieces of 0.8 of the rate, each
  measured after 5 ms for five 10 ms frames into a `Hop`; the next
  centre to tune to), `snapshot` (`--snapshot`; screen 7 sweeps;
  screen 8 hands every sample to the bridge and waits for it; with
  `--gps`, `Watching`: `gpsd`'s reports from the start, a fix and the
  satellites waited for up to `GPS_WAIT`), `decode`
  (the bridge's thread, its updates as `Update::Decoder` and, with a
  database, its messages as `Kept::Decoded` to the events' writer),
  `sound` (the sound's thread: `SoundFeed`, the reader's end — a copy
  of each read with `try_send`, buffers handed back; `run`: a `Listener`
  a channel and band, the player opened at the first sound, let go after
  0.5 s without samples and at the end, a failure told once until then;
  `open_player`: `aplay`, else sox's `play`, raw 16-bit 48 kHz on stdin,
  its stderr dropped),
  `main` (`Reception`: the
  threads of a source; the terminal loop, redraws only when something
  changed, and once a second on the pulse; the mesh's updates handed on
  to its writer, and at the end the time the app quit).

## Invariants

- **TDD**: red → green → refactor; a bug fix starts with a failing test.
- Time, randomness and I/O are parameters (`Clock`, the generator's seed,
  `Read + Seek`), so tests are exact and never sleep.
- The interface never blocks reception: the reader thread `try_send`s its
  status and drops what the UI has no room for.
- Sources that are not hardware are wrapped in `Paced`; hardware paces
  itself.
- A sweep is the reader's mode (`Command::Sweep`): while it runs the
  pipeline and the IQ ring only count the samples (`skip`), so the
  stream's time — and the wall clock of events after it — goes on; the
  events going on end where it begins, recordings end, and the novelty
  detector's band is not listened to (`Judge::stop`, no `Kept::Until`)
  until a retune or the stop's return (`Judge::tuned`). A `Tune` ends a
  sweep there; `Sweep(None)` returns to where it began. The reader says
  each start and stop (`Update::Sweep`) and hands the pieces over like
  events (`Update::Hops`, kept until the interface has room). While it
  sweeps the stream's time is the samples' or the clock's, whichever is
  ahead (`SweepClock`): an RTL-SDR's retune takes some 75 ms without
  samples, which the events after the sweep must not lose.
- After a retune or a gain change the RTL-SDR's samples of the earlier
  setting are let go (the driver's generation), so no frame or piece
  mixes two bands.
- The crystal's error (`--ppm`) is `RtlSource`'s alone: it asks the driver
  for `f / (1 + e)` and for the rate so too, and tells the true ones.
  Nothing after it knows of it, and the driver's own correction (whole ppm,
  127 at most, some 360 Hz off) is not used.
- Overload is counted on the samples (a part at ±1.0, an 8-bit
  receiver's bytes 0 and 255), never guessed from the spectrum.
- Levels are dBFS: a full-scale tone on a bin reads 0. Power is averaged,
  never decibels. Frames run from the lowest frequency up, the centre is
  bin `len / 2`.
- The detector sees every frame; only the screen's frames may be dropped.
  Ended events are never dropped by `try_send`: the reader keeps them
  until the interface has room, and alerts the same way. The end of the
  stream waits for room too.
- Alerts come from the pipeline, not the interface: the open events are
  held against the rules with every detector frame, so a rule is met in
  the frame it is, and a snapshot gets the same alerts. An event gives a
  rule's alert once, by the detector's number for it. The rules reach
  the reader as `Command::AddRule`, the file's sent before it starts.
  The tone's thread is never waited for, and plays nothing that was
  asked while it played.
- Recording on an alert: the reader hands the worker the ring's samples
  after every read (`Job::Record`), never waits for the disk, and ends
  a recording at a retune and at the end of the stream; the worker
  narrows and writes them. No recording is ever deleted: at the limit
  no new one is made (`Update::RecordingsFull`).
- The alerts file is the user's, like the channels file: the app makes
  it when it is missing, reads it at the start, and changes it in three
  ways only, by a thread of its own that re-reads the disk first: a rule
  made with `!` appended, the rules of a band removed with `!` again, a
  band's rules' `record` set with `R`; everything else stays byte for
  byte. A file that does not parse is refused and never written.
- Only the writer threads touch the database after start-up — the
  events' and the mesh's, each with a connection of its own (WAL; SQLite
  makes one wait for the other); the reader hands events over an
  unbounded channel and never waits for the disk, nor does the interface
  the mesh's updates.
  Erasing goes the same way (`Kept::EraseAll` among the events), so the
  store sees it in its place among them, and so do the bands listened
  to (`Kept::Band`, `Kept::Until` twice a second). A
  change of the tables raises `SCHEMA_VERSION` and migrates older files;
  a file from a newer build is refused, never rewritten.
- The reader never waits for the disk when samples are saved, nor for
  the FFTs of a picture: it copies the samples out of the ring (`Cut`,
  for a picture 3 s at most) and the worker thread does the rest. The
  interface asks for a picture once, when the selection comes to a row,
  and drops one that arrives for a row it has left. Sample
  number N of the ring is stream time N / rate, the same count the
  analyser's frame times come from. A retune clears the ring.
- An event's wall-clock time is its session's start plus its stream time.
  The store works it out from the session's row (`started_unix_ms`), so
  a start put right by the GPS's time is one `UPDATE` of the row and of
  the session's rows kept before (`Store::shift_session`).
- The GPS's time is held against this machine's clock once a session,
  at its first fix (`App::on_gps`, `sdr_gps::clock::offset_ms`): a fix's
  time alone — before one a receiver may tell a time of its own — and
  only more than 10 s off, past `gpsd`'s lag and a leap second's error.
  The system's clock is never touched. Put right, it is
  `Command::Clock` to the reader, which shifts the judge (`Judge::shift`)
  and hands `Kept::Clock` to the store in order with the events and
  `Job::Clock` to the worker; the interface shifts this run's times in
  the log and on screen 8 (`shift_clock`; earlier runs' stay — they
  were kept before the session's start by the clock it began with) and
  puts screen 8's "now" right. The pulse keeps the node's times and
  this machine's clock: a node here runs on that clock. What the
  novelty detector judged and learnt before it (`heard`'s cells of the
  first second or so) stays as it was.
  The log shows wall-clock time only when there is a database (`WallClock`
  with the local UTC offset, taken once at the start through `chrono` —
  the only place the time zone is asked for).
- The main loop does not redraw for events alone: they show with the next
  frame or status (10 a second).
  An event's times are stream time (`SpectrumFrame::time`), not the clock.
- The palette's brightness only grows with the level (a test holds it).
- The spectrum has two floors on purpose: the scale follows the frame's
  median (fast), the threshold line and "above floor" use the detector's
  floor, which comes with every frame. A bar always wins its cell over the
  line.
- Over the band's edge (`App::step_cursor`, `tune_beside`), and to a channel
  `l` on the strip retunes for (`Entry::At`), the view and the cursor move with the new band's first frame, never with the key: a
  retune takes some 100 ms and may be refused (`App::on_notice`). Until
  then it is asked for once.
- The interface never touches the source: keys become `Command`s, the
  reader thread carries them out and answers with `Update::Source` or
  `Update::Notice`.
- The density is gathered from every detector frame, always; its map (a
  megabyte) goes to the interface only while the density screen is open
  (`Command::WatchDensity`), with the screen's frames, and may be dropped
  like them.
- The density screen has no view of its own: band, zoom, cursor, scale
  and pause are the spectrum's (`SpectrumView`).
- The channels file is the user's: the app reads it at the start and
  changes it in three ways only, each re-reading the disk and keeping the
  rest byte for byte: a channel told to be one to listen to is appended
  (`sdr_store::channels::add`, not what a settled one covers), `mode` is
  written into a table of its own making (`tell`), and `X` twice removes
  (`forget`). A channel that is not told is never written. A file that
  does not parse is refused at the start and never written.
- Channels and their occupancy live in the interface (`ChannelsView`),
  fed by the same events as the log; the main loop hands newly made
  channels to the saver thread. The selection is a channel's number: one
  changes only with `X`, which lets the selection go, and one given up for
  a new channel, when `MAX_MADE` are made, is silent, not told and never
  the selected one (`ChannelsView::spare`).
- The strip's rows are of the band received (`ChannelsView::shown`): what
  can be heard, what the user named, what has an alert's rule of its own,
  the selected one; with `a` all, with `n` what is new whatever it carries,
  and without samples (`--iq-buffer 0`, `set_telling`) all. What has no row
  is gathered all the same and counted in the header; the periodicity goes
  through every channel of the band (`band_rows`).
- A channel once told moves to where it is heard, as wide as its mode
  (`Channels::settle`), and takes the signals of the pieces beside it; its
  centre in the file stays (`Occupancy::filed_hz` names it there).
- Broadcast stations are found by the spectrum, once a second
  (`ChannelsView::on_spectrum`, `rds::stations`, three looks in a row): the
  detector breaks one into pieces, which count for nothing in its channel.
  A station's RDS name is this run's and never goes to the file.
- Periodicity is read from the events, in the interface: every channel
  keeps its bursts always, so a selected channel has its past at once.
  The screen's analysis is worked out when it is drawn, as of now (a
  few FFTs of up to 16k points, ten times a second); the strip's periods
  are worked out for one channel a frame (`ChannelsView::on_frame`) and
  for the selected one at a key. Its selection is the strip's.
- A peak of the autocorrelation is no period before the envelope has
  `period::ENOUGH` steps, and the strip tells one only from
  `period::SURE`: in a short or sparse envelope chance makes peaks.
- An event that is the receiver's own spike (`ChannelsView::is_spike`:
  on the centre of the band it began in, a few bins wide) is no channel
  and no occupancy. The band of an event is told by its start time, not
  by the order updates arrive in: after a retune the old band's last
  events come after the new band's first frame.
- The app removes text from the channels file in one case only: `X`
  twice, and then only `[[channel]]` tables without `name` and `hide`
  of the band received whose channel has no signal on.
- Novelty is judged in the reader, before an ended event goes to the
  store or the interface, and only with a database (its wall clock and
  its week): the verdict is kept with the event as it was, never judged
  again. What is usual is read at the start from `heard` and `listened`,
  never from the events (a week of a busy band is millions of rows);
  the reader learns this run's as it goes. Only events that `counts`
  and that are not the receiver's spike of the band they began in are
  judged and learnt. `X` twice on the log erases what is usual too
  (`heard`, `listened`, the reader's `Novelty`): with the events gone,
  what was listened to would make everything new.
- `X` twice is the only thing that destroys what is kept (channels of
  the file, events of the database, the mesh's packets, the decoders'
  messages — besides their 7 days); it always asks
  once, and the answer counts only on the screen that asked
  (`App::armed`). The pulse's goes to the mesh's writer in order with
  the client's updates (`MeshKept::EraseAll`), and its moment is kept
  (`mesh_erased`): a node the node's database knows from before it is
  no row until it is heard again.
- `Esc` puts away or says no, and never quits (`App::put_away`); a key
  common to every screen (`l`, `f`, `g`, `G`, `A`) is handled before the screen's own.
  Keys come through `layout::latin`: a letter of a Russian or Hebrew
  layout is its key's.
- A message (`notice`, `done`) is drawn whole over the body's last rows
  (`ui::draw_message`), never on the status line, whose parts go by what
  they matter (`Part::matters`) when it is narrow.
- `Enter` on a row and `l` go to a signal through `App::go_to`: no retune
  while the band holds it (a retune clears the IQ ring), a quarter of the
  band beside it otherwise. Only the spectrum's `Enter`, `f`, `[` `]` tune
  to a frequency exactly.
- The help shows the open screen's keys and the global ones: all keys at
  once do not fit 79×20, the smallest terminal, the uConsole's default (a
  test renders every screen and its help there: 11 keys of a screen's own
  are the most).
- Words beside what they explain are `style::DIM`, what is to be looked
  through (dots, the cursor's line) `style::FAINT`; never the terminal's own
  dark gray, 2 : 1 on its background. A frequency is told in megahertz,
  never gigahertz (`units::format_hz`).
- `unsafe_code = "forbid"` across the workspace.
- On Linux only `dvb_usb_rtl28xxu` is ever detached from the receiver:
  a program that receives holds it as `usbfs`, and the same request
  (USBDEVFS_DISCONNECT) would throw it out.
- **Windows** (`System::Windows`): `rtl_433` leaves its standard input in
  text mode there, where a byte 0x1A ends it and 0x0D 0x0A loses one, so
  the bridge moves the samples clear of both bytes
  (`rtl433::keep_clear_of_text_mode`); direwolf holds its output back in
  a pipe and has no `/dev/stdout`, so its log is a file the bridge follows
  (`bridge::follow`), without the path of a packet. `cpal` is a dependency
  there alone: on Linux it would need ALSA's shared library. The files are
  in `%APPDATA%` and `%LOCALAPPDATA%`, by the variables alone, as `XDG_…`.
- What differs by system is told by a function of `sdr_core::System`
  (`sdr-viewer`'s `platform`, `Decoder::missing`), tested for both
  systems on either; `cfg!(target_os)` is in `System::here()`, and in
  `sdr-rtl` where the USB library's own calls are Linux's alone.
- The map is offline: Natural Earth's data is compiled in
  (`sdr-map/data/world.map`, made again only by `scripts/make-map.py`),
  read once at the first map; nothing is downloaded at run time. Its
  land is worked out only when the view changes (`LandCache`): a map
  stands still from the first source on; only `F`'s automatic scale
  follows the sources.
- What a source on the map does is its decoder's fields' (`motion_of`,
  `altitude_of` in `decoders`): over the ground before through the air,
  the course before where the bow points. A Meshtastic position's
  `ground_speed` is km/h and `ground_track` 1e-5 degrees: the `.proto` does
  not say, the firmware's `GPS.cpp` and the phones' applications do.
- What users see — the interface's texts, `--help`, README — names no
  place: people elsewhere use the app (the user's word, 2026-12-06).
  Where things were heard and measured is told here and in the plan.
- The decoders' bridge never holds reception up: the reader hands it a
  copy of each read with `try_send` and leaves out what it has no room
  for (counted, and told as `Behind`); the narrowing is the bridge's
  thread's (and the FM demodulation for direwolf and redsea), the
  decoding `rtl_433`'s, AIS-catcher's, direwolf's or redsea's process.
  Nothing is handed while the panorama sweeps. The band chooses the
  decoder: centred on 1090 MHz, ADS-B in the bridge's thread, and
  `rtl_433` is ended; holding 162 MHz's two channels, AIS-catcher;
  holding 144.800 MHz, direwolf; holding the pager's channel
  (`--pocsag`, 166.35 MHz), multimon-ng; holding the radiosonde's
  (`--sonde`, 405.3 MHz), rs41mod; holding 131.550 MHz, acarsdec, which
  is given the band as it is; holding 136.650–136.975 MHz, dumpvdl2; centred in 87.5–108 MHz, redsea, a
  process of its own for each station's visit, the stations in turn as
  the bridge's own spectrum of the band shows them (`rds::Tour`), the
  band looked at again after each round, no station heard meanwhile
  (AIS-catcher's, direwolf's, multimon-ng's and redsea's messages, as they tell no
  position in what they were given, are of when they came — a visit's
  when it ended); elsewhere `rtl_433`'s window. `rtl_433` is told its window once, as it starts;
  another window or band starts a new one. A message's start is placed
  by its position in the samples the decoder was given (`Timeline`),
  never by when its line came; a transmission's copies are one message,
  and so is a transmission two of `rtl_433`'s decoders read. AIS-catcher
  tells no position: its messages are of when they came (`placed`
  false) and mark no event. AIS-catcher gets its samples over TCP from
  the bridge (an rtl_tcp server on 127.0.0.1) and sends each message as
  a datagram — never stdin and stdout, which hold them back seconds to
  minutes — always with `-X off`, so it shares nothing; it does not end
  by itself: the bridge kills it when the session ends, after its
  datagrams stop.
  With a database the bridge's thread hands each message to the events'
  writer (`Kept::Decoded`, in the session, by stream time) before the
  interface; `X` twice on the log does not erase them, `X` twice on
  screen 8 does, the current decoder's alone: `Command::EraseDecoded` to
  the reader, which hands the store `Kept::EraseDecoded` in order with the bridge's messages (those
  handed before go, those after stay), and the view lets go of a
  message told later that began before the moment (`erased_at`). Screen
  8 — rows, feed, map, counts, `X` — is of one decoder, the band's
  (`App::follow_band`, `bridge::decoder_of`), running or not; the view holds
  every decoder's messages, 200 of each in the feed. A band that changes
  between the two `X` takes the question back. The log marks an
  event with a message by when and where both began (`decoded_in`); the
  marks are worked out as the log is drawn, never kept.
- What the interface answers an update with (`Command::Listen` for a better
  mode, `Command::Clock` for the first fix) goes out in the same pass of
  the main loop (`take_updates`): until 2026-12-28 it waited for the next
  key, and only a check through the running app showed it.
- **What a channel carries is asked by the interface, told by the worker.**
  `ChannelsView::questions` (twice a second at most, two channels at most,
  the strongest first, none while an answer is on its way) becomes `Command::Classify`; the
  reader cuts the seconds asked about out of its ring in one piece
  (`Job::Classify`) or says at once that nothing can be told — an answer
  always comes, or no more is asked. A question and its answer go by
  frequency, not by the channel's number, which `X` changes. What can be
  heard takes two seconds that agree and do not overlap, data one: a second
  of data may pass for a voice. The first is a guess (`Carried::guessed`,
  `NFM?` on the row): shown at once, as a radio is keyed for a second or
  two, but never written to the file.
- **The mode of the sound is the interface's too.** On auto the sound's
  thread only tells how a channel is better heard (`Update::Better`); the
  interface takes it when that channel is still listened to so, and answers
  with a `Command::Listen`. What is not sure is not told: the band's mode
  stays.
- **The sound never holds reception up.** While a channel is listened
  to and the band holds it whole, the reader hands the sound's thread a
  copy of each read with `try_send` — what it has no room for is left
  out — with the squelch's word, which the pipeline takes from the
  detector's frames; nothing while sweeping. The demodulation is the
  thread's, the playing `aplay`'s; the thread is never waited for (a
  player that stands still may hold it in a write). The channel is the
  interface's: a frequency, set by the cursor's keys and by every tune
  (to the middle, where the cursor goes), never worked out again from a
  frame — the frames of the band before a retune would move it.

- The app transmits nothing on the mesh: it asks `meshtasticd` for its
  configuration and sends heartbeats, nothing else. Nothing of the
  protobuf messages leaves `sdr-mesh`: the interface gets plain types,
  the database a packet's `Data` as bytes, which only
  `sdr_mesh::session::read` reads again.
- A packet's time is the node's (`rx_time`): `meshtasticd` keeps packets
  for a client that is not connected and hands them over at the next
  connection, all in one second. The pulse is on the wall clock (Unix
  seconds, given to the interface once a second), not on stream time.
  Its columns begin on round times of that clock (whole minutes at a
  minute a column), so the whole pulse steps at once; the times the app
  was connected (from `Ready` to `Lost`, by the view's clock) are
  remembered, and a column it was not listening in gets no dots.
- What the node makes for its clients alone (`Packet::app_only`: its
  own, without `hop_start`) was never on the air: it is a mark of its own
  on the node's row, never a tick, and never counts as heard.
- The node never hears itself: its own packets with `hop_start` are
  copies of what it sent, and with its queue statuses (`MeshUpdate::Sent`)
  they are its ticks, one per packet number; its local stats' count is
  in its card.
- The pulse's sort, `a` (heard in the last 15 m) and `m` (afresh from
  now) only choose what is shown: no node, packet or name is forgotten.
  The node itself is always the first row — known before the node
  answers from the last node the app listened to. Its counts are of the
  last 24 h, or since `m`: what earlier runs kept counts like this
  run's.
- The mesh's thread is never waited for: it keeps nothing (the
  interface hands its updates to the mesh's writer, which is waited
  for), and a connection attempt may take 3 s.
- Nor is the GPS's: it keeps nothing. Where we are is the interface's
  (`GpsView`), handed to the mesh's view and the decoders' with every
  report and every second (`App::spread_here`): a fix older than
  `gps::STALE_S` (5 s) is nowhere, and no distance is measured from it.
  `gpsd` tells a fix several times a second: a report that changes
  nothing shown draws nothing (`App::on_gps`).
- The numbers of the reference recording's tests (`pipeline.rs`) change
  only on purpose too: look at what the detector now finds in
  `testdata/lpd433.cu8` first.
- `ui` snapshots change only on purpose: review `cargo insta review` (or
  `INSTA_UPDATE=always cargo test` and read the diff) before committing.
- Each feature gets its own branch and a pull request. A change of the
  documentation alone (README, `AGENTS.md`, `plans/`, `docs/`) needs
  neither: it is committed and pushed to `main` directly (the user's
  word, 2026-11-20).

## What costs what

Measured on the dev Mac (Apple Silicon), release build:

| What | Cost |
|---|---|
| `./scripts/check.sh` after touching `sdr-core` | ~2 s |
| Generator, demo scene (2 tones + noise) | ~16 ns/sample = ~4% of a P-core at 2.4 MS/s; noise is 1.7, tones 10.5 |
| App with the generator, spectrum screen at 160×45 (`smoke.py --keys 1`) | 7–15% of one core depending on the day; the detector adds nothing measurable (three builds side by side: 13, 13, 13%), nor does the threshold line (12 and 15% before, 15 and 15% with it). ~0.8 MB/s to the terminal |
| Live reception on the CM4, RTL-SDR at 2.4 MS/s, spectrum at 160×45 | **31%** of one core (0.6 s of 15 in the kernel); 30 s of samples arrive in 30.0 s; opening the device takes 1.15 s |
| On the CM4, three builds side by side, 160×45, 15 s each (`smoke.py --keys 1` spectrum / `--keys 5`) | playing `capture-433.cu8`: spectrum **30%** before the detector, **32%** with it, **33%** with the log; screen 5 **15%** (placeholder), **18%** (placeholder + detector), **23%** (the log, ~80 events a second). Generator: spectrum 37 / 38 / 28% (the last looks like an outlier), screen 5 22 / 25 / 24% |
| What that splits into on the CM4 | the detector ~3 points; the spectrum screen ~15 (0.9 MB/s to the terminal); the log on a busy band ~5. The terminal emulator's own cost is not measured (the smoke has no window) |
| Generator alone in the app, before the spectrum (phase 1) | 6%; **8% on the CM4** |
| App playing a `.cu8` file | ~2% of one core |
| The event database on the CM4 (`smoke.py --keys 5`, the recording, with and without `--db`) | nothing measurable: 22% against 21–22% of one core. The file grows ~93 bytes an event: on the recording's band (~80 events a second) that is ~660 MB a day of reception |
| The IQ ring buffer (30 s; with and without `--iq-buffer 0`) | `bench_ring` on the Mac: 0.3 ns/sample; 153 MB resident after 40 s, as computed (144 MB + the app). **On the CM4**, the recording, 15 s: spectrum (`--keys 1`) 32 → 34% of a core, log (`--keys 5`) 21 → 22%. With a bounds check and a wrap test per sample it was 4 points, not 1–2 |
| The picture of the selected event on the CM4 (the recording, 15 s, `smoke.py --keys 5` plus down arrows) | the log alone **22%** of a core; a row held with its picture **19%** (the list stands still); a new picture every 0.36 s (40 downs) **26%** |
| Counting clipped samples on the CM4 (the recording, 15 s, before and after) | within a point: spectrum 34 → 35% of a core, log 22 → 23% |
| The density screen on the Mac (generator, 160×45, 10 s, `smoke.py --keys 1` / `--keys 3`, one sitting) | spectrum 16%, density **16%** of one core (3.1 MB to the terminal against 8.0); at 80×24 9% |
| The channel strip on the CM4 (the recording looped, 160×45, 15 s, PR #22's build and PR #23's side by side; 81 channels) | the strip (`--keys 2`) **22–23%** of a core, 16 kB/s to the terminal; counting channels adds nothing to the other screens: spectrum 37 → 35%, log 24 → 24% |
| The detector's fix of PR #24 on the CM4 (the recording looped, 160×45, 15 s, before and after) | nothing measurable: spectrum 38 → 36 and 35%, channel strip 22 → 19% |
| The density on the CM4 (the recording looped, 160×45, 15 s, main's build and PR #22's side by side, twice) | gathering it costs nothing measurable: spectrum (`--keys 1`) 37 and 34% before, 35 and 36% with it. The density screen (`--keys 3`) **33 and 34%** of a core, 0.6 MB/s to the terminal against the spectrum's 0.9 |
| Periodicity on the CM4 (the recording looped, 160×45, 15 s, PR #26's build and PR #28's side by side; 80 channels) | keeping bursts and working out one channel's period a frame costs nothing measurable: strip (`--keys 2`) 24 → 25% of a core, spectrum (`--keys 1`) 36 → 37%. The periodicity screen with a channel selected (`--keys $'4\x1b[B\x1b[B\x1b[B'`) **20%**, 11 kB/s to the terminal. On the Mac (generator, 12 s): spectrum 16%, strip 12%, periodicity 12% |
| Alerts on the CM4 (`capture-433.cu8` looped, 160×45, 15 s, `smoke.py --keys 1`, twice each; a rule over the whole ISM band, met ~60 times a second: 608 alerts in 10 s) | 38 → **41%** of a core both times: the open events held against the rules 100 times a second, and `aplay` twice. Without rules nothing is checked |
| Recording on an alert on the CM4 (`capture-433.cu8` looped, 160×45, 15 s, `smoke.py --keys 1`, twice each) | no rule 38 and 39%; one LPD channel recorded (a file every 2.92 s, one at a time) **42%** both times; a rule recording the whole ISM band, four at once all the time (`record::AT_ONCE`) **86 and 87%**, a fifth of it in the kernel (sys 0.5 → 2.3 s: a copy of every read per recording, and their allocations). On the Mac the downconverter alone is 5.7 ns a sample for a narrow band (`bench_downconverter`), 21.5 for 200 kHz |
| The novelty detector's usual picture at the start (a day of an LPD-like band: 7 million events in a 457 MB `events.db`) | `SELECT DISTINCT` of their buckets and cells over the events: 1.4 s on the Mac, so 5–10 times that on the CM4 and a week's more — hence the `heard` table, written beside the events: 11 201 rows for that day, read in a moment |
| The panorama with the generator (Mac, `--snapshot --screen 7`) | 430–440 MHz: 6 pieces, 0.4 s a pass; 24–1766 MHz: 908 pieces, 56 s a pass (a piece is 62 ms of samples: 5 to settle, 50 measured, the reads' rounding). The app sweeping 430–440 MHz at 120×40: 11% of one core |
| The panorama with the RTL-SDR on the CM4 (`sdr-viewer-rx.sh --gain 30 --sweep … --snapshot 160x45 --screen 7 --secs 20`, 430–440 and 902–928 MHz) | 325 pieces in 20 s of samples, some 44 s of the app's run (51.5 s with the hub's switch and the device's opening): **some 135 ms a piece**, 62 of samples and some 75 of the driver's retune (cancelling its transfers, the tuner's registers, the buffer's reset). So 430–440 MHz some 0.8 s a pass, 902–928 some 1.9 s, the whole tuner some 2 minutes. Nothing lost. Two runs need the hub back at 12M between them: 8 s was not enough once ("the hub did not come up at 480M") — wait for `sdr-hub-speed status` |
| `sdr-mesh`'s protobuf types (`build.rs`: `protox` + `prost-build`, ~10 500 lines of Rust) | ~10 s on a clean debug build of the crate; nothing on later builds unless `proto/` changes |
| The Meshtastic pulse on the Mac (`smoke.py --keys $'6\x1b[B\x1b[B-+?1' --secs 8 -- --mesh=192.168.1.246`, the device's node over the LAN) | 0% of one core, 23 KiB to the terminal in 8 s |
| The Meshtastic pulse on the CM4 (`smoke.py --keys 6`, and with two downs, 160×45, 15 s, `-- --mesh=127.0.0.1`; 17 nodes) | **0%** of a core (0.05 s in 15 s), 16–17 KiB to the terminal |
| The novelty detector on the CM4 (`capture-433.cu8` looped, 160×45, 15 s, PR #41's build and PR #42's side by side, twice, each with a fresh `--db`) | nothing measurable: spectrum (`--keys 1`) 39 and 38% before, 38 and 38% with it; log (`--keys 5`) 27 and 27% before, 27 and 28% with it. Judging some 60 events a second against a day's history (the demo above) is in the same noise |
| The strip's novelty on the CM4 (`capture-433.cu8` looped, 160×45, 15 s, `smoke.py --keys 2`, PR #43's build and PR #44's side by side, twice, each on a copy of one database made "yesterday": some 25–65 channels with something new) | nothing measurable: 26 and 25% of a core before, 26 and 26% with the marks and the yellow columns |
| The decoders' bridge on the CM4 (`bench-on-device.sh`, at full clock) | the bridge (narrowing, 16-bit pairs, the pipe) **39 ns a sample = 9.4%** of a core at 2.4 MS/s with the window off the band's middle; the downconverter alone 35.4 ns for it, **27.9 with the window in the middle** (nothing turned: the usual `--center 433.92M`), 57.8 for a 200 kHz band (86 before the filters' eight lanes), 17.9 for a narrow one (23.5). Tried and not taken, as they gained nothing there: the samples' parts apart with fused multiply-adds in vectors, four phasors, one pass for both parts. `rtl_433` itself on the window some 3% of a core. Live on the CM4, 160×45, 15 s, PR #46's build and PR #47's side by side, twice: `capture-433.cu8` looped, screen 8 (`--keys 8`) **41–42%** of a core against 24% with `--no-rtl433` and 24% before; the spectrum (`--keys 1`) 55% against 37 and 37–38%. The generator: screen 8 52% against 34 (30 before: its remote costs some 4), the spectrum 64 against 46 (43). By thread, live: the reader 22–23 → 25% (the copy it hands over), the bridge's 14%, `rtl_433` 3% — a light load runs at the governor's lower clock. `rtl_433` over `capture-433.cu8` at the whole 2.4 MS/s: 0.98 s of a core for its 10 s. On the Mac the bridge is 7 ns a sample |
| APRS on the CM4 (generator at `--center 144.8M`, 160×45, 15 s, PR #53's build and PR #54's side by side, twice) | screen 8 (`--keys 8`) **42–43%** of a core with direwolf, against 48–50% for #53's, which ran `rtl_433`'s window at 144.8 MHz; the spectrum (`--keys 1`) 55% against 61–62%. direwolf 1.7 alone over 120 s of sound at 24 kS/s, unpaced: 3.0 s of a core, 2.5%. On the Mac the app played at 144.8 MHz, screen 8: 21% |
| RDS on the CM4 (`fm-101-g1.cu8` looped at `--center 101M`, 160×45, 15 s, PR #56's build and PR #57's side by side, twice) | screen 8 (`--keys 8`) **39–40%** of a core with the stations in turn, against 42–44% for #56's, which ran `rtl_433`'s window at 101 MHz; the spectrum (`--keys 1`) 51% against 54%. redsea alone over 19.7 s of a station's MPX: 1.08 s at the app's 171 429 S/s (5.5%, it resamples), 0.69 s at its own 171 000 — on the air it read as many groups at either |
| Listening on the CM4 (160×45, 15 s, PR #58's build with `--keys 1` and PR #60's with `--keys 1` and `--keys l` side by side, twice; the sound to a stand-in `aplay`) | `fm-101-g1.cu8` looped at `--center 101M`, WFM: 49% of a core before, 51% without listening, **64%** listening; `vhf-167.cu8` at `--center 167.1M`, NFM: 52–53%, 50–51%, **57%**. `bench_listener` at full clock: NFM 15.8 ns a sample = 3.8% of a core, AM 15.3 = 3.7%, WFM 36.6 = 8.8% (on the Mac 3.9, 3.8, 6.8) |
| POCSAG on the CM4 (generator at `--center 166.35M`, 160×45, 15 s, PR #57's build and PR #58's side by side, twice) | screen 8 (`--keys 8`) **44–48%** of a core with multimon-ng, against 54–55% for #57's, which ran `rtl_433`'s window at 166.35 MHz; the spectrum (`--keys 1`) 53–61% against 65–66%. multimon-ng alone over 60 s of noise at 22 050 S/s, every POCSAG rate searching: 1.57 s, 2.6% of a core |
| AIS on the CM4 (`air-162-60s.cu8` looped at `--center 162M`, 160×45, 15 s, PR #52's build and PR #53's side by side, twice) | screen 8 (`--keys 8`) **31%** of a core with AIS-catcher, against 41–43% for #52's, which ran `rtl_433`'s window at 162 MHz; the spectrum (`--keys 1`) 38–39% against 54–55%. AIS-catcher alone over the minute at 96 kS/s, unpaced: 1.8 s of a core for 60 s, 3%. The snapshot of the minute: 1.3 s on the Mac |
| The ADS-B decoder on the CM4 (`bench-on-device.sh sdr-decode bench_adsb`, the demo at 1090 MHz, full clock) | **7.3 ns a sample = 1.7%** of a core at 2.4 MS/s: 45 at first, 23.6 with the first pulse looked at alone, 7.3 with powers instead of magnitudes in the search. On the Mac 1.4 ns. Live on the CM4 (generator, 160×45, 15 s, screen 8, twice): at `--center 1090M` **39%** of a core with ADS-B, against 50–51% for PR #50's build there, which ran `rtl_433`'s window at 1090 MHz and turned the phasors of carriers beyond the band; at 433.92 MHz 53–55% |
| GPS on the CM4 (generator, 160×45, 15 s, PR #62's build with and without `--no-gps`, twice, the module's 3D fix through `gpsd`) | nothing measurable: the spectrum (`--keys 1`) 58–59% of a core against 58%, screen 8 (`--keys 8`) 50% against 50%. A snapshot of `air-162-60s.cu8` at `--center 162M --screen 8 --secs 60 --gps localhost` there told 25 ships' distances, the same as worked out apart from the app |
| The `.deb` from CI (PR #64, stripped) | arm64 **2.1 MB** (xz), 5.6 MB installed; amd64 2.5 MB. With the map (`v0.1.1`): arm64 **3.3 MB**, amd64 3.7 MB. With what it recommends, on Ubuntu 24.04: 53 packages, 63 MB (`rtl-433` brings SoapySDR's modules: UHD, bladeRF, LimeSuite…) |
| The map's land on the CM4 (`bench-on-device.sh sdr-map`, 160×80 pixels) | **2.7 ms** a map of a town or of 200 km (the continent's ring is turned into pixels whole), 3.4 ms a continent, 17 ms the world; kept while the view stays (`LandCache`), so once a source moves or a key zooms. Reading the world compiled in: 27 ms, once, at the first map. On the Mac (generator, 160×45, 12 s, screen 8, `smoke.py --keys 8`, `8v`, `8v---`): 24, 25, 25% of a core. **On the CM4** (PR #67's build, generator at `--center 1090M`, 160×45, 15 s, twice): 37 and 42% the list, **38 and 43%** the map, 49 and 43% the map zoomed out thrice |
| Static aarch64 binary from CI | 8.6 MB with the map (PR #67); 6.7 MB with ADS-B, AIS and APRS (and the generator's APRS sound, 38 kB); 6.4 MB with the `rtl_433` bridge; 6.0 MB with the novelty detector; 5.9 MB with the mesh's database; 5.7 MB with the mesh client; 5.3 MB with periodicity; 5.1 MB before (4.8 before the `toml` crate, 2.4 before SQLite) |

On the Mac with its USB receiver (2026-12-27, M-series, 160×45, 2.4 MS/s
at 434.2 MHz): the spectrum 19% of a core, 10 s of samples in 11.5 s of
run with none lost, a panorama pass of 430–440 MHz 0.8 s. The archive is
4.1 MB, the binary in it 7.2 MB, macOS 11 or later, system libraries
alone.

Telling what channels carry (2026-12-28, the Mac, 160×45, 12 s, `smoke.py
--keys 2`, a synthetic band of nine signals on all the time, twice): 13 and
18% of a core before, 19 and 22% with it. On the CM4 not measured: a
channel's second is the narrowing of 2.4 M samples, some 60 to 85 ms there,
four a second at most (two, twice a second).

On the Atom N450 (2026-12-27, the receiver at 2.4 MS/s, 160×45, 15 s, no
decoder installed): spectrum 83% of a core of its two threads (0.12 s of
samples lost in all), channels 75%, log 74%, decoders 73%; 10 s received
in 11.5 s of run. With the decoders (20 s; the decoder's process is in
the number): spectrum with `rtl_433` 106% (0.14 s lost), screen 8 with
`rtl_433` 95%, with multimon-ng 96%, ADS-B 90%, listening to WFM at 101
MHz 88% (0.15 s lost). That was
with Lubuntu's updater (`apt-get -s full-upgrade`, again and again) taking
a whole thread; without it, listening on the spectrum: NFM 111–119%, WFM
137–144%, the machine 68–75 and 84–89% busy, and not one break in the
sound; at `--rate 1.2M` WFM 101%, 62%. With one thread kept busy, breaks
in 18 s, as they were / with the queue of 1 s and `aplay`'s buffer of
0.5 s / the same at 1.2 MS/s: NFM 10–11 / 1–2 / 0, WFM 14 / 5 / 0.

Before phasors and the noise table the generator took 70% of a CM4 core:
measure on the device, the Mac's numbers do not scale.

## Pitfalls that already cost time

- **A reset that looks like a fault may be a workaround.** The hub's fall
  to 12M was first taken for a hardware failure; it was the user's own
  udev rule. Look in `/etc/udev/rules.d` and ask before diagnosing.
- **A background SSH command keeps running after its first step is
  killed.** A `for` loop over sample rates went on for ten minutes and
  reset the hub again; give every device command its own `timeout -s KILL`.
- **`gh run download` without a run id takes the latest run that has the
  artifact** — another branch's binary. Always pass the id.
- **One synchronous USB transfer at a time loses ~10% of the samples** at
  2.4 MS/s on the CM4; check that N seconds of samples arrive in N seconds.
- **The scale must fit the receiver**: with 70 dB the floor of an 8-bit
  receiver glowed and real signals drowned; a photo of the device showed
  it, the snapshot tests did not.
- **`cargo fmt` reflows code**, so a scripted edit anchored on the text as
  written stops matching: assert the anchor occurs exactly once.
- **A CPU number without its screen is worthless.** The detector's cost
  was first "measured" with the smoke's default keys, which leave the app
  on a placeholder, and compared with numbers taken on the spectrum. Name
  the keys with every number, and re-measure the old build alongside.
- **"No device found" after a reboot is the SDR's power, not USB.** The
  AIO board's GPIO 7 was high in phase 0 only because the user had set it
  by hand; a boot leaves it undriven. Look at `pinctrl get 7` and at the
  shell history before suspecting the hub (`docs/hardware.md`, section 4).
- **A test's signals are tidy; the air next to a transmitter is not.**
  The detector matched an event against every bin it had ever touched.
  Every test passed, the LPD recording too; the user's handheld radio
  beside the receiver filled the band for a moment and its event then
  never ended. The user's own `events.db` (copy it, read it with
  `sqlite3` here) showed it at once: look there when something "sticks".
- **Look at what else runs before measuring a slow machine.** The first
  numbers of the netbook, and its broken sound, were an updater's:
  `ps -eo pcpu,args --sort=-pcpu` first, and the time a thread waits for a
  processor (`/proc/PID/task/*/schedstat`) beside what it uses.
- **A check from the Mac is not a check on the device.** The pulse
  worked against `--mesh=192.168.1.246` and failed on the device itself:
  there "localhost" is ::1 first and `meshtasticd` listens on IPv4 only
  (`client::tcp` now tries every address). Run the device's own case.
- **`meshtasticd` serves one API client.** A new connection closes the
  one before (its log: "Force close previous TCP connection"): a
  `--snapshot --mesh=192.168.1.246` from the Mac takes the user's own
  pulse, or their phone app, off the node. Ask before a live check while
  the user may be using it.
- **Two receiver runs in a row need the hub back at 12M between them.**
  `sdr-viewer-rx.sh` returns the hub in the background after the app
  exits, some 13 s; a second run 8 s after the first failed with "the hub
  did not come up at 480M" (2026-12-03). Wait for `sdr-hub-speed status`
  to say `hub 12M`.
- **A count of samples is not the clock.** An RTL-SDR's retune takes some
  75 ms in which no samples come: the panorama's first build counted
  samples alone and said 0.4 s a pass for 0.8; the stream's time after a
  sweep would have been behind. Measure on the device with the receiver.
- **`rtl_433` on its standard input**: with `-f` it decoded nothing; the
  window's frequency and rate go in the input's name
  (`-r cs16:433.92M:300k:-`). Its default least level took nothing under
  −25 dBFS from the generator's quiet window (`-Y minlevel=-50` now).
  Try a new option on a file first: `rtl_433 -r cs16:…:file.cs16`.
- **`smoke.py` without `--bin` builds the release first**: a comparison of
  an old build with a new one ran the new one twice (2026-12-30). Build the
  old one in a worktree with a `CARGO_TARGET_DIR` of its own and name both
  by `--bin`.
- **The database gives the newest first.** Screen 8 took what a device said
  from its latest message alone, so an aircraft of an earlier run had its id
  and no flight; the tests loaded one message a device. `load_history` sorts
  now: give a test's history in the order the store does.
- **A light thread's CPU on the Mac is noise.** The bridge's cost read
  20, 29, 32% in runs side by side: macOS moves a thread between its
  efficiency and performance cores. A bench of the code (`bench_`) or
  an unpaced `--snapshot` under `time` is steady; the app's own cost is
  for the CM4 to tell.
- **The CM4's "% of one core" is at its governor's clock.** `ondemand`
  runs a light load at 600–900 MHz, not 1.5 GHz: the bridge's thread read
  17% live and its work 9.4% at full clock. Compare builds side by side
  (the same load, the same clock), and size DSP by its ns a sample at full
  clock (`scripts/bench-on-device.sh`).
- **What vectorizes on the Mac may not on the CM4, and the asm may lie.**
  The Mac's target is tuned for Apple's cores; the device's is generic
  aarch64 (`aarch64-linux-android`, installed, emits the same code). With
  the release profile's thin LTO, `--emit asm` shows the code before the
  link, where nothing is vectorized: emit with
  `CARGO_PROFILE_RELEASE_LTO=false`. And a vectorized loop gained nothing
  on the A72 here: measure there before keeping the complexity.
- **A ready-made decoder's pipes may hold it back.** AIS-catcher read
  from stdin decodes blocks of 6 MB (16 s at 96 kS/s) and writes its
  stdout through stdio's buffer: in a pipe its lines came only when the
  input ended. Try a decoder paced as the air is, input left open,
  before trusting a file's result; AIS-catcher's rtl_tcp input and UDP
  output were made for that.
- **A network output may share by default.** AIS-catcher with `-u` and
  no `-X` connects to aiscatcher.org's hub (only a local SDR's messages
  would go there); `-X off` always. Read a new tool's log for
  connections it makes.
- **direwolf keeps 99 characters of its configuration's name** and
  reads the rest of a longer `-c` path as missing: macOS's temp
  directory alone is 49. It is started in the directory of its file.
- **A recording to look at a channel is not centred on it.** The first
  two minutes at 144.800 MHz were recorded centred there, the channel
  on the receiver's spike; `rtl_fm` tunes beside it by itself.
- **A thread test can race only on CI's runner.** The AIS bridge test
  passed 200 times of 200 on the Mac and failed on CI: the stream's
  position was stored after the write a fake decoder answered at once.
  Store what another thread reads before the I/O it reacts to. And
  Ubuntu's `sh` may keep a child under it (`sh -c 'sleep 60'`): killing
  `sh` leaves the child holding its pipes — never wait on the pipes of
  a process the app ended itself.
- **Haifa's FM stations overload the receiver.** At gain 15 a third of
  the samples were at full scale and redsea read the weaker stations
  hardly; at 0.9 dB none, and every station with RDS read all its
  groups. Record and receive the broadcast band at `--gain 1`; the
  panorama at gain 20 showed −1 dBFS peaks.
- **A station's median power is not its presence.** FM's envelope is
  constant: in a pause, or quiet music, a station shrinks to its
  carrier, and the median of its 100 kHz falls to the noise — Kan's
  classical station at 98.5 MHz, the strongest there, was missed so.
  The mean power is its carrier's, whatever it plays.
- **A Mac has no `timeout`, and no `lsusb`.** Bound a run with `--secs`,
  or `perl -e 'alarm shift; exec @ARGV' 60 CMD`; `ioreg -p IOUSB` lists
  USB.
- **Nothing decoded is not a broken decoder.** RDS read nothing on the
  Mac's antenna; `rtl_fm … | redsea` read nothing there either, and the
  generator's stations were read: try both before the code.
- **multimon-ng before 1.3.1 reads no page from a pipe** fed in small
  pieces (Ubuntu 24.04 has 1.3.0; found by CI's `decoders`); from a file
  it reads the same sound. It holds one sample back, and loses a step
  whenever the rest of a read is no multiple of its subsampling (2, 5):
  `pocsag::Sound` hands over one sample, then whole tens. The first
  mending had the tens without the one and changed nothing: reproduce with
  the program itself, its arguments and the pieces' true size (300 bytes)
  before believing the reason.
- **A test's path under `/dev/null` can be made on Windows** (`\dev\null`
  is a directory like any other): what must not be writable is below a
  file (`Cargo.toml/iq`). A process's status is "exit code" there, "exit
  status" elsewhere. `.gitattributes` keeps every line end as it is.
- **PowerShell takes the first bare argument for the first parameter**:
  `decoders.ps1 direwolf` put everything into a folder `direwolf` until
  `PositionalBinding = $false`.
- **`rtl_test -p` on the Mac is wrong**: 151 ppm for nine minutes, where
  GSM base stations and a station's frames say 100.9. Measure a crystal by
  something on the air (`scripts/crystal-ppm.py`).
- **`rtl_sdr -g 0` is the automatic gain**, not the lowest: `-g 1` is. A
  recording of a radio in the next room was lost to it.
- **`smoke.py` spreads its keys over the whole time**: a check of what
  follows the last key wants `--pause`, or it looks at nothing.
- **What a computer sends out looks like stations.** Beside the Mac: a
  carrier with steady tones at 124.800 and 124.987 MHz (told AM at first),
  a power supply's comb of 67 kHz near 445 MHz (told OOK). A voice is told
  by its loudness changing over 50 ms pieces, which no hum's does. And a
  strong signal's event is wide — 33 kHz for a pager of ±4.5 at 50 dB over
  the floor: judge its width by where its power is.
- **The receiver's automatic gain moves the whole band's noise**, 15 dB in
  a moment when a transmitter beside it stops (a bare run on the Mac is on
  auto gain). The floor took ten seconds to follow, the band was one event
  meanwhile, and that made a channel of 2.4 MHz which took every signal,
  the user's own voice too (2026-12-28). Now a rise that nearly every
  segment of the floor shares is followed in 0.1 s, and nothing wider than
  600 kHz makes a channel. A strange row: look at its `width_khz` in the
  channels file first.
- **Hiding what is not told hides a mistake of the telling too.** The
  user's radio was gone from screen 2 when only channels told had rows
  (2026-12-28): spoken into softly (40 to 180 Hz of deviation), for one or
  two seconds, it was asked about once or twice, behind dozens of its own
  harmonics. Record the real thing (a minute with `rtl_sdr` while the user
  speaks) and judge every second of it before changing a threshold: two of
  its eight transmissions had no word in them.
- **An overloaded receiver makes harmonics in the band**: a signal at
  offset f is seen at −3f, 5f, −7f…, the third 16 dB below, and it speaks
  as the signal does. While samples clip only the strongest is judged.
- **zsh**: `"$H:path"` applies a modifier to `$H`; write `"${H}:path"`.
  And `set -- $var` does not split `$var` (`${=var}` does); a loop over
  "FILE FREQ" pairs is a bash script.
