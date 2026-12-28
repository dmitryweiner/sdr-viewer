#!/usr/bin/env python3
"""Makes a cu8 recording of a band with speech on it in any modulation the
app listens to, noise under it: what is not on the air when a check needs
it. Python 3 with numpy.

    say -o /tmp/s.wav --data-format=LEI16@24000 "Tower, ready for departure"
    scripts/make-air.py /tmp/s.wav /tmp/air.cu8 usb:96k lsb:-96k am:300k:12
    scripts/heard.py --speech /tmp/s.wav --secs 12 --pause 0.2 \\
        --keys $'l\\x1b[C\\x1b[C\\x1b[C\\x1b[C\\x1b[C\\x1b[C\\x1b[C\\x1b[C' -- \\
        /tmp/air.cu8 --rate 2.4M --center 144.3M --loop --no-rtl433 --no-gps

Each signal is MODE:OFFSET[:SNR]: nfm, am, usb, lsb, cw (dots of 80 ms) or
carrier; from the band's centre; dB over the noise in 12.5 kHz (20). It is
as long as the speech (any 16-bit mono WAV), or --secs of it.
"""
import argparse
import wave

import numpy as np

SPEECH_RATE = 24_000
VOICE_HZ = (300, 2_800)
NOISE = 0.02  # rms of the band's, full scale 1


def hz(text):
    scale = {"k": 1e3, "M": 1e6}
    return float(text[:-1]) * scale[text[-1]] if text[-1] in scale else float(text)


def speech(path, secs):
    """Its analytic signal in voice's band, peaks at 1, at SPEECH_RATE."""
    with wave.open(path) as file:
        if (file.getsampwidth(), file.getnchannels()) != (2, 1):
            raise SystemExit(f"{path}: not 16-bit mono")
        rate = file.getframerate()
        sound = np.frombuffer(file.readframes(file.getnframes()), "<i2") / 32768
    # Whole tenths of a second, so that every rate has whole samples of it.
    tenths = int(min(len(sound) / rate, secs or np.inf) * 10)
    sound = sound[: tenths * rate // 10]
    spectrum = np.fft.fft(sound)
    count = tenths * SPEECH_RATE // 10
    freqs = np.fft.fftfreq(len(sound), 1 / rate)
    kept = np.zeros(count, complex)
    voice = np.flatnonzero((freqs >= VOICE_HZ[0]) & (freqs < VOICE_HZ[1]))
    kept[voice] = spectrum[voice]
    voice = np.fft.ifft(kept)
    return voice / np.abs(voice).max()


def modulated(mode, voice):
    time = np.arange(len(voice)) / SPEECH_RATE
    if mode == "nfm":
        return np.exp(2j * np.pi * np.cumsum(3_500 * voice.real) / SPEECH_RATE)
    if mode == "am":
        return 1 + 0.9 * voice.real + 0j
    if mode in ("usb", "lsb"):
        return voice if mode == "usb" else np.conj(voice)
    if mode == "cw":
        return np.convolve(time % 0.16 < 0.08, np.hanning(120) / 59.5, "same") + 0j
    if mode == "carrier":
        return np.ones(len(voice), complex)
    raise SystemExit(f"no mode {mode}")


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("speech", help="16-bit mono WAV")
    parser.add_argument("out", help="the cu8 recording to write")
    parser.add_argument("signals", nargs="+", metavar="MODE:OFFSET[:SNR]")
    parser.add_argument("--rate", type=hz, default=2.4e6)
    parser.add_argument("--secs", type=float, help="of the speech; all of it")
    args = parser.parse_args()

    voice = speech(args.speech, args.secs)
    rate = int(args.rate)
    count = len(voice) * rate // SPEECH_RATE
    random = np.random.default_rng(1)
    band = NOISE / np.sqrt(2) * (random.standard_normal(count) + 1j * random.standard_normal(count))
    time = np.arange(count) / rate
    for signal in args.signals:
        mode, offset, *snr = signal.split(":")
        baseband = modulated(mode, voice)
        spectrum = np.fft.fft(baseband)
        wide = np.zeros(count, complex)
        half = len(baseband) // 2
        wide[:half], wide[-half:] = spectrum[:half], spectrum[-half:]
        wide = np.fft.ifft(wide) * count / len(baseband)
        noise = NOISE**2 * 12_500 / rate
        power = noise * 10 ** (float(snr[0] if snr else 20) / 10)
        wide *= np.sqrt(power / np.mean(np.abs(wide) ** 2))
        band += wide * np.exp(2j * np.pi * hz(offset) * time)
    pairs = np.empty(2 * count)
    pairs[0::2], pairs[1::2] = band.real, band.imag
    clipped = np.mean(np.abs(pairs) > 1)
    np.clip(pairs * 127.5 + 127.5, 0, 255).round().astype(np.uint8).tofile(args.out)
    print(f"{args.out}: {count / rate:.1f} s at {rate / 1e6} MS/s, "
          f"peak {np.abs(pairs).max():.2f}, {clipped:.2%} clipped")


if __name__ == "__main__":
    main()
