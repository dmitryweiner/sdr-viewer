#!/usr/bin/env python3
"""What the app's sound was, without a speaker: runs the app through
smoke.py (beside this script) with a stand-in `aplay` first on the PATH,
which keeps the sound it is given, then prints how long it was, its level
every 100 ms (the squelch shows as 0.00) and the amplitude of each tone
asked for, of full scale, over the loud part; with --speech, how like the
speech sent the last 3 s of the sound are: 0.5 and more is that speech,
0.3 and less is another, noise, or the wrong mode. Needs Python 3 with numpy,
so on the device too; nothing is played there.

    scripts/heard.py [--secs 6] [--keys l] [--tones 400,1100] [--keep FILE]
                     [--pause SECS] [--speech WAV] [--bin PATH] [--no-build]
                     -- APP-ARGS
    scripts/heard.py --tones 400,1100,2900,7300 -- --demo --center 99.6M
    scripts/heard.py --secs 6 -- --demo --center 166.35M   # the demo's pager
    scripts/heard.py --speech s.wav …   # a band of scripts/make-air.py
    scripts/heard.py --bin ./sdr-viewer -- fm-101-g1.cu8 --center 101M --loop
"""
import argparse
import os
import subprocess
import sys
import tempfile
import wave

import numpy as np

RATE = 48_000


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--secs", type=float, default=4.0, help="run time before q")
    parser.add_argument("--keys", default="l", help="keys pressed, as smoke.py takes them")
    parser.add_argument("--size", default="120x40", help="COLSxROWS")
    parser.add_argument("--tones", default="", help="Hz to measure, comma-separated")
    parser.add_argument("--pause", type=float, help="seconds between the keys, as smoke.py")
    parser.add_argument("--speech", help="the WAV that was sent, to compare")
    parser.add_argument("--keep", help="keep the raw sound here (16-bit, 48 kHz)")
    parser.add_argument("--bin", help="run this binary instead of building one")
    parser.add_argument("--no-build", action="store_true")
    parser.add_argument("app_args", nargs="*")
    args = parser.parse_args()

    with tempfile.TemporaryDirectory(prefix="heard-") as scratch:
        raw = args.keep or os.path.join(scratch, "sound.raw")
        stand_in = os.path.join(scratch, "aplay")
        with open(stand_in, "w") as script:
            script.write(f"#!/bin/sh\nexec cat >> '{raw}'\n")
        os.chmod(stand_in, 0o755)
        if os.path.exists(raw):
            os.remove(raw)
        smoke = [sys.executable, os.path.join(os.path.dirname(__file__), "smoke.py"),
                 "--size", args.size, "--secs", str(args.secs), "--keys", args.keys]
        if args.bin:
            smoke += ["--bin", args.bin]
        if args.pause is not None:
            smoke += ["--pause", str(args.pause)]
        if args.no_build:
            smoke.append("--no-build")
        env = dict(os.environ, PATH=scratch + os.pathsep + os.environ["PATH"])
        ran = subprocess.run(smoke + ["--", *args.app_args], env=env)
        if not os.path.exists(raw):
            sys.exit("no sound: the player was never started")
        sound = np.fromfile(raw, dtype="<i2").astype(float) / 32767
    report(sound, [float(hz) for hz in args.tones.split(",") if hz])
    if args.speech:
        last = sound[-3 * RATE:]
        like = f"{likeness(last, args.speech):.2f}" if np.any(last) else "no, silence"
        print(f"like the speech sent: {like}")
    sys.exit(ran.returncode)


def likeness(sound, path):
    """How `sound` goes with the best place of the speech at `path`, played
    round and round: the correlation of their spectrograms."""
    with wave.open(path) as file:
        speech_rate = file.getframerate()
        speech = np.frombuffer(file.readframes(file.getnframes()), "<i2") / 32768

    def spectrogram(sound, rate):
        # 25 ms a row, 400 to 2 600 Hz: the band every mode keeps.
        size = rate // 40
        rows = sound[:len(sound) // size * size].reshape(-1, size) * np.hanning(size)
        rows = np.abs(np.fft.rfft(rows, axis=1))[:, 10:66]
        return np.log(rows + 0.01 * rows.max())

    heard = spectrogram(sound, RATE)
    sent = spectrogram(speech, speech_rate)
    round_ = np.vstack([sent] * (2 + len(heard) // len(sent)))
    return max(np.corrcoef(round_[at:at + len(heard)].ravel(), heard.ravel())[0, 1]
               for at in range(len(sent)))


def report(sound, tones):
    step = RATE // 10
    levels = [np.sqrt(np.mean(sound[at:at + step] ** 2))
              for at in range(0, len(sound) - step + 1, step)]
    print(f"{len(sound) / RATE:.2f} s of sound, peak {np.abs(sound).max():.3f}")
    print("level every 100 ms:", " ".join(f"{level:.2f}" for level in levels))
    loud = np.concatenate([sound[index * step:(index + 1) * step]
                           for index, level in enumerate(levels) if level > 0.01] or [[]])
    if tones and len(loud) > step:
        window = np.hanning(len(loud))
        spectrum = np.abs(np.fft.rfft(loud * window)) * 2 / window.sum()
        freqs = np.fft.rfftfreq(len(loud), 1 / RATE)
        for hz in tones:
            near = np.abs(freqs - hz) <= 20
            print(f"{hz:.0f} Hz: {spectrum[near].max():.4f}")


if __name__ == "__main__":
    main()
