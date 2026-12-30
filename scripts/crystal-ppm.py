#!/usr/bin/env python3
"""How far off the receiver's crystal is, by GSM base stations: for --ppm.

Every GSM 900 station sends a pure tone 67 708 Hz above its carrier some 21
times a second, and its own clock is good to 0.05 ppm. This records the band
of the stations a piece at a time (rtl_sdr, 4 s each, about a minute and a
half in all), finds the tones and tells the ppm they agree on.

    scripts/crystal-ppm.py                 # the first RTL-SDR, no other
                                           # program receiving with it
    scripts/crystal-ppm.py --gain 20       # stations so near that they clip
    scripts/crystal-ppm.py --center 938.5M air.cu8       # a recording, 2.4 MS/s

Let the receiver warm up for some minutes first: the crystal moves with it.
Where no GSM 900 is on the air (the Americas) nothing is found.

`rtl_test -p` measures the same against the computer's clock and was found
50 ppm wrong on a Mac (2026-12-30: 151, by the stations 101).

Python 3 with numpy.
"""

import argparse
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np

RATE = 2.4e6
RASTER = 200e3
TONE = 67708.33
# Looked for so far on either side: a crystal's error and a little more.
MOST = 160.0
# The spectra: half the tone's length each, 500 Hz a bin.
LENGTH, HOP, BINS = 1200, 600, 4800
# The tone alone in its surroundings; so many times at least.
PURE, TIMES = 0.9, 6


def megahertz(text):
    return float(text.rstrip("Mm")) * 1e6


def record(center, gain, seconds, path):
    command = ["rtl_sdr", "-f", str(int(center)), "-s", str(int(RATE))]
    command += ["-g", str(gain), "-n", str(int(seconds * RATE)), str(path)]
    done = subprocess.run(command, capture_output=True, text=True, check=False)
    if not path.exists() or path.stat().st_size < RATE:
        sys.exit(f"rtl_sdr gave no samples:\n{done.stderr.strip()}")


def stations(path, center):
    """The (carrier, ppm, times) whose tone is heard in a recording."""
    raw = np.fromfile(path, dtype=np.uint8)[: int(20 * RATE)]
    raw = raw[int(RATE) :]  # half a second for the tuner to settle
    raw = raw[: len(raw) // 2 * 2].astype(np.float32) - 127.5
    samples = raw[0::2] + 1j * raw[1::2]
    window = np.hanning(LENGTH).astype(np.float32)
    hz = (np.arange(BINS) - BINS // 2) * RATE / BINS + center
    reach = RATE / 2 - 150e3
    carriers = np.arange(np.ceil((center - reach) / RASTER), (center + reach) / RASTER)
    found = {carrier: [] for carrier in carriers * RASTER}
    starts = np.arange(0, len(samples) - LENGTH, HOP)
    for some in np.array_split(starts, max(1, len(starts) // 500)):
        pieces = samples[some[:, None] + np.arange(LENGTH)] * window
        power = np.abs(np.fft.fftshift(np.fft.fft(pieces, BINS, axis=1), axes=1)) ** 2
        for carrier, ppms in found.items():
            tone = carrier + TONE
            span = carrier * MOST * 1e-6
            low, high = np.searchsorted(hz, [tone - span, tone + span])
            peak = low + power[:, low:high].argmax(1)
            near = peak[:, None] + np.arange(-4, 5)
            rows = np.arange(len(some))
            inside = np.take_along_axis(power, near.clip(0, BINS - 1), 1).sum(1)
            around = peak[:, None] + np.arange(-120, 121)
            whole = np.take_along_axis(power, around.clip(0, BINS - 1), 1).sum(1)
            for row in rows[inside > PURE * whole]:
                ppms.append((tone - hz[peak[row]]) / carrier * 1e6)
    told = []
    for carrier, ppms in found.items():
        ppms = np.array(ppms)
        if len(ppms) < TIMES:
            continue
        middle = np.median(ppms)
        agree = np.abs(ppms - middle) < 2.0
        if agree.sum() >= max(TIMES, 0.6 * len(ppms)):
            told.append((carrier, float(np.mean(ppms[agree])), int(agree.sum())))
    return told


def agreed(told):
    """The error most stations agree on within 2 ppm. A tone may be its
    neighbour's, 200 kHz away: some 210 ppm, but another number at every
    frequency, so those do not agree."""
    groups = [[other for other in told if abs(other[1] - one[1]) < 2.0] for one in told]
    return max(groups, key=lambda group: (len(group), sum(times for _, _, times in group)))


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("file", nargs="?", type=Path, help="a cu8 recording at 2.4 MS/s")
    parser.add_argument("--center", type=megahertz, help="the recording's, e.g. 938.5M")
    parser.add_argument("--gain", type=float, default=30.0)
    parser.add_argument("--low", type=megahertz, default=935e6)
    parser.add_argument("--high", type=megahertz, default=960e6)
    args = parser.parse_args()
    told = []
    if args.file:
        if not args.center:
            parser.error("a recording needs its --center")
        told = stations(args.file, args.center)
    else:
        with tempfile.TemporaryDirectory() as directory:
            for center in np.arange(args.low + 1e6, args.high, 2e6):
                path = Path(directory) / "piece.cu8"
                record(center, args.gain, 4, path)
                heard = stations(path, center)
                path.unlink()
                told += heard
                names = ", ".join(f"{carrier / 1e6:.1f}" for carrier, _, _ in heard)
                print(f"{center / 1e6:.0f} MHz: {names or 'nothing'}", flush=True)
    if not told:
        sys.exit("no GSM station heard: another gain, a better place for the antenna?")
    group = agreed(told)
    for carrier, ppm, times in group:
        print(f"  {carrier / 1e6:.1f} MHz  {ppm:+.1f} ppm  ({times} times)")
    if len(group) < 2:
        print("One station alone: 210 ppm more or less would look the same.")
    print(f"--ppm {np.median([ppm for _, ppm, _ in group]):.1f}")


if __name__ == "__main__":
    main()
