# More to hear, the modulation told, channels worth a row

The users' asks (2026-12-28): USB and LSB on screen 1, and what else could
be heard (DMR?); the kind of a signal told by itself (a heuristic, no
neural network), so that something is heard; screen 2 makes too many
channels and people do not know what to do with them.

## Findings

- **Screen 2 lists every channel of the file**, whatever band is received.
  On the user's Mac the file has 991, none named: 262 in the FM band, 254
  in VHF, 218 around 1090 MHz, 138 around 433. It only grows.
- **The modulation is told surely from a second of signal** (a throw-away
  script: synthetic signals, real speech, 10–30 dB over the noise, 40
  tries each): a carrier, AM, NFM, two-level FSK and OOK 100% at 1 s; at
  0.05 s FSK and OOK 97–100%, AM and NFM 45–85%; four-level FSK (DMR's)
  75–100% at 1 s, taken for FSK when wrong; SSB 62–77% at 1 s, 90–100% at
  3 s. What told them: the envelope's variation with the noise's taken
  out, the share of the power in the strongest line, the symmetry of what
  is around it, the spread and the shape of the frequency's histogram.
- **Not proved on the air**: nine bands of 15 s each on the Mac's antenna
  held two bare carriers and little else. Recordings of voice are needed.
- **A known modulation alone does not empty screen 2**: short bursts of
  data are told surely, so the 66 channels of the LPD hopper would stay.
- **SSB wants finer tuning**: the cursor's step is 12 kHz, 750 Hz at the
  largest zoom; some 50 Hz are needed. The tuner begins at 24 MHz: CB and
  the amateurs' 28, 50, 144 and 432 MHz, no short wave.
- **DMR**: dsd-neo (GPL-3.0-or-later) reads sound from stdin, writes it to
  stdout, and has builds for Linux (x86-64, aarch64), macOS and Windows.
  Not tried. Its vocoder, AMBE+2, is said to be patented until 2028: not
  for our package, the user's to install.

## Decisions (the user's, 2026-12-28)

1. **Screen 2 shows what can be heard**: AM, NFM, WFM, SSB, CW. Data and
   what is not told are gathered all the same — the periodicity needs
   them —, the header counts them, a key shows them. Not taken: everything
   whose modulation is known; data as one row a group.
2. **Only the band received now.** Not taken: every band of this run; all
   of the file.
3. **The channels without a name already in the file are not shown until
   their modulation is told**; the file is not touched, and a new channel
   is written to it only once told. Not taken: removing them once; showing
   them as before.
4. **`l` on screen 2 opens the spectrum listening to the channel**, the
   cursor on it. Not taken: listening on the spot; no key.
5. **"Auto" is the sound's mode by default**: the band's mode at once, the
   one told after some second of signal; `M` steps from Auto through the
   modes. Not taken: Auto as one of the modes; a hint alone.
6. **USB, LSB and CW** are added.
7. **`,` and `.` move the frequency listened to by 50 Hz**, the arrows stay.
   Not taken: the arrows finer in those modes; more zoom.
8. **DMR goes to the backlog.**

Chosen by the agent, for the user to change:

- USB, LSB and CW have no squelch: their signals are weak and full of
  pauses, and the squelch leaves the receiver's middle out, where `Enter`
  puts a channel and where one of 3 kHz would be all but lost.
- On auto every mode but WFM has the squelch, a channel's wide: between two
  transmissions there is nothing to judge.
- The crystal of the user's receiver is some 100 ppm off (their radio's
  446.006 MHz is seen at 445.961): not corrected, the user's word — one
  tunes to what one sees. Since 2026-12-30 `--ppm` corrects it, at their
  word (`2026-12-30-crystal.md`).
- Digital voice counts as data until something here plays it.
- A bare carrier counts as not told: there is nothing to hear.
- A channel the user named is always shown (in its band).

## Steps, each its own pull request

- [x] USB, LSB, CW; `,` and `.`. Heard through the app on a synthetic band
      with speech on both sidebands; not on the air yet.
- [x] The modulation told (`sdr_dsp::modulation`) and "Auto", judged in the
      sound's thread. On speech by the Mac's `say`, 40 tries each: at 12 to
      30 dB all eight kinds 97–100%; at 8 dB AM 80% (else a carrier). On the
      user's handheld radio (45 s of 446.006 MHz: voice, and the key pressed
      in silence; noise put in, as the receiver was overloaded and its
      envelope lost): the silence is always a carrier, a plain voice always
      FM, a soft one FM at 25 dB and half the time a carrier at 12 — which
      changes nothing for the ear. Not yet: AM and a sideband from the air.
- [ ] Screen 2: decisions 1 to 4, planned in
      [2026-12-28-channels-screen.md](2026-12-28-channels-screen.md).
