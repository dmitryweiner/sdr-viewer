# Hardware notes (phase 0)

What was found on the user's uConsole on 2026-11-12, following
[hardware-check.md](hardware-check.md). Read-only checks over SSH; nothing
was installed or changed on the device apart from `~/sdr-viewer-check/`
(our binary and two scripts).

Status: done. The RTL-SDR works only while the hub runs at 480M, which
kills the built-in keyboard (section 5); the app receives through
`sdr-viewer-rx.sh`, which switches the hub for the time it runs.
`meshtasticd` runs on the LoRa radio since 2026-11-15 (section 6); GPS
(7) since 2026-12-06, powered only while needed (`gps.sh`).

Installed on the device since, with the user's permission: `rtl-sdr`
2.0.2, `gpsd` 3.25, `gpsd-clients` (Debian packages); `meshtasticd`
2.7.26 from the Meshtastic repository (section 6); `rtl-433` 25.02
(2026-12-03, for phase 7's bridge; it brought SoapySDR's modules, whose
udev rules are for other receivers' USB ids, not the RTL-SDR's, and a
modprobe file that blacklists `hackrf`); AIS-catcher 0.70 (2026-12-04,
the project's `.deb` for Debian 13 arm64, for AIS: it added
`/etc/udev/rules.d/rtl-sdr.rules` and `51-hydrasdr.rules`,
`libairspyhf1` and `libpq5`); `direwolf` 1.7 (2026-12-04, Debian's,
for APRS). Since 2026-12-04 the user allows installing whatever the
work needs. `sudo` works without a password there.

## 1. System

| | |
|---|---|
| Module | Raspberry Pi Compute Module 4 Rev 1.0, 4 × Cortex-A72, 600–1500 MHz |
| RAM | 8 GB (the plan assumed 4) |
| OS | Debian 13 (trixie), kernel 6.12.62-v8+, aarch64, glibc 2.41 |
| Desktop | labwc (Wayland) + Xwayland |
| Terminal | lxterminal 0.4.1 on VTE 0.80 (VTE supports truecolor) |
| Disk | 29 GB, 16 GB free |
| User | in `plugdev`, `gpio`, `spi`, `i2c`, `dialout` |

Not installed: `rtl-sdr` tools, `rtl_433`, `meshtasticd`, `gpsd`,
`aiov2_ctl`, Rust. Python 3, `pinctrl` and `gpioget` are there.

## 2. Terminal

`scripts/term-check.sh` in lxterminal on the device's screen (the user's
photo, 2026-11-12): `COLORTERM=truecolor`, the gradient is smooth, bars,
half blocks, Braille and box lines all draw.

**The default font gives 79 × 20 cells**, below the app's 80 × 24 minimum,
so out of the box the app only says "too small". The plan's 160 × 45
needs an 8 × 16 px font. Open: ship a font setting / launcher with the
app, or make the layout work from about 79 × 20.

## 3. Our binary and its cost

The static musl binary from CI (`sdr-viewer-aarch64`) runs as is.
`smoke.py --keys '' --secs 20`: the app with the demo generator at
2.4 MS/s, 160×45, idle.

| Generator | CM4, one core | Dev Mac |
|---|---|---|
| `sin_cos` per tone, Box–Muller per sample (phase 1) | **70%** (~290 ns/sample) | 25–30% |
| Phasors and a noise table | **8%** | 6% |

The terminal's own cost was not measured: the smoke runs in a pty without
a window.

## 4. AIO V2 power

`aiov2_ctl` is not installed. The pins as found (`pinctrl get`):

| GPIO | Module (plan) | State |
|---|---|---|
| 7 | SDR | output, high |
| 16 | LoRa | output, high |
| 27 | GPS | output, high |
| 23 | internal USB | **input, pulled down, low** |

SDR, LoRa and GPS were powered then, and the RTL-SDR was on the bus —
**because the user had set the pins by hand** (`sudo pinctrl 7 op`,
`sudo pinctrl 7 dh`, the same for 27 and 16; it is in the shell history).
Nothing sets them at boot: after the reboot of 2026-11-13 GPIO 16, 23 and
27 were inputs pulled low, GPIO 7 was back at its boot function
(`SPI4_SCLK`, low), `0bda:2838` was not in `lsusb`, and the app said
"No device found at index 0". `sdr-hub-speed high` now drives GPIO 7 high
itself and waits for the receiver to appear — installed and tried on
2026-11-14: with the pin low and no receiver in `lsusb`,
`sdr-viewer-rx.sh --snapshot 100x30 --secs 3` received its 3 s (29 frames,
nothing lost) and the hub was back at 12M; the pin stays high afterwards,
and the receiver stays in `lsusb` at 12M. (In `dmesg` the receiver shows
up once at every boot, 3.6 s in, and is gone by the time anyone looks.) Why GPIO 23 is an input while
USB works is still not known.

GPIO 7 doubles as the clock of SPI4, the bus of `/dev/spidev4.0`. Phase 0
took that for the LoRa radio's bus; it is not: the radio is on SPI1
(section 6), so the SDR's power and the LoRa radio do not share a pin.
They are still never used together — the user's decision (the plan's
section 12), not a constraint of the board.

## 5. RTL-SDR

- On the bus: `0bda:2838`, strings `HackerGadgets` / `AIO_V2 Ext`, serial
  25120901. Tuner: **Rafael Micro R820T** (`rtl_test -t`), 29 gain steps,
  0–49.6 dB.
- The user may open it (ACL `user:dmw:rw-`); no udev rule of ours needed.
- The kernel's `dvb_usb_rtl28xxu` is bound to it and nothing blacklists it,
  but `librtlsdr` detaches the driver itself, without root, and reattaches
  it on exit. Our source must do the same.
- `rtl-sdr-rs` 0.4 (pure Rust on `nusb`) works with it: our static binary
  receives at 2.4 MS/s without loss (30 s of samples in 30.0 s) through
  queued transfers; one synchronous transfer at a time lost about 10%.
  The crate does not detach the kernel driver, so `sdr-hub-speed high`
  unbinds it.

### The hub is forced to 12 Mbit/s on purpose — and the RTL-SDR needs 480

This device's mainboard hub (Genesys `05e3:0608`) has a defect: bit 6 of
every byte passing through its Transaction Translator reads as 0, which
corrupts all full/low-speed traffic (keyboard, trackball) whenever the
hub's uplink runs at high speed. The user's workaround
([gist](https://gist.github.com/dmitryweiner/1023d39419e7ebb90be3388e3d979f67)):
`/etc/udev/rules.d/99-dwc2-force-fs.rules` runs
`/usr/local/sbin/dwc2-force-fs.py`, which sets `HCFG.FSLSSUPP` in the dwc2
controller and resets the port whenever the hub appears at 480M. That is
the "disconnect, power cycle, back at full speed" seen in `dmesg` at boot
and after every rebind. The proper fix is a mainboard replacement.

So on this device, until the mainboard is replaced:

| Hub uplink | Keyboard, trackball | RTL-SDR |
|---|---|---|
| 12M (the workaround, the normal state) | work | **no samples at all** |
| 480M | garbage descriptors, dead | **works** |

Measured at 12M: `rtl_sdr` wrote 0 bytes at 2.4 MS/s and 1.024 MS/s (hung,
ignored SIGTERM) and at 300 and 250 kS/s (12 s each). The RTL2832U
enumerates at full speed (bulk IN `0x81`, 64-byte packets) but does not
stream; every attempt also made the hub re-enumerate, which drops the
keyboard for a second. Do not run RTL-SDR tools in this state.

Measured at 480M (`scripts/hs-probe.sh`: the udev rule set aside, the
controller rebound, everything restored on exit): the RTL-SDR enumerates
high-speed; `rtl_sdr` at 2.4 MS/s wrote 48 000 000 bytes in 10.9 s
including start-up; `rtl_test` over 8 s lost 5 samples per million. The
recording (433.92 MHz, gain 30 dB) is noise at about −39 dBFS, bytes
113–142, no clipping; the antenna was connected. Its spectrum (`--snapshot`) shows
real air: a noise floor of −71 dBFS per bin and about ten signals 22–28 dB
above it in max hold, several on the 25 kHz grid of the LPD433 channels
(434.153, 434.178, 434.228, 434.253 MHz) — so the tuner is where it was
asked to be. The
tuner prints `[R82XX] PLL not locked!` on opening — common with this tuner
and harmless: the data flows and the tuning is right (above). Our app plays that recording on the CM4 at 5% of one core.

What is installed on the device for this (2026-11-12):

- `/usr/local/sbin/sdr-hub-speed` — `scripts/hub-speed.sh`; since
  2026-11-14 the version that powers the SDR. The one before it is kept
  as `~/sdr-viewer-check/sdr-hub-speed.before-pr19`.
- One condition added to the user's rule
  `/etc/udev/rules.d/99-dwc2-force-fs.rules`:
  `TEST!="/run/sdr-viewer-high-speed"`. While that flag file exists the
  hub is left at 480M; `/run` is in memory, so a reboot always returns to
  12M. The original rule is kept in
  `~/sdr-viewer-check/99-dwc2-force-fs.rules.orig`.
- `~/sdr-viewer-check/sdr-viewer-rx.sh` — switches to 480M, runs
  `sdr-viewer --rtlsdr`, and a watcher switches back when the app exits,
  however it exits. Each switch takes about 6 s.

Agreed with the user (2026-11-12): until the mainboard is replaced the app
gets a **"reception without the keyboard" mode** — it lets the hub run at
480M while receiving and restores 12M afterwards; control over SSH or a
Bluetooth keyboard meanwhile.

## 6. LoRa

Set up on 2026-11-15 (phase 5). The SX1262 is on **SPI1** —
`/dev/spidev1.0`, GPIO 18–21 — as the HackerGadgets packages configure it
(`meshtastic-mui` in `ak-rex/ClockworkPi-apt`, which `aiov2_ctl
--add-apps` installs, for the V1 and the V2 board alike). Phase 0 found
only `/dev/spidev4.0` (the uConsole's overlay), because `config.txt` has
no `dtoverlay=spi1-1cs`; it still has none: `scripts/lora.sh on` loads
the overlay at run time.

`meshtasticd` 2.7.26 comes from the Meshtastic repository on OBS, as the
HackerGadgets package adds it: `/etc/apt/sources.list.d/network:Meshtastic:beta.list`
(`Debian_13`) and its key in `/etc/apt/trusted.gpg.d/network_Meshtastic_beta.gpg`.
The package enables its service; it is disabled again (`systemctl disable
meshtasticd`), so nothing starts at boot. The radio's file is
`/etc/meshtasticd/config.d/hackergadgets-aio.yaml`:

```yaml
Lora:
  Module: sx1262
  DIO2_AS_RF_SWITCH: true
  DIO3_TCXO_VOLTAGE: true
  IRQ: 26
  Busy: 24
  Reset: 25
  spidev: spidev1.0
```

- **Power first.** The radio's power is GPIO 16, low after a boot;
  `meshtasticd` looks for the radio once, at its start, so it starts
  after the power (`sudo ~/sdr-viewer-check/lora.sh on`; `off` stops it
  and cuts the power). With the power on, Reset (GPIO 25) reads high.
  After a reboot nothing of it is up — no power, no `spidev1.0`, no
  daemon (so it was on 2026-11-15 after a reboot at 15:45) — until
  `lora.sh on`, as root. Without root only the power pin switches (the
  `gpio` group may), the overlay does not load; the script now refuses
  instead. `systemctl start meshtasticd` without the radio makes it log
  `No sx1262 radio` and crash (segfault); systemd restarts it five
  times and gives up (`start-limit-hit`), so a later restart fails too
  until `systemctl reset-failed meshtasticd`, which `lora.sh on` does
  first. Both happened that evening, and the user's `lora.sh on` (without
  `sudo`) left `spi: none`, `meshtasticd: failed`.
- For an API client that is away `meshtasticd` keeps at most 100
  packets (`MaxMessageQueue` of its config); then it drops what it hears
  and logs `ToPhone queue is full, drop packet`, once a packet (on
  2026-11-15 from 14:29 until a client connected at 14:44).
- Its log then says `SX126x init result 0`, `sx1262 init success`, `API
  server listen on TCP port 4403`.
- The node (`!015b8900`, "Meshtastic 8900", firmware 2.7.26, hardware
  `PORTDUINO`) is set as the plan's section 12 says: region US, preset
  MediumFast, slot 70 = 919.375 MHz, hop limit 7, role `CLIENT_MUTE`
  (it relays nothing; it sends its own node info, every 3 h by default).
  Set with the Meshtastic CLI from the dev Mac over the network
  (`meshtastic --host 192.168.1.246 --set …`): nothing else is installed
  on the device for it. Until the region was set the node did not
  transmit.
- **The API is open to the local network**: `meshtasticd` listens on
  `0.0.0.0:4403`, without a password; anyone on the LAN can read and
  change the node. That is also how the app is developed on the Mac.
- The Python CLI's connection sometimes broke (`Broken pipe`) and
  reconnected by itself.

## 7. GPS and clock

Read-only checks on 2026-12-06, with the module unpowered (nothing
changed):

- **Power: GPIO 27**, the AIO V2's GPS rail (HackerGadgets' `aiov2_ctl
  GPS on` drives the same pin with `pinctrl`). Found an input pulled
  low: nothing sets it at boot, so the module is off. In phase 0 the user
  had powered it by hand (`sudo pinctrl 27 op`, `sudo pinctrl 27 dh` in
  the shell history).
- **The UART: `/dev/ttyS0`**, the CM4's mini UART on GPIO 14 and 15
  (`TXD1`, `RXD1`, alt 5; `/dev/serial0` → `ttyS0`; `enable_uart=1`
  under `[pi4]` in `config.txt`). The PL011 is `ttyAMA1`, taken by the
  Bluetooth (serdev). On the ClockworkPi forum people with the AIO board
  on a CM4 read the GPS on `ttyS0` at 9600 baud; not seen here yet.
- **It is the kernel's console.** `cmdline.txt` has
  `console=serial0,115200`: the kernel writes its messages into the
  module's input, and systemd's getty generator makes
  `serial-getty@ttyS0` of it (`enabled-runtime`) — an `agetty` at
  115 200 baud that holds the port (`fuser`: it alone) and would take the
  module's sentences for login names. Without that word in `cmdline.txt`
  neither comes after a reboot. `ModemManager` runs and does not hold
  the port.
- `gpsd` 3.25 with `gpsd-clients` (`/usr/sbin/gpsd`): `DEVICES=""`,
  `gpsd.service` inactive, `gpsd.socket` enabled — it starts at a
  client's connection, with no device.
- `meshtasticd`'s `config.yaml` has its GPS section commented out
  (`SerialPath: /dev/ttyS0`): the node does not read the GPS.
- No PPS device (`/dev/pps*`) though the kernel has `pps_core`. Whether
  the board wires the module's PPS output to a GPIO is not known.
- **The clock**: no RTC device (`/dev/rtc*`; `timedatectl`: "RTC time:
  n/a"; the AIO V2 has an RTC, not set up), no `fake-hwclock`. At the
  boot of 2026-12-06 the journal began at 13:10 and NTP set the clock at
  15:16: the time was some two hours behind until the network came.
  Offline the events' wall-clock times would be as wrong. At the boot
  of 2026-12-17 the clock began at 2026-12-09 12:33, eight days
  behind, until NTP at 09:19.

Set up the same day at the user's word:

- `console=serial0,115200` removed from `/boot/firmware/cmdline.txt`
  (the file before is `cmdline.txt.before-gps` beside it), and
  `serial-getty@ttyS0` stopped; after a reboot neither comes back. Until
  the first reboot the running kernel still has its console there.
  After the user's reboot (2026-12-17): `console=tty1` alone, no getty
  on `ttyS0`, the port `root:dialout 0660` and held by none.
  Stopped, `agetty` had left the port `root:tty 0600`; it was set back
  to `root:dialout 0660` by hand, as udev makes it at boot.
- **The module**: NMEA 0183 at 9600 baud, once a second, GPS, GLONASS
  and QZSS (`$GN`, `$GP`, `$GL` talkers: `GGA`, `GLL`, `GSA`, `GSV`,
  `RMC`, `VTG`, `ZDA`), and `$GPTXT,01,01,01,ANTENNA OK`. Its model is
  not known: gpsd took it for a u-blox (it answers part of the UBX
  protocol — NAV-SOL and the like, not MON-VER) and switched it to
  binary, where it told no satellites and a default position of its
  own, 30° N 120° E. So gpsd runs read-only: `/etc/default/gpsd` has
  `DEVICES="/dev/ttyS0"` and `GPSD_OPTIONS="-n -b"` (the file before is
  `~/sdr-viewer-check/gpsd.default.before-gps`). A power cycle undoes
  whatever gpsd changed in the module.
- **The power**, the user's choice: only while needed, not at boot —
  `sudo ~/sdr-viewer-check/gps.sh on` (`scripts/gps.sh`) powers GPIO 27
  and starts gpsd, `off` stops gpsd and its socket and cuts the power,
  `status` tells the fix, the time and the satellites.
- The first power-up, indoors: in a minute it heard 6 satellites
  (GPS 11 and 12 at 21–28 dB-Hz, GLONASS 70, 77, 86 at 33–41) and gave
  the time from them (gpsd's `TPV` `time`, within the second of the
  NTP-set clock); **a 3D fix in about four minutes**, 7 satellites used
  of 11 heard.
- **gpsd's fix comes 0.86–0.88 s after its time** by the NTP-set clock
  (2026-12-17, 12 fixes: the module's sentences at 9600 baud): the app
  takes the GPS's time for the clock's only more than 10 s off.
- **PPS is on GPIO 6**: with the fix, a 100 ms pulse high once a second,
  low between (`pinctrl get 6` read every 3 ms; no other pin keeps that
  beat). The pin is in its SPI4 function (`SPI4_MOSI`, alt 3, like
  GPIO 7's `SPI4_SCLK` at boot), so the kernel's `pps-gpio` overlay on
  it would take it from SPI4 — a change of `config.txt`, not made.
