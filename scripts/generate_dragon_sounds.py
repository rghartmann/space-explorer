#!/usr/bin/env python3
"""Synthesises the dragons' voices and wing beats (no recordings are used).

Needs numpy and scipy. Usage: generate_dragon_sounds.py
Writes dragon_flap.wav, dragon_roar.wav, dragon_call.wav and dragon_rumble.wav
(mono, 44.1 kHz, 16 bit) into assets/audio.
"""
import wave
from pathlib import Path

import numpy as np
from scipy.signal import butter, fftconvolve, lfilter, sosfilt

SR = 44100
OUT = Path(__file__).resolve().parent.parent / "assets" / "audio"
rng = np.random.default_rng(7)


def band(x, lo, hi, order=2):
    return sosfilt(butter(order, [lo, hi], btype="band", fs=SR, output="sos"), x)


def low(x, hz, order=2):
    return sosfilt(butter(order, hz, btype="low", fs=SR, output="sos"), x)


def env(n, attack, decay, hold=0.0):
    t = np.arange(n) / SR
    rise = np.clip(t / attack, 0, 1) ** 2
    fall = np.exp(-np.clip(t - attack - hold, 0, None) / decay)
    return rise * fall


def echo(x, seconds, wet):
    """Open-air echo: a soft, decaying wash of noise."""
    n = int(seconds * SR)
    t = np.arange(n) / SR
    ir = rng.standard_normal(n) * np.exp(-t / (seconds * 0.22))
    ir = low(ir, 3000)
    ir[: int(0.03 * SR)] = 0
    tail = np.concatenate([fftconvolve(x, ir), [0.0]])[: len(x) + n]
    dry = np.concatenate([x, np.zeros(n)])
    return dry + wet * tail / (np.abs(tail).max() + 1e-9) * np.abs(x).max()


def save(name, x, peak=0.85):
    x = x / np.abs(x).max() * peak
    fade = int(0.01 * SR)
    x[:fade] *= np.linspace(0, 1, fade)
    x[-fade * 4 :] *= np.linspace(1, 0, fade * 4)
    with wave.open(str(OUT / name), "wb") as f:
        f.setnchannels(1)
        f.setsampwidth(2)
        f.setframerate(SR)
        f.writeframes((x * 32767).astype("<i2").tobytes())
    print("wrote", OUT / name, f"{len(x) / SR:.2f} s")


def flap():
    """One heavy, leathery downstroke: a rush of air with a soft thump."""
    n = int(0.95 * SR)
    noise = rng.standard_normal(n)
    t = np.arange(n) / SR
    # The rush starts bright and sinks as the wing slows.
    air = (
        band(noise, 500, 1600) * env(n, 0.07, 0.10) * 0.55
        + band(noise, 180, 600) * env(n, 0.10, 0.17) * 1.0
        + band(noise, 60, 220) * env(n, 0.13, 0.26) * 1.3
    )
    thump = np.sin(2 * np.pi * (78 * t - 40 * t * t)) * env(n, 0.05, 0.12) * 0.6
    snap = band(rng.standard_normal(n), 1500, 4500) * env(n, 0.012, 0.02) * 0.12
    return echo(air + thump + snap, 0.5, 0.18)


def voice(seconds, pitch, formants, growl, breath, seed):
    """A throat: buzzing folds, shaped by resonances that move as the jaw opens."""
    r = np.random.default_rng(seed)
    n = int(seconds * SR)
    t = np.arange(n) / SR
    u = t / seconds
    f0 = np.interp(u, *zip(*pitch))
    # A slightly unsteady pitch sounds alive.
    f0 = f0 * (1 + 0.035 * low(r.standard_normal(n), 14) * 6 + 0.012 * np.sin(2 * np.pi * 5.3 * t))
    phase = 2 * np.pi * np.cumsum(f0) / SR
    buzz = sum(np.sin(k * phase) / k**0.9 for k in range(1, 26))
    # Rattle of the growl.
    rate = np.interp(u, [0, 1], growl)
    rattle = 0.5 + 0.5 * np.sin(2 * np.pi * np.cumsum(rate) / SR)
    source = buzz * (0.45 + 0.55 * rattle**2) + r.standard_normal(n) * breath * 4
    out = np.zeros(n)
    open_ = np.sin(np.pi * np.clip(u * 1.15, 0, 1)) ** 0.6
    for lo_f, hi_f, width, gain in formants:
        # Process in short blocks so the resonance can glide.
        block = 1024
        y = np.zeros(n)
        zi = None
        for i in range(0, n, block):
            f = lo_f + (hi_f - lo_f) * open_[i]
            b, a = butter(1, [f * (1 - width), f * (1 + width)], btype="band", fs=SR)
            if zi is None:
                zi = np.zeros(max(len(a), len(b)) - 1)
            y[i : i + block], zi = lfilter(b, a, source[i : i + block], zi=zi)
        out += y * gain
    out = np.tanh(out / (np.abs(out).max() + 1e-9) * 2.6)
    return out


def roar():
    seconds = 2.3
    x = voice(
        seconds,
        pitch=[(0, 70), (0.12, 118), (0.45, 104), (1, 58)],
        formants=[(260, 520, 0.35, 1.0), (700, 1150, 0.28, 0.75), (1900, 2600, 0.25, 0.3)],
        growl=(34, 22),
        breath=0.16,
        seed=11,
    )
    n = len(x)
    x *= env(n, 0.16, 0.55, hold=0.75)
    return echo(x, 1.6, 0.4)


def call():
    """A friendly, far-carrying cry, like a huge bird crossed with a whale."""
    seconds = 1.7
    x = voice(
        seconds,
        pitch=[(0, 210), (0.25, 430), (0.55, 390), (1, 250)],
        formants=[(520, 900, 0.3, 1.0), (1400, 2100, 0.22, 0.6), (2900, 3400, 0.2, 0.2)],
        growl=(46, 30),
        breath=0.07,
        seed=23,
    )
    n = len(x)
    x *= env(n, 0.1, 0.45, hold=0.55)
    return echo(x, 2.0, 0.55)


def rumble():
    """A short, contented chuff for a dragon gliding close by."""
    seconds = 1.1
    x = voice(
        seconds,
        pitch=[(0, 62), (0.3, 84), (1, 50)],
        formants=[(220, 380, 0.4, 1.0), (620, 800, 0.3, 0.5)],
        growl=(27, 19),
        breath=0.22,
        seed=31,
    )
    n = len(x)
    x *= env(n, 0.12, 0.3, hold=0.25)
    return echo(x, 0.9, 0.3)


if __name__ == "__main__":
    save("dragon_flap.wav", flap(), 0.8)
    save("dragon_roar.wav", roar())
    save("dragon_call.wav", call())
    save("dragon_rumble.wav", rumble())
