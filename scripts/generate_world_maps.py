#!/usr/bin/env python3
"""Generates surface maps for worlds that have no published ones.

Needs numpy, scipy and Pillow. Usage: generate_world_maps.py [name ...]

Io and Europa heights are derived from their real photo mosaics, because no global
elevation maps exist. Haumea, Makemake and Eris have never been photographed up
close: their maps are imagined, using their known colours. The giant planets keep
the average colour of each latitude in assets/textures and gain finer cloud detail.
All maps are equirectangular, north up, longitude -180 at the left edge.
"""
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import numpy as np
from PIL import Image
from scipy.ndimage import gaussian_filter, map_coordinates

ROOT = Path(__file__).resolve().parent.parent / "assets"
W, H = 4096, 2048
Image.MAX_IMAGE_PIXELS = None


def sphere():
    lon = (np.arange(W, dtype=np.float32) + 0.5) / W * 2 * np.pi - np.pi
    lat = np.pi / 2 - (np.arange(H, dtype=np.float32) + 0.5) / H * np.pi
    lon, lat = np.meshgrid(lon, lat)
    p = np.stack([np.cos(lat) * np.cos(lon), np.sin(lat), np.cos(lat) * np.sin(lon)])
    return lon, lat, p.astype(np.float32)


def noise(p, freq, seed):
    """Smooth value noise on 3D points, about -1..1."""
    q = p * freq + 100.0
    i = np.floor(q).astype(np.int32)
    f = q - i
    f = f * f * (3 - 2 * f)
    lattice = np.random.default_rng(seed).uniform(-1, 1, (64, 64, 64)).astype(np.float32)
    out = np.zeros(p.shape[1:], np.float32)
    for dx in (0, 1):
        for dy in (0, 1):
            for dz in (0, 1):
                w = ((f[0] if dx else 1 - f[0]) * (f[1] if dy else 1 - f[1]) * (f[2] if dz else 1 - f[2]))
                out += w * lattice[(i[0] + dx) & 63, (i[1] + dy) & 63, (i[2] + dz) & 63]
    return out * 1.6


def fbm(p, freq, octaves, seed, gain=0.5, ridged=False):
    out, amp, total = 0.0, 1.0, 0.0
    for o in range(octaves):
        n = noise(p, freq * 2.03**o, seed * 101 + o)
        out = out + amp * (1 - 2 * np.abs(n) if ridged else n)
        total += amp
        amp *= gain
    return out / total


def craters(height, lat, count, biggest_deg, depth, seed, shine=None):
    """Stamps impact craters (sizes follow a power law) into `height` (metres)."""
    rng = np.random.default_rng(seed)
    v = rng.normal(size=(count, 3))
    v /= np.linalg.norm(v, axis=1)[:, None]
    size = np.radians(biggest_deg) * np.clip(rng.uniform(0.02, 1, count) ** 2.6, 0.012, 1)
    for (x, y, z), r in zip(v, np.sort(size)[::-1]):
        la, lo = np.arcsin(y), np.arctan2(z, x)
        row = (np.pi / 2 - la) / np.pi * H
        reach = 2.2 * r
        half_h = int(reach / np.pi * H) + 2
        half_w = min(int(reach / (2 * np.pi) * W / max(np.cos(la), 0.05)) + 2, W // 2 - 1)
        rows = np.arange(max(int(row) - half_h, 0), min(int(row) + half_h, H))
        cols = np.arange(int((lo + np.pi) / (2 * np.pi) * W) - half_w, int((lo + np.pi) / (2 * np.pi) * W) + half_w)
        lon_c = (cols + 0.5) / W * 2 * np.pi - np.pi
        lat_r = lat[rows, 0][:, None]
        dot = np.sin(lat_r) * y + np.cos(lat_r) * np.cos(la) * np.cos(lon_c - lo)[None]
        d = np.arccos(np.clip(dot, -1, 1)) / r
        fresh = rng.uniform(0.25, 1)
        deep = depth * fresh * min(1.0, (r / np.radians(biggest_deg)) ** 0.55)
        bowl = np.where(d < 1, -deep * (1 - np.clip(d, 0, 1) ** 3) + deep * 0.25 * np.clip(d, 0, 1) ** 6,
                        deep * 0.25 * np.exp(-((d - 1) / 0.32)))
        window = np.clip((2.2 - d) / 0.6, 0, 1)
        idx = np.ix_(rows, cols % W)
        height[idx] += (bowl * window).astype(np.float32)
        if shine is not None and fresh > 0.8:
            shine[idx] += (np.exp(-d * 1.6) * window * (fresh - 0.75) * 2).astype(np.float32)


def blur(a, s):
    return gaussian_filter(a, s, mode=("nearest", "wrap"))


def photo(name):
    im = Image.open(ROOT / "planets" / f"{name}_color.jpg").convert("RGB").resize((W, H), Image.LANCZOS)
    return np.asarray(im, np.float32) / 255


def save_height(name, h):
    """Prints the range, which belongs in `height_range` in src/surface/bodies.rs."""
    lo, hi = float(np.floor(h.min())), float(np.ceil(h.max()))
    Image.fromarray(np.round((h - lo) / (hi - lo) * 65535).astype(np.uint16)).save(ROOT / "planets" / f"{name}_height.png")
    print(f"{name} height_range: ({lo}, {hi})", flush=True)


def save_color(name, c):
    rgb = np.round(np.clip(c, 0, 1) * 255).astype(np.uint8)
    Image.fromarray(rgb).save(ROOT / "planets" / f"{name}_color.jpg", quality=92)
    print(f"{name} colour saved", flush=True)


def mix(a, b, t):
    return np.asarray(a, np.float32) + (np.asarray(b, np.float32) - np.asarray(a, np.float32)) * t[..., None]


def io():
    _, lat, p = sphere()
    c = photo("io")
    light = c.mean(axis=2)
    # Volcanic pits (paterae) are the compact dark spots in the photographs.
    local = blur(light, 3) - blur(light, 38)
    pits = np.clip((-local - 0.07) / 0.09, 0, 1) * (np.abs(lat) < 1.35)
    h = fbm(p, 3, 6, 1) * 700
    h -= blur(pits.astype(np.float32), 1.6) * 1900
    h += blur(pits.astype(np.float32), 7) * 500
    # Io has about 150 isolated, very steep mountains.
    where = np.clip((noise(p, 13, 5) - 0.72) / 0.3, 0, 1) * (1 - np.clip(blur(pits.astype(np.float32), 12) * 3, 0, 1))
    h += where * (5200 + 5200 * fbm(p, 24, 6, 7, ridged=True))
    save_height("io", h)


def europa():
    _, _, p = sphere()
    light = photo("europa").mean(axis=2)
    lines = np.clip((blur(light, 9) - blur(light, 1.2)) / 0.1, 0, 1)
    # Cracks are double ridges with a groove between them.
    ridge = blur(lines.astype(np.float32), 2.2) * 330 - blur(lines.astype(np.float32), 0.7) * 190
    chaos = np.clip((fbm(p, 5, 4, 3) - 0.12) / 0.2, 0, 1) * np.maximum(fbm(p, 90, 4, 4, ridged=True), -0.2) * 260
    h = fbm(p, 4, 7, 2) * 260 + ridge + chaos
    craters(h, np.repeat((np.pi / 2 - (np.arange(H) + 0.5) / H * np.pi)[:, None], 1, 1), 60, 1.2, 450, 11)
    save_height("europa", h)


def icy(name, seed, base, dark, frost, relief, spots, spot_color=None, spot_at=None):
    lon, lat, p = sphere()
    h = fbm(p, 2.2, 8, seed) * relief + np.maximum(fbm(p, 7, 7, seed + 1, ridged=True), 0) * relief * 0.7
    shine = np.zeros((H, W), np.float32)
    craters(h, lat, spots, 9, relief * 1.5, seed + 2, shine)
    warp = np.stack([fbm(p, 3, 4, seed + 10 + k) for k in range(3)]) * 0.35
    patches = np.clip(fbm(p + warp, 2.6, 7, seed + 3, gain=0.6) * 1.9 + 0.5, 0, 1)
    c = mix(np.broadcast_to(np.float32(base), (H, W, 3)), dark, patches * 0.75)
    hollow = np.clip(-h / relief * 0.9, 0, 1)
    c = mix(c, frost, np.clip(hollow * 0.55 + shine * 0.7 + np.abs(np.sin(lat)) ** 6 * 0.4, 0, 1))
    if spot_color is not None:
        la, lo = np.radians(spot_at)
        d = np.arccos(np.clip(np.sin(lat) * np.sin(la) + np.cos(lat) * np.cos(la) * np.cos(lon - lo), -1, 1))
        c = mix(c, spot_color, np.clip(1.25 - d / 0.55 + fbm(p, 6, 5, seed + 4) * 0.5, 0, 1) * 0.8)
    c = c * (1 + 0.13 * fbm(p, 40, 6, seed + 5, gain=0.65))[..., None]
    save_height(name, h)
    save_color(name, c)


def giant(name, seed, turbulence, contrast, storms, streaks, streak_color):
    """Cloud bands: the planet's average colour per latitude, stirred by turbulence."""
    lon, lat, p = sphere()
    src = next(q for q in (ROOT / "textures").glob(f"{name}.*"))
    rows = np.asarray(Image.open(src).convert("RGB"), np.float32).mean(axis=1) / 255
    average = rows.mean(axis=0)
    rows = average + (rows - average) * contrast
    lon, lat = lon.copy(), lat.copy()
    storm_mask = np.zeros((H, W), np.float32)
    storm_color = np.zeros((H, W, 3), np.float32)
    for la, lo, size, turn, color in storms:
        la, lo = np.radians(la), np.radians(lo)
        dx = np.angle(np.exp(1j * (lon - lo))) * np.cos(la)
        dy = lat - la
        d = np.sqrt((dx / 1.9) ** 2 + dy**2) / np.radians(size)
        a = turn * np.exp(-(d**2) * 0.9)
        nx, ny = dx * np.cos(a) - dy * np.sin(a) * 1.9, dx * np.sin(a) / 1.9 + dy * np.cos(a)
        lon, lat = lon + (nx - dx) / np.cos(la), lat + (ny - dy)
        m = np.clip(1.25 - d, 0, 1) ** 0.7 * np.clip(1.3 - d, 0, 1)
        storm_mask = np.maximum(storm_mask, m)
        storm_color = np.where((m > 0.01)[..., None], np.float32(color), storm_color)
    q = np.stack([np.cos(lat) * np.cos(lon), np.sin(lat), np.cos(lat) * np.sin(lon)]).astype(np.float32)
    # Winds stretch everything along the latitude lines.
    def flat(k):
        return np.stack([q[0] * k, q[1], q[2] * k])
    shift = fbm(flat(0.35), 9, 6, seed, gain=0.55)
    q2 = flat(0.22) + np.stack([shift * 0, shift * 0.035 * turbulence, shift * 0])
    fine = fbm(q2, 34, 7, seed + 1, gain=0.62)
    curls = fbm(flat(0.6) + np.stack([fine, shift, fine]) * 0.03 * turbulence, 26, 6, seed + 2, gain=0.6)
    calm = np.cos(lat) ** 0.3
    lat2 = lat + (shift * 0.055 + fine * 0.022 + curls * 0.014) * turbulence * calm
    y = np.clip((0.5 - lat2 / np.pi) * rows.shape[0] - 0.5, 0, rows.shape[0] - 1)
    c = np.stack([map_coordinates(rows[:, k], [y], order=1, mode="nearest") for k in range(3)], -1)
    c *= (1 + 0.16 * fine * turbulence + 0.1 * curls * turbulence)[..., None]
    if storms:
        c = mix(c, storm_color * (0.85 + 0.35 * fine)[..., None], np.clip(storm_mask * 0.85, 0, 1))
    wisps = np.clip(fbm(flat(0.12) + np.stack([shift] * 3) * 0.02, 22, 6, seed + 3, gain=0.6) - 0.22, 0, 1) * 2.4 * streaks
    c = mix(c, streak_color, np.clip(wisps * calm, 0, 1))
    save_color(name, c)


def venus():
    """Sulphuric-acid clouds: winds circle Venus in four days and smear them into a sideways V."""
    lon, lat, p = sphere()
    swept = lon + 1.5 * np.abs(np.sin(lat)) ** 1.4
    q = np.stack([np.cos(lat) * np.cos(swept) * 0.55, np.sin(lat) * 1.5, np.cos(lat) * np.sin(swept) * 0.55]).astype(np.float32)
    warp = np.stack([fbm(q, 2.5, 5, 90 + k) for k in range(3)]) * 0.22
    streaks = fbm(q * np.float32([0.6, 1.6, 0.6])[:, None, None] + warp, 5, 8, 95, gain=0.58)
    broad = fbm(q + warp * 2, 1.4, 4, 97)
    v = 0.62 + 0.42 * broad + 0.34 * streaks + 0.22 * np.abs(np.sin(lat)) ** 5
    im = Image.fromarray(np.round(np.clip(v, 0.05, 1) * 255).astype(np.uint8))
    im.save(ROOT / "planets" / "venus_clouds.jpg", quality=92)
    print("venus clouds saved", flush=True)


WORLDS = {
    "venus": venus,
    "io": io,
    "europa": europa,
    # Haumea: bright water ice with one dark red region.
    "haumea": lambda: icy("haumea", 21, (0.86, 0.86, 0.88), (0.70, 0.70, 0.74), (0.97, 0.98, 1.0), 1500, 2600, (0.55, 0.36, 0.30), (8, 40)),
    # Makemake: reddish methane ice.
    "makemake": lambda: icy("makemake", 31, (0.80, 0.62, 0.48), (0.52, 0.33, 0.24), (0.95, 0.90, 0.84), 1300, 1800),
    # Eris: one of the most reflective surfaces known.
    "eris": lambda: icy("eris", 41, (0.90, 0.89, 0.87), (0.74, 0.71, 0.68), (0.99, 0.99, 1.0), 1200, 1500),
    "saturn": lambda: giant("saturn", 51, 0.55, 1.15, [(62, -40, 2.2, 3, (0.93, 0.88, 0.76)), (-38, 70, 1.8, -3, (0.96, 0.92, 0.82))], 0.18, (0.98, 0.94, 0.84)),
    "uranus": lambda: giant("uranus", 61, 0.5, 1.3, [(32, 20, 2.0, 2, (0.86, 0.97, 0.99))], 0.22, (0.88, 0.98, 1.0)),
    "neptune": lambda: giant("neptune", 71, 0.9, 1.4, [(-21, -30, 6.5, 3.5, (0.10, 0.19, 0.46)), (-42, 60, 2.2, -3, (0.80, 0.88, 1.0))], 0.6, (0.85, 0.92, 1.0)),
    "aphora": lambda: giant("aphora", 81, 1.6, 1.2, [(18, 35, 7.5, 4.5, (0.98, 0.62, 0.90)), (-28, -80, 5, -4, (0.30, 0.12, 0.48)), (-10, 130, 3.5, 4, (0.75, 0.95, 1.0))], 0.45, (1.0, 0.82, 1.0)),
}


def run(name):
    WORLDS[name]()


if __name__ == "__main__":
    names = sys.argv[1:] or list(WORLDS)
    with ProcessPoolExecutor(5) as pool:
        list(pool.map(run, names))
