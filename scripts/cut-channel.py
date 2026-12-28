#!/usr/bin/env python3
"""A channel's transmissions in a cu8 recording: when each was, how strong,
how much of the band was at full scale meanwhile (an overloaded receiver
loses the envelope: FM is then still good, AM is not), and how far a voice
moved its frequency — 5 to 10 Hz is a radio's silence, 400 and more plain
speech. With --out each is written there as 32-bit float pairs at 24 kS/s,
what the classifier's table takes (SDR_RECORDINGS, sdr-dsp's `modulation`).
Python 3 with numpy.

    rtl_sdr -f 446300000 -s 2400000 -g 1 -n 144000000 air.cu8     # a minute
    scripts/cut-channel.py air.cu8 --center 446.3M --freq 446.006M
    scripts/cut-channel.py air.cu8 --center 446.3M --freq 445.961M --out cuts

Record beside the channel, not centred on it (the receiver's spike), and
mind that `rtl_sdr -g 0` is the automatic gain, not the lowest: -g 1 is.
Without --freq the strongest signal of each second is told instead: a
cheap receiver may be 100 ppm off, 45 kHz at 446 MHz.
"""
import argparse
import collections
import os

import numpy as np

CUT_RATE = 24_000
BLOCK_S = 0.1


def hz(text):
    scale = {"k": 1e3, "M": 1e6, "G": 1e9}
    return float(text[:-1]) * scale[text[-1]] if text[-1] in scale else float(text)


def samples(raw, start, count):
    part = raw[2 * start: 2 * (start + count)].astype(np.float32)
    return ((part[0::2] - 127.4) + 1j * (part[1::2] - 127.4)) / 127.5


def strongest(raw, rate, center):
    """The strongest 1 kHz of each second, the band's middle left out."""
    size = int(rate / 1e3)
    window = np.hanning(size)
    found = collections.Counter()
    level = {}
    for start in range(0, len(raw) // 2 - int(rate) + 1, int(rate)):
        part = samples(raw, start, size * 200).reshape(-1, size)
        power = np.mean(np.abs(np.fft.fft(part * window, axis=1)) ** 2, axis=0) / window.sum() ** 2
        power[[0, 1, 2, -1, -2]] = 0
        at = int(power.argmax())
        freq = center + (at if at < size / 2 else at - size) * 1e3
        found[freq] += 1
        level[freq] = max(level.get(freq, -200), 10 * np.log10(power[at]))
    for freq, seconds in found.most_common(10):
        print(f"{freq / 1e6:.3f} MHz: the strongest in {seconds} s, up to {level[freq]:.0f} dBFS")


def voice_hz(cut):
    turns = np.angle(cut[1:] * np.conj(cut[:-1])) * CUT_RATE / 2 / np.pi
    spectrum = np.fft.rfft(turns)
    freqs = np.fft.rfftfreq(len(turns), 1 / CUT_RATE)
    spectrum[(freqs < 300) | (freqs > 3_000)] = 0
    return np.sqrt(np.mean(np.fft.irfft(spectrum, len(turns)) ** 2))


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("file")
    parser.add_argument("--center", type=hz, required=True)
    parser.add_argument("--freq", type=hz, help="the channel")
    parser.add_argument("--rate", type=hz, default=2.4e6, help="a multiple of 240k")
    parser.add_argument("--above", type=float, default=8, help="dB over the channel's quietest tenth")
    parser.add_argument("--out", help="write each transmission to this directory")
    args = parser.parse_args()

    raw = np.memmap(args.file, np.uint8, "r")
    if args.freq is None:
        strongest(raw, args.rate, args.center)
        return
    if args.rate % (10 * CUT_RATE):
        raise SystemExit("the rate must be a multiple of 240k")
    block, factor = int(args.rate * BLOCK_S), int(args.rate / CUT_RATE)
    # A whole number of turns a block, so that the blocks join.
    offset = round((args.freq - args.center) * BLOCK_S) / BLOCK_S
    turn = np.exp(-2j * np.pi * offset * np.arange(block) / args.rate)
    taps = np.hanning(3 * factor + 1)
    taps /= taps.sum()
    levels, clipped = [], []
    for start in range(0, len(raw) // 2 - block + 1, block):
        part = raw[2 * start: 2 * (start + block)]
        clipped.append(np.mean((part == 0) | (part == 255)))
        narrow = (samples(raw, start, block) * turn).reshape(-1, factor).mean(1)
        levels.append(10 * np.log10(np.mean(np.abs(narrow) ** 2) + 1e-20))
    levels = np.array(levels)
    floor = np.percentile(levels, 10)
    on = np.r_[levels > floor + args.above, False]
    print(f"{len(levels) * BLOCK_S:.0f} s, the channel at its quietest {floor:.0f} dBFS")
    if args.out:
        os.makedirs(args.out, exist_ok=True)
    began, number = None, 0
    for index, is_on in enumerate(on):
        if is_on and began is None:
            began = index
        if is_on or began is None:
            continue
        wide = np.concatenate([samples(raw, at * block, block) * turn for at in range(began, index)])
        # Taken out whole, so that no block's edge is in it.
        size = 1 << int(np.ceil(np.log2(len(wide) + len(taps))))
        cut = np.fft.ifft(np.fft.fft(wide, size) * np.fft.fft(taps, size))
        cut = cut[len(taps) // 2: len(taps) // 2 + len(wide): factor].astype(np.complex64)
        path = ""
        if args.out:
            path = os.path.join(args.out, f"{number:03}.cf32")
            cut.tofile(path)
        print(f"{began * BLOCK_S:7.1f} s for {(index - began) * BLOCK_S:4.1f} s, "
              f"{levels[began:index].mean():4.0f} dBFS, {max(clipped[began:index]):4.0%} at full scale, "
              f"voice {voice_hz(cut):4.0f} Hz  {path}")
        began, number = None, number + 1


if __name__ == "__main__":
    main()
