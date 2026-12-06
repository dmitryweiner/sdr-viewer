#!/usr/bin/env python3
"""Looks for pagers in a recording: every channel of a cu8 recording that
comes up above the noise is narrowed, FM-demodulated and handed to
multimon-ng (POCSAG 512/1200/2400 and FLEX); what it decoded is counted
per channel, with the pagers' addresses. Message texts are printed only
with --text. Needs Python 3 with numpy and multimon-ng (on the device:
`sudo apt install multimon-ng`).

    scripts/find-pagers.py FILE --center FREQ [--rate 2.4M] [--above 15]
    scripts/find-pagers.py vhf-164.cu8 --center 164.2M
    scripts/find-pagers.py vhf-164.cu8 --center 164.2M --only 163.343M --text

The recording is cut into blocks of 2^20 samples, half overlapping; a
channel is the bins within 11 kHz of its centre, taken out of each
block's FFT (the middle half of each kept), so all channels cost one
FFT a block. A channel is where the max hold of 1 kHz bins stands
--above dB over its median, 14 kHz from a stronger one at least, its
centre the power-weighted middle of the 12 kHz around that peak.
"""

import argparse
import re
import subprocess

import numpy as np

BLOCK = 1 << 20
SOUND_RATE = 22050


def hz(text):
    scale = {"k": 1e3, "M": 1e6, "G": 1e9}
    if text[-1] in scale:
        return float(text[:-1]) * scale[text[-1]]
    return float(text)


def samples(raw, start, count):
    part = raw[2 * start : 2 * (start + count)].astype(np.float32)
    return (part[0::2] - 127.5 + 1j * (part[1::2] - 127.5)) / 128.0


def channels(raw, rate, center, above_db):
    """The channels' centres, strongest first, and their peaks over the
    median, dB."""
    total = len(raw) // 2
    bin_hz = 1000.0
    width = int(rate / bin_hz)
    held = np.full(width, -np.inf)
    for start in range(0, total - BLOCK, BLOCK):
        x = samples(raw, start, BLOCK)
        rows = x[: BLOCK // width * width].reshape(-1, width)
        power = np.abs(np.fft.fftshift(np.fft.fft(rows * np.hanning(width), axis=1), axes=1)) ** 2
        # A tenth of a second at a time: a burst stands out of it.
        per = max(1, int(0.1 * rate / width))
        for at in range(0, len(power), per):
            held = np.maximum(held, 10 * np.log10(power[at : at + per].mean(axis=0) + 1e-20))
    floor = np.median(held)
    # Within 0.4 of the rate of the middle: the receiver's filters.
    edge = int(0.1 * width)
    found = []
    order = np.argsort(held)[::-1]
    for peak in order:
        if held[peak] < floor + above_db:
            break
        if peak < edge or peak >= width - edge or abs(peak - width // 2) < 3:
            continue
        around = np.arange(max(0, peak - 6), min(width, peak + 7))
        weight = 10 ** (held[around] / 10)
        middle = (around * weight).sum() / weight.sum()
        # An FSK pager's two tones are 9 kHz apart, its keying wider:
        # one channel.
        if any(abs(middle - other) < 14 for other, _, _ in found):
            continue
        found.append((middle, center + (middle - width // 2) * bin_hz, held[peak] - floor))
    return [(freq, db) for _, freq, db in found]


def sounds(raw, rate, center, freqs):
    """Each channel's FM as 16-bit sound at about 22 kHz, and that rate."""
    total = len(raw) // 2
    out_len = BLOCK * SOUND_RATE // int(rate)
    out_len -= out_len % 4
    out_rate = out_len * rate / BLOCK
    step = BLOCK // 2
    shifts = [int(round((freq - center) / rate * BLOCK)) for freq in freqs]
    # Each channel's bins, its own middle first, as the inverse FFT
    # wants them.
    around = np.concatenate([np.arange(out_len // 2), np.arange(-out_len // 2, 0)])
    bins = [(around + shift) % BLOCK for shift in shifts]
    parts = [[] for _ in freqs]
    for start in range(0, total - BLOCK, step):
        spectrum = np.fft.fft(samples(raw, start, BLOCK))
        for index, shift in enumerate(shifts):
            y = np.fft.ifft(spectrum[bins[index]])
            # The shift's phase at the block's start, so blocks join.
            y *= np.exp(-2j * np.pi * shift * start / BLOCK)
            parts[index].append(y[out_len // 4 : 3 * out_len // 4])
    for index, part in enumerate(parts):
        y = np.concatenate(part)
        step_rad = np.angle(y[1:] * np.conj(y[:-1]))
        freq = step_rad * out_rate / (2 * np.pi)
        # The channel's offset let go: the mean of the second around.
        freq -= running_mean(freq, int(out_rate))
        sound = np.clip(freq / 6000.0 * 32767, -32768, 32767).astype("<i2")
        yield freqs[index], sound, out_rate


def running_mean(x, width):
    """The mean of the `width` values around each, by cumulative sums: a
    convolution of a second's taps took minutes a channel on the CM4."""
    sums = np.concatenate([[0.0], np.cumsum(x)])
    at = np.arange(len(x))
    low = np.clip(at - width // 2, 0, len(x))
    high = np.clip(at + width - width // 2, 0, len(x))
    return (sums[high] - sums[low]) / (high - low)


def decode(sound):
    demods = ["POCSAG512", "POCSAG1200", "POCSAG2400", "FLEX"]
    args = ["multimon-ng", "-t", "raw", "-q"]
    for demod in demods:
        args += ["-a", demod]
    done = subprocess.run(args + ["-"], input=sound.tobytes(), capture_output=True)
    return done.stdout.decode("utf-8", "replace").splitlines()


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("file")
    parser.add_argument("--center", required=True, type=hz)
    parser.add_argument("--rate", default=2.4e6, type=hz)
    parser.add_argument("--above", default=15.0, type=float, help="dB over the median")
    parser.add_argument("--only", type=hz, help="this channel alone")
    parser.add_argument("--text", action="store_true", help="print what was decoded")
    args = parser.parse_args()
    raw = np.memmap(args.file, dtype=np.uint8, mode="r")
    seconds = len(raw) / 2 / args.rate
    if args.only:
        found = [(args.only, 0.0)]
    else:
        found = channels(raw, args.rate, args.center, args.above)
    print(f"{args.file}: {seconds:.0f} s, {len(found)} channels", flush=True)
    levels = dict(found)
    for freq, sound, _ in sounds(raw, args.rate, args.center, [f for f, _ in found]):
        lines = [line for line in decode(sound) if re.match(r"(POCSAG|FLEX)", line)]
        kinds = sorted({line.split(":")[0] for line in lines})
        addresses = sorted(set(re.findall(r"Address:\s*(\d+)", "\n".join(lines))))
        print(
            f"  {freq / 1e6:9.4f} MHz  +{levels[freq]:4.1f} dB  {len(lines):4} decoded"
            + (f"  {' '.join(kinds)}  addresses {' '.join(addresses[:12])}" if lines else ""),
            flush=True,
        )
        if args.text:
            for line in lines:
                print("    " + line)


if __name__ == "__main__":
    main()
