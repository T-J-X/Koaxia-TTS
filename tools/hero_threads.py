#!/usr/bin/env python3
"""Makes the hero stage's thread layouts (app/ui/heroes/<scene>.json) from the art's masks.

    python tools/hero_threads.py            write every scene's JSON
    python tools/hero_threads.py --check    exit 1 if a JSON file differs from what the masks give

Each hero is one picture in three files in install/assets: the art, the art with Kafka painted out
(_clean.jpg) and her soft outline as an alpha mask (_mask.png). Glowing silk threads wrap round her: the far
half of each thread is drawn under her, the near half over her (app/ui/js/hero/).

The starting data are the per-pose rings of $HeroSpec in the HERO block of install/helper-ui.ps1 (the WPF
window), in art pixels on the 1920x1080 art: centre x, centre y, radius x, radius y, tilt (degrees,
clockwise), seconds per turn, direction (1 or -1), the share of the ring the light covers, line width. This
tool carries them over and goes further, from the mask:

- A ring round her body is fitted to her: tilted across her body's local axis, centred on her at its height,
  its radius 1.2 times as far as she reaches at each angle round it (plus a little room), so it wraps close
  round her silhouette instead of floating beside her. Its radius varies round the ring (a radius profile).
- A small quick ring round a limb or a prop is fitted to it too: tilted across the limb, centred on it and
  sized to its thickness (fit_limb_ring).
- Every thread weaves over and under her along its length ("front", see weave()): its main crossing of her
  in each half turn keeps its side, and the crossings of her arms, hands and props alternate from there.
- The runway figure gets a true helix: one thread that climbs round her from her thighs to her shoulders,
  its centre, width and tilt following her body at every height (rx about 1.22 times her half-width there).

The JSON format (art pixels; angles in degrees, clockwise; the far half of a ring is its upper half before
tilt):

    {"scene", "art", "clean", "mask", "size": [W, H], "focus": [fx, fy] (share of W and H), "box": [x0, y0, x1, y1] (what
     of the picture she fills),
     "threads": [
       {"id", "kind": "ring", "cx", "cy", "rx", "ry", "tilt", "period" (seconds per turn), "dir" (1 or -1),
        "share" (of one turn), "width", "phase" (where a still frame shows the light, share of the ring),
        "profile": [r0, r1, ...] (optional: the radius scale at angles 360*i/n from the right-hand end of
        the ring, running down through the near half first; linear in between)},
       {"id", "kind": "helix", "turns", "period", "dir", "share", "width", "phase", "lights",
        "stations": [{"cx", "cy", "rx", "ry", "tilt"}, ...] (the ring the helix passes through at equal
        steps from its start (s = 0) to its end (s = 1); linear in between)}],
     "spot": {"x", "y", "r", "path": [[x, y], ...], "beat"} (optional: a heartbeat; see the HERO block)}

Every thread also has "front": [[u0, u1], ...], where along it (in share of its angle from its start, 0..1)
it is drawn over her; the rest is drawn under her. Its brightness still follows its near and far halves.
A scene may have "occluders": [{"name", "points": [[x, y], ...], "round": [thread ids]}], outlines (drawn by
hand, roughly) of what lies in front of her body: an arm, a hand, a prop. A thread round her body passes under
them on its near side, changing layer on the art's own edge nearby, except the threads named in "round", which
go round that occluder too (in front of it). The stage does not read them; they explain "front".

A point at angle t (radians) of a ring: (cx, cy) + rotate(tilt) * (p(t) * rx * cos t, p(t) * ry * sin t).
A helix at s in 0..1: the station ring at s, at angle t = 2 * pi * turns * s. sin t > 0 is the near half.
"""

from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
ASSETS = REPO / "install" / "assets"
OUT = REPO / "app" / "ui" / "heroes"

SIZE = (1920, 1080)
PROFILE_STEPS = 48      # radius samples round a ring
PROFILE_HARMONICS = 3   # the profile keeps only its slow changes round the ring
PROFILE_RANGE = (0.78, 1.25)
HUG_K = 1.2             # a body ring's radius against her reach
HUG_ROOM = 10.0         # and this much room (art px) between her outline and the thread
HUG_MIN_RX = 150        # rings at least this wide go round her body and get a profile
SOLID = 128             # mask alpha from which a pixel is her

# Screens to scenes as in $HeroSpec. Rings are the WPF rings, carried as they are; "hug" gives a body ring
# its radius profile. The runway's three rings become one helix. The balcony, install_alt1 here, is the WPF
# downloader's 'download' scene (docs/REDESIGN.md, section 6: the desk is no longer used).
SCENES: dict[str, dict] = {
    "install": {
        "art": "kafka_hero_lace_walk.jpg", "focus": (0.70, 0.15),
        "rings": "1365 440 340 56 3 14 1 0.32 4.4; 1360 300 210 37 5 18 -1 0.26 3.6; 1478 292 38 11 -20 9 -1 0.45 2.6",
    },
    "install_alt1": {
        "art": "kafka_hero_lace_balcony.jpg", "focus": (0.77, 0.20),
        "rings": "1565 540 220 38 -8 16 1 0.30 4.0; 1540 350 215 37 -10 20 -1 0.24 3.4",
    },
    "studio": {
        "art": "kafka_hero_lace_mic.jpg", "focus": (0.71, 0.22),
        "occluders": {
            "right glove": [1468, 525, 1540, 520, 1570, 555, 1565, 630, 1530, 670, 1495, 655, 1470, 600],
            "right arm": [1480, 385, 1560, 372, 1660, 430, 1705, 480, 1650, 505, 1590, 540, 1545, 520, 1520, 460],
            "left glove": [1000, 565, 1060, 568, 1125, 590, 1120, 615, 1050, 615, 1000, 605],
            "mic stand": [1157, 440, 1188, 440, 1192, 1080, 1153, 1080],
        },
        "rings": "1340 570 320 52 8 13 1 0.32 4.4; 1320 420 260 45 -4 17 -1 0.26 3.6; "
                 "1605 445 70 20 -80 9 1 0.45 2.8; 1185 318 46 11 0 6 -1 0.5 2.6",
    },
    # The Voice tab's second scene (docs/REDESIGN.md, section 6): the rings are this scene's own, it was never in the WPF window
    "studio_penthouse": {
        "art": "kafka_hero_penthouse.jpg", "focus": (0.73, 0.21),
        "occluders": {
            "hanging arm": [1222, 700, 1290, 690, 1296, 755, 1262, 812, 1212, 872, 1206, 960, 1150, 980, 1146, 940, 1158, 873, 1195, 800],
        },
        "rings": "1440 800 320 54 -4 14 1 0.32 4.4; 1360 548 225 40 7 18 -1 0.26 3.6; 1168 446 48 14 -34 8 1 0.5 2.8",
    },
    "studio_wow": {
        "art": "kafka_hero_lace_finger.jpg", "focus": (0.76, 0.26),
        "occluders": {
            "chair back": [1395, 395, 1470, 365, 1560, 390, 1640, 470, 1650, 900, 1350, 900, 1330, 560, 1360, 470],
            "raised arm": [1030, 190, 1100, 180, 1150, 330, 1140, 520, 1110, 640, 1060, 640, 1040, 500, 1020, 330],
        },
        # The lower ring goes round her and the chair back together (in front of the chair), the chest ring
        # between her and the chair (under it): in this pose the weave must still show (orchestrator, 14 Dec)
        "round": {"chair back": ["studio_wow-1"]},
        "rings": "1410 700 390 64 -6 12 1 0.34 4.4; 1400 470 370 60 -2 15 -1 0.28 4.0; 1082 420 46 14 -5 7 1 0.5 2.8",
    },
    "studio_health": {
        "art": "kafka_hero_lace_exam.jpg", "focus": (0.75, 0.21),
        "occluders": {
            "pen arm": [1250, 305, 1335, 300, 1330, 430, 1300, 600, 1225, 610, 1215, 470, 1245, 420],
            "left sleeve": [1540, 450, 1620, 440, 1700, 570, 1705, 750, 1690, 850, 1620, 840, 1580, 710, 1550, 570],
        },
        "rings": "1450 655 285 50 4 14 1 0.32 4.4; 1455 480 270 46 5 18 -1 0.26 3.6; 1290 378 50 15 10 9 -1 0.45 2.8",
        "spot": "1362 462 15; 1428,345 1416,370 1405,388 1394,404 1382,420 1372,438 1365,452",
    },
    "studio_models": {
        "art": "kafka_hero_lace_runway.jpg", "focus": (0.75, 0.14),
        "occluders": {
            "left arm": [1350, 380, 1375, 380, 1360, 470, 1345, 580, 1290, 585, 1285, 520, 1320, 470],
            "right arm": [1555, 380, 1580, 380, 1610, 470, 1650, 560, 1610, 575, 1590, 500, 1565, 450],
        },
        "rings": "",
        # From her thighs (y 625) up to her shoulders (y 285), three turns round her.
        "helix": {"bottom": 625, "top": 285, "turns": 3.0, "period": 12.0, "dir": 1, "share": 0.3,
                  "width": 4.2, "lights": 2},
    },
}


# ---- The mask ----

class Mask:
    """Kafka's outline: her(x, y) is true where the mask is solid."""

    def __init__(self, path: Path):
        from PIL import Image

        with Image.open(path) as im:
            alpha = im.getchannel("A")
            self.size = alpha.size
            self.data = alpha.tobytes()
            self.bounds = alpha.getbbox() or (0, 0, *alpha.size)

    def with_scene(self, art: Path, occluders: dict[str, list[float]], round_: dict[str, list[str]] = None) -> "Mask":
        """Adds what lies in front of her body (polygons, art px) and the art's brightness, slightly blurred
        (where a thread passes under an arm it changes layer on the arm's drawn edge)."""
        from PIL import Image, ImageFilter

        # (outline, the threads that go round it too rather than under it)
        self.occluders = [([(pts[i], pts[i + 1]) for i in range(0, len(pts), 2)], set((round_ or {}).get(name, [])))
                          for name, pts in occluders.items()]
        with Image.open(art) as im:
            self.luma = im.convert("L").filter(ImageFilter.GaussianBlur(1.5)).tobytes()
        return self

    def core(self, x: float, y: float) -> bool:
        """Whether (x, y) is deep inside her: at least CORE_PX from her outline (her torso; arms and other
        thin parts are not). A chamfer distance on the mask at a quarter of its size, made once."""
        if not hasattr(self, "_core"):
            w, h = self.size[0] // 4, self.size[1] // 4
            big = 10 ** 6
            dist = [[0 if not self.her(4 * x + 2, 4 * y + 2) else big for x in range(w)] for y in range(h)]
            for y in range(h):
                row, up = dist[y], dist[y - 1] if y else None
                for x in range(w):
                    if row[x]:
                        best = row[x]
                        if x:
                            best = min(best, row[x - 1] + 3)
                        if up is not None:
                            best = min(best, up[x] + 3, up[x - 1] + 4 if x else big, up[x + 1] + 4 if x + 1 < w else big)
                        row[x] = best
            for y in range(h - 1, -1, -1):
                row, down = dist[y], dist[y + 1] if y + 1 < h else None
                for x in range(w - 1, -1, -1):
                    if row[x]:
                        best = row[x]
                        if x + 1 < w:
                            best = min(best, row[x + 1] + 3)
                        if down is not None:
                            best = min(best, down[x] + 3, down[x + 1] + 4 if x + 1 < w else big, down[x - 1] + 4 if x else big)
                        row[x] = best
            # chamfer 3-4 counts 3 per quarter-size pixel, that is 3 per 4 px
            self._core = [[v * 4 / 3 >= CORE_PX for v in row] for row in dist]
        xi, yi = int(x) // 4, int(y) // 4
        return 0 <= yi < len(self._core) and 0 <= xi < len(self._core[0]) and self._core[yi][xi]

    def brightness(self, x: float, y: float) -> int:
        w, h = self.size
        xi, yi = min(max(int(x), 0), w - 1), min(max(int(y), 0), h - 1)
        return self.luma[yi * w + xi]

    def under(self, x: float, y: float, thread: str = "") -> bool:
        """Whether (x, y) is her, covered by something in front of her body (an arm, a hand, a prop)."""
        return self.her(x, y) and any(inside(poly, x, y) for poly, round_ in getattr(self, "occluders", [])
                                      if thread not in round_)

    def her(self, x: float, y: float) -> bool:
        w, h = self.size
        xi, yi = int(x), int(y)
        return 0 <= xi < w and 0 <= yi < h and self.data[yi * w + xi] >= SOLID

    def reach(self, cx: float, cy: float, tilt: float, v: float, side: int, limit: float, gap: float = 36.0) -> float:
        """How far she reaches from the axis (cx, cy) along the line at height v across the tilted axis, on one
        side (+1 right, -1 left): the last solid point before a gap wider than `gap` (so a detached prop
        further out does not count). 0 when she is not on that line within `limit`."""
        c, s = math.cos(math.radians(tilt)), math.sin(math.radians(tilt))
        last, u, seen = 0.0, 0.0, False
        while u <= limit:
            x = cx + side * u * c - v * s
            y = cy + side * u * s + v * c
            if self.her(x, y):
                last, seen = u, True
            elif seen and u - last > gap:
                break
            u += 2.0
        return last


def inside(poly: list[tuple[float, float]], x: float, y: float) -> bool:
    """Whether (x, y) is inside a polygon (even-odd rule)."""
    hit = False
    for (x0, y0), (x1, y1) in zip(poly, poly[1:] + poly[:1]):
        if (y0 > y) != (y1 > y) and x < x0 + (y - y0) * (x1 - x0) / (y1 - y0):
            hit = not hit
    return hit


def edge_distance(poly: list[tuple[float, float]], x: float, y: float) -> float:
    """How far (x, y) is from a polygon's outline."""
    best = math.inf
    for (x0, y0), (x1, y1) in zip(poly, poly[1:] + poly[:1]):
        dx, dy = x1 - x0, y1 - y0
        k = max(0.0, min(1.0, ((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy or 1.0)))
        best = min(best, math.hypot(x - x0 - k * dx, y - y0 - k * dy))
    return best


# ---- Rings ----

def parse_numbers(text: str) -> list[float]:
    return [float(n) for n in text.replace(",", " ").split()]


def ring_point(t: dict, angle: float, scale: float = 1.0) -> tuple[float, float]:
    """A point of a ring (or a helix station) at `angle` radians, its radius scaled by `scale`."""
    r = math.radians(t["tilt"])
    dx, dy = scale * t["rx"] * math.cos(angle), scale * t["ry"] * math.sin(angle)
    return (t["cx"] + dx * math.cos(r) - dy * math.sin(r), t["cy"] + dx * math.sin(r) + dy * math.cos(r))


def profile_at(profile: list[float] | None, angle: float) -> float:
    if not profile:
        return 1.0
    n = len(profile)
    f = (angle / (2 * math.pi)) % 1.0 * n
    i = int(f) % n
    k = f - int(f)
    return profile[i] * (1 - k) + profile[(i + 1) % n] * k


def turns_of(thread: dict) -> float:
    """How many turns a thread makes along its path (a ring one)."""
    return thread["turns"] if thread["kind"] == "helix" else 1.0


def point_at(thread: dict, u: float) -> tuple[float, float, float]:
    """The point at share u (0..1) of a thread's angle from its start: (x, y, angle in radians)."""
    a = 2 * math.pi * turns_of(thread) * u
    if thread["kind"] == "ring":
        x, y = ring_point(thread, a, profile_at(thread.get("profile"), a))
    else:
        x, y = ring_point(station_at(thread["stations"], u), a)
    return x, y, a


def thread_points(thread: dict, steps: int = 192) -> list[tuple[float, float, bool]]:
    """Points along a thread as the stage draws it: (x, y, near)."""
    n = int(steps * turns_of(thread))
    return [(x, y, math.sin(a) > 0) for x, y, a in (point_at(thread, (i + 0.5) / n) for i in range(n))]


def station_at(stations: list[dict], s: float) -> dict:
    f = min(max(s, 0.0), 1.0) * (len(stations) - 1)
    i = min(int(f), len(stations) - 2)
    k = f - i
    a, b = stations[i], stations[i + 1]
    return {key: a[key] * (1 - k) + b[key] * k for key in ("cx", "cy", "rx", "ry", "tilt")}


def runs_of(flags: list[bool]) -> list[tuple[int, int]]:
    """The runs of True in a list: [(start, end), ...], end exclusive."""
    out, start = [], None
    for i, on in enumerate(list(flags) + [False]):
        if on and start is None:
            start = i
        elif not on and start is not None:
            out.append((start, i))
            start = None
    return out


def halves(points: list[tuple[float, float, bool]]) -> list[tuple[bool, list[tuple[float, float]]]]:
    """The runs of a thread's points that are all near or all far: [(near, points), ...]. A ring's last run
    joins its first (the ring is closed)."""
    runs: list[tuple[bool, list[tuple[float, float]]]] = []
    for x, y, near in points:
        if runs and runs[-1][0] == near:
            runs[-1][1].append((x, y))
        else:
            runs.append((near, [(x, y)]))
    return runs


def shows_round_her(thread: dict, mask: Mask) -> list[str]:
    """What is wrong with a thread, or nothing: each far half shows beside her for at least 30% (and not
    both its ends inside her), each near half crosses her for at least 20%. A helix's part-turns at its two
    ends (under half a turn) are not judged on their own."""
    problems = []
    runs = halves(thread_points(thread))
    if thread["kind"] == "ring" and len(runs) > 2 and runs[0][0] == runs[-1][0]:
        runs = [(runs[0][0], runs[-1][1] + runs[0][1])] + runs[1:-1]
    longest = max(len(r[1]) for r in runs)
    for near, pts in runs:
        if len(pts) < longest * 0.6:
            continue
        inside = [mask.her(x, y) for x, y in pts]
        if near:
            if sum(inside) / len(pts) < 0.2:
                problems.append(f"a near half crosses her for only {sum(inside) / len(pts):.0%}")
        else:
            shown = 1 - sum(inside) / len(pts)
            if shown < 0.3:
                problems.append(f"only {shown:.0%} of a far half shows beside her")
            if inside[0] and inside[-1]:
                problems.append("both ends of a far half are inside her")
    return problems


def smooth_periodic(values: list[float], harmonics: int) -> list[float]:
    """Keeps the slow changes of a periodic sequence: its mean and first `harmonics` Fourier terms."""
    n = len(values)
    out = [sum(values) / n] * n
    for k in range(1, harmonics + 1):
        a = sum(v * math.cos(2 * math.pi * k * i / n) for i, v in enumerate(values)) * 2 / n
        b = sum(v * math.sin(2 * math.pi * k * i / n) for i, v in enumerate(values)) * 2 / n
        for i in range(n):
            out[i] += a * math.cos(2 * math.pi * k * i / n) + b * math.sin(2 * math.pi * k * i / n)
    return out


def reach_round(ring: dict, mask: Mask, a: float, limit: float) -> float:
    """How far she reaches from the ring's axis on the side of angle a, at the height the ring passes there
    (averaged over a band 8 px high); between the two sides at the front and back of the ring."""
    v = ring["ry"] * math.sin(a)
    band = [v - 4, v, v + 4]
    right = sum(mask.reach(ring["cx"], ring["cy"], ring["tilt"], b, 1, limit) for b in band) / 3
    left = sum(mask.reach(ring["cx"], ring["cy"], ring["tilt"], b, -1, limit) for b in band) / 3
    c = math.cos(a)
    return right * (1 + c) / 2 + left * (1 - c) / 2


BODY_TILT_MAX = 15.0    # degrees either way: a body ring lies across her body's axis, which leans this much at most
BODY_TURN_MAX = 6.0     # degrees: and at most this far from its WPF tilt (her arms and legs pull a seated pose's axis)
CORE_PX = 40.0          # art px: deeper than this inside her outline is her torso, not an arm
LIMB_ROOM = 6.0         # art px between a limb's outline and the small ring round it
LIMB_TURN_MAX = 25.0    # degrees: a limb ring turns at most this far from its WPF tilt (the window may catch her body)


def core_centre(mask: Mask, y: float, guess: float) -> float | None:
    """The middle of her torso's core (Mask.core) on the row at height y: the run of core pixels nearest
    the guess, if one is within 150 px of it."""
    xs = [x for x in range(int(guess - 300), int(guess + 301), 4) if mask.core(x, y)]
    if not xs:
        return None
    runs, start = [], xs[0]
    for a, b in zip(xs, xs[1:] + [None]):
        if b is None or b - a > 4:
            runs.append((start, a))
            start = b
    lo, hi = min(runs, key=lambda r: 0 if r[0] <= guess <= r[1] else min(abs(r[0] - guess), abs(r[1] - guess)))
    mid = (lo + hi) / 2
    return mid if abs(mid - guess) <= 150 else None


def body_tilt(mask: Mask, cx: float, cy: float) -> float | None:
    """The tilt across her body's local axis at height cy, as degrees clockwise: a least-squares line through
    the middle of her torso's core (Mask.core: her arms and other thin parts left out) on the rows from 60 px
    above to 60 px below, each row found from the one next to it, rows more than 20 px off the line left
    out. None if her core is not on enough of those rows or the line leans BODY_TILT_MAX or more."""
    start = core_centre(mask, cy, cx)
    if start is None:
        return None
    rows = [(cy, start)]
    for direction in (-1, 1):
        guess = start
        for k in range(1, 7):
            x = core_centre(mask, cy + direction * 10 * k, guess)
            if x is None:
                break
            rows.append((cy + direction * 10 * k, x))
            guess = x

    def fit(points: list[tuple[float, float]]) -> tuple[float, float]:
        my = sum(y for y, _ in points) / len(points)
        mx = sum(x for _, x in points) / len(points)
        slope = sum((y - my) * (x - mx) for y, x in points) / sum((y - my) ** 2 for y, _ in points)
        return slope, mx - slope * my

    if len(rows) < 7:
        return None
    slope, at = fit(rows)
    rows = [(y, x) for y, x in rows if abs(x - (at + slope * y)) <= 20]
    if len(rows) < 7:
        return None
    slope, _ = fit(rows)
    tilt = math.degrees(math.atan(-slope))
    return tilt if abs(tilt) < BODY_TILT_MAX else None


def hug_ring(ring: dict, mask: Mask) -> dict | None:
    """A body ring fitted to her: tilted across her body's local axis (body_tilt, within BODY_TURN_MAX of its
    WPF tilt, which holds the pose's viewing angle), centred on her at its
    height, and at each angle HUG_K times as far out as she reaches there plus HUG_ROOM px, so it wraps close
    round her silhouette instead of floating beside her. It keeps its height and shape (ry to rx). With its
    WPF tilt if the fitted one would not show round her; None if neither does (the ring keeps its WPF fit)."""
    tilt = body_tilt(mask, ring["cx"], ring["cy"])
    if tilt is not None:
        tilt = round(ring["tilt"] + max(-BODY_TURN_MAX, min(BODY_TURN_MAX, tilt - ring["tilt"])), 1)
    for t in ([tilt] if tilt is not None else []) + [ring["tilt"]]:
        fitted = fit_body_ring({**ring, "tilt": t}, mask)
        if fitted:
            return fitted
    return None


def fit_body_ring(ring: dict, mask: Mask) -> dict | None:
    limit = ring["rx"] * 1.5
    t = math.radians(ring["tilt"])
    right = mask.reach(ring["cx"], ring["cy"], ring["tilt"], 0.0, 1, limit)
    left = mask.reach(ring["cx"], ring["cy"], ring["tilt"], 0.0, -1, limit)
    fitted = dict(ring)
    if min(right, left) > 0.15 * ring["rx"]:
        shift = (right - left) / 2
        fitted["cx"] = round(ring["cx"] + shift * math.cos(t), 1)
        fitted["cy"] = round(ring["cy"] + shift * math.sin(t), 1)
    reach = [reach_round(fitted, mask, 2 * math.pi * i / PROFILE_STEPS, limit) for i in range(PROFILE_STEPS)]
    if sum(reach) / len(reach) < ring["rx"] * 0.2:
        return None   # she is hardly on this ring's line: nothing to follow
    target = smooth_periodic([HUG_K * r + HUG_ROOM for r in reach], PROFILE_HARMONICS)
    rx = min(max(sum(target) / len(target), 0.7 * ring["rx"]), 1.15 * ring["rx"])
    candidate = {**fitted, "rx": round(rx, 1), "ry": round(ring["ry"] * rx / ring["rx"], 1),
                 "profile": [round(min(max(v / rx, PROFILE_RANGE[0]), PROFILE_RANGE[1]), 3) for v in target]}
    if not shows_round_her(candidate, mask):
        return candidate
    return None


def make_ring(spec: str, index: int, scene: str, mask: Mask) -> dict:
    v = parse_numbers(spec)
    if len(v) < 9:
        raise ValueError(f"{scene}: ring '{spec}' needs 9 numbers")
    ring = {
        "id": f"{scene}-{index + 1}", "kind": "ring",
        "cx": v[0], "cy": v[1], "rx": v[2], "ry": v[3], "tilt": v[4],
        "period": v[5], "dir": 1 if v[6] >= 0 else -1, "share": v[7], "width": v[8],
        # Where a still frame shows the light: on the near half, just right of centre (as in the WPF window)
        "phase": round((0.2 + 0.1 * index) % 1.0, 3),
    }
    if ring["rx"] >= HUG_MIN_RX:
        ring = hug_ring(ring, mask) or ring
    else:
        ring = fit_limb_ring(ring, mask) or ring
    return ring


def fit_limb_ring(ring: dict, mask: Mask) -> dict | None:
    """A small ring round a limb or a prop fitted to it: tilted across the limb's axis (the long axis of her
    outline within 1.6 radii of the ring's centre; the WPF tilt if that outline is not long, or turns more
    than LIMB_TURN_MAX from it), centred across the limb, and 1.3 times its half-thickness plus LIMB_ROOM
    wide. It keeps its shape (ry to rx). None if it would not show round her (the ring keeps its WPF fit)."""
    cx, cy, r0 = ring["cx"], ring["cy"], ring["rx"]
    reach = 1.6 * r0
    pts = [(x, y) for x in range(int(cx - reach), int(cx + reach) + 1, 2)
           for y in range(int(cy - reach), int(cy + reach) + 1, 2)
           if (x - cx) ** 2 + (y - cy) ** 2 <= reach * reach and mask.her(x, y)]
    if len(pts) < 20:
        return None
    mx = sum(x for x, _ in pts) / len(pts)
    my = sum(y for _, y in pts) / len(pts)
    sxx = sum((x - mx) ** 2 for x, _ in pts) / len(pts)
    syy = sum((y - my) ** 2 for _, y in pts) / len(pts)
    sxy = sum((x - mx) * (y - my) for x, y in pts) / len(pts)
    spread = math.sqrt(max((sxx - syy) ** 2 + 4 * sxy * sxy, 0.0))
    long_, short = (sxx + syy + spread) / 2, (sxx + syy - spread) / 2
    tilt = ring["tilt"]
    if long_ > 1.6 * max(short, 1e-6):
        axis = math.degrees(0.5 * math.atan2(2 * sxy, sxx - syy))
        across = (axis + 90 + 90) % 180 - 90
        turn = (across - ring["tilt"] + 90) % 180 - 90
        if abs(turn) <= LIMB_TURN_MAX:
            tilt = round(ring["tilt"] + turn, 1)
    t = math.radians(tilt)
    right = mask.reach(cx, cy, tilt, 0.0, 1, 2 * r0, gap=8.0)
    left = mask.reach(cx, cy, tilt, 0.0, -1, 2 * r0, gap=8.0)
    if min(right, left) <= 0:
        return None
    shift = (right - left) / 2
    rx = min(max(1.3 * (right + left) / 2 + LIMB_ROOM, 0.6 * r0), 1.6 * r0)
    fitted = {**ring, "cx": round(cx + shift * math.cos(t), 1), "cy": round(cy + shift * math.sin(t), 1),
              "tilt": tilt, "rx": round(rx, 1), "ry": round(ring["ry"] * rx / r0, 1)}
    return None if shows_round_her(fitted, mask) else fitted


# ---- The helix ----

def body_line(mask: Mask, y: float, guess: float, limit: float = 420.0) -> tuple[float, float] | None:
    """Her centre and half-width on the row at height y, found from `guess` outwards (gaps over 36 px end
    her on that side)."""
    right = mask.reach(guess, y, 0.0, 0.0, 1, limit)
    left = mask.reach(guess, y, 0.0, 0.0, -1, limit)
    if right + left < 20:
        return None
    lo, hi = guess - left, guess + right
    return (lo + hi) / 2, (hi - lo) / 2


def make_helix(spec: dict, scene: str, mask: Mask) -> dict:
    """A helix climbing round her: stations every 10 px of height from bottom to top, each centred on her
    body at that height, rx = 1.22 times her half-width there (kept within 140..320), ry = 0.17 rx, tilted
    across her body's local axis; smoothed along the height so it turns evenly."""
    bottom, top = spec["bottom"], spec["top"]
    # An odd count, so every other station (as written) is still evenly spaced
    count = 2 * max(2, int(round((bottom - top) / 20))) + 1
    rows = []
    guess = None
    for i in range(count):
        y = bottom + (top - bottom) * i / (count - 1)
        if guess is None:
            # Start from the middle of her widest solid run on the first row
            xs = [x for x in range(0, mask.size[0], 2) if mask.her(x, y)]
            guess = (xs[0] + xs[-1]) / 2 if xs else mask.size[0] * 0.75
        line = body_line(mask, y, guess)
        if line is None:
            raise ValueError(f"{scene}: the helix leaves her at y {y:.0f}")
        rows.append((y, line[0], line[1]))
        guess = line[0]

    def smoothed(values: list[float], radius: int) -> list[float]:
        out = []
        for i in range(len(values)):
            window = values[max(0, i - radius): i + radius + 1]
            out.append(sum(window) / len(window))
        return out

    ys = [r[0] for r in rows]
    # Her reach at each height: the widest she is within 30 px above or below (a turn's far half rises or
    # falls across that much), so the ends of every half clear her.
    lo = [min(r[1] - r[2] for r in rows[max(0, i - 3): i + 4]) for i in range(len(rows))]
    hi = [max(r[1] + r[2] for r in rows[max(0, i - 3): i + 4]) for i in range(len(rows))]
    cxs = smoothed([(a + b) / 2 for a, b in zip(lo, hi)], 8)
    halfs = smoothed([(b - a) / 2 for a, b in zip(lo, hi)], 5)
    stations = []
    for i, (y, cx, half) in enumerate(zip(ys, cxs, halfs)):
        # Her local axis from the centre line 80 px above and below; the rings lie across it
        j0, j1 = max(0, i - 8), min(len(ys) - 1, i + 8)
        dx, dy = cxs[j1] - cxs[j0], ys[j1] - ys[j0]
        tilt = math.degrees(math.atan2(dx, -dy)) if dy else 0.0
        rx = min(max(half * 1.22, 140.0), 320.0)
        stations.append({"cx": round(cx, 1), "cy": round(y, 1), "rx": round(rx, 1),
                         "ry": round(rx * 0.17, 1), "tilt": round(max(-5.0, min(5.0, tilt)), 1)})
    # Fewer stations in the file: every other one (both ends kept, the count is odd)
    keep = stations[::2]
    return {
        "id": f"{scene}-helix", "kind": "helix", "turns": spec["turns"], "period": spec["period"],
        "dir": spec["dir"], "share": spec["share"], "width": spec["width"], "phase": 0.35,
        "lights": spec["lights"], "stations": keep,
    }


# ---- The weave ----

WEAVE_STEPS = 720       # samples per turn when finding where a thread crosses her
WEAVE_MIN_RUN = 14.0    # art px: a crossing shorter than this (a strand of hair) does not count


def plain_halves(thread: dict, mask: Mask, lap: float) -> list[list[float]]:
    """The WPF window's rule as intervals: every near half (angles 0..pi of each turn) in front. With the mask,
    each change of layer moves to the nearest place where it does not show (see the steps below)."""
    turns = turns_of(thread)
    count = int(round(2 * turns))
    cuts = [k / (2 * turns) for k in range(count + 1)]
    for i, u in enumerate(cuts):
        # First where the stretch in front gets shorter (the thread dips under her edge sooner), up to a
        # fifth of a turn; then the other way, up to a tenth
        shrink = 1 if i % 2 == 0 else -1
        steps = [shrink * j / WEAVE_STEPS for j in range(0, 145)] + [-shrink * j / WEAVE_STEPS for j in range(1, 73)]
        for d in steps:
            v = u + d / turns
            if thread["kind"] == "helix" and not 0 < v < 1:
                continue
            if clean_change(thread, v % 1.0, mask, lap):
                cuts[i] = v
                break
    spans = [[cuts[k], cuts[k + 1]] for k in range(0, count, 2)]
    if thread["kind"] == "ring" and spans[0][0] < 0:
        spans = [[0.0, spans[0][1]]] + spans[1:] + [[1 + spans[0][0], 1.0]]
    return [[round(a, 4), round(b, 4)] for a, b in spans]


def lap_of(thread: dict) -> float:
    """A thread's length (art px)."""
    n = int(WEAVE_STEPS * turns_of(thread))
    pts = [point_at(thread, i / n)[:2] for i in range(n + 1)]
    return sum(math.dist(pts[i], pts[i + 1]) for i in range(n))


def clean_change(thread: dict, u: float, mask: Mask, lap: float) -> bool:
    """Whether the thread can change layer at u unseen: it and 1.25 widths + 3 px either side are outside her."""
    du = (1.25 * thread["width"] + 3) / max(lap, 1.0)
    return not any(mask.her(*point_at(thread, min(max(u + k * du / 2, 0.0), 1.0))[:2]) for k in (-2, -1, 0, 1, 2))


def in_front(front: list[list[float]], u: float) -> bool:
    return any(a <= u < b for a, b in front)


def weave_problems(thread: dict, front: list[list[float]], mask: Mask, lap: float,
                   edges: list[float] = ()) -> list[str]:
    """What is wrong with a weave, or nothing: in every half turn the longest crossing of her keeps its side
    (at least 80% of it), and the thread changes layer only where it and 1.25 widths + 3 px either side
    are outside her."""
    problems = []
    turns = turns_of(thread)
    steps = 360
    for h in range(int(round(2 * turns))):
        us = [(h + (i + 0.5) / steps) / (2 * turns) for i in range(steps)]
        best = max(runs_of([mask.her(*point_at(thread, u)[:2]) for u in us]), key=lambda r: r[1] - r[0],
                   default=(0, 0))
        if best[1] - best[0] < 3:
            continue
        near = h % 2 == 0
        # (where something lies in front of her the thread passes under it, whichever side it is on)
        own = [i for i in range(*best) if not mask.under(*point_at(thread, us[i])[:2], thread["id"])] or list(range(*best))
        kept = sum(in_front(front, us[i]) == near for i in own) / len(own)
        if kept < 0.8:
            problems.append(f"half turn {h}: its main crossing keeps its side for only {kept:.0%}")
    for a, b in front:
        for u in (a, b):
            if u in (0.0, 1.0) and (thread["kind"] == "ring" or not 0 < u < 1):
                continue
            # (a change occlude() put on an arm's drawn edge is meant to be seen: the thread goes under it)
            on_edge = any(abs(u - e) < 1.5 / (WEAVE_STEPS * turns_of(thread)) for e in edges)
            if not on_edge and not clean_change(thread, u, mask, lap):
                problems.append(f"it changes layer inside her at {u}")
    return problems


def weave(thread: dict, mask: Mask) -> tuple[list[list[float]], list[str]]:
    """The thread's weave ("front") and what is wrong with it: over and under her (weave_round) if that
    changes layer cleanly, else the WPF window's near and far halves with clean changes where it can."""
    lap = lap_of(thread)
    front, edges = occlude(thread, weave_round(thread, mask, 3 * thread["width"] + 8), mask)
    problems = weave_problems(thread, front, mask, lap, edges)
    if problems:
        front, edges = occlude(thread, plain_halves(thread, mask, lap), mask)
        problems = weave_problems(thread, front, mask, lap, edges)
    return front, problems


SNAP_PX = 14.0   # how far a change of layer may move to sit on an arm's drawn edge


def occlude(thread: dict, front: list[list[float]], mask: Mask) -> tuple[list[list[float]], list[float]]:
    """Where the thread would be drawn over her but something lies in front of her body there (an arm, a
    hand, a prop: the scene's occluders), a thread round her body passes under that instead: more than one
    crossing on the near side. Each change of layer this makes moves to the strongest change of brightness
    in the art within SNAP_PX along the thread, so it sits on the arm's drawn outline: outwards where the arm
    is wider than its rough outline, inwards where the outline is too wide (the thread then stays over her
    body up to the arm's edge). Returns the new "front" and where (u) those changes are."""
    if thread["kind"] == "ring" and thread["rx"] < HUG_MIN_RX:
        return front, []   # a small ring wraps the limb or prop itself: it goes over it on its near side
    closed = thread["kind"] == "ring"
    n = int(WEAVE_STEPS * turns_of(thread))
    pts = [point_at(thread, (i + 0.5) / n) for i in range(n)]
    layer = [in_front(front, (i + 0.5) / n) for i in range(n)]
    hidden = [layer[i] and mask.under(*pts[i][:2], thread["id"]) for i in range(n)]
    runs = runs_of(hidden)
    if not runs:
        return front, []
    if closed and len(runs) > 1 and runs[0][0] == 0 and runs[-1][1] == n:
        runs = [(runs[-1][0], runs[0][1] + n)] + runs[1:-1]   # one stretch across the ring's start
    k = max(1, int(SNAP_PX / max(lap_of(thread) / n, 1e-6)))
    luma = [mask.brightness(*p[:2]) for p in pts]

    def edge(j: int) -> int:
        return abs(luma[j % n] - luma[(j - 1) % n])

    def lowest(j: int) -> int:
        return j if closed else max(1, j)

    def highest(j: int) -> int:
        return j if closed else min(n - 1, j)

    edges = []
    for start, end in runs:
        mid = (start + end) // 2
        before = range(lowest(start - k), min(mid, highest(start + k)) + 1)
        after = range(max(mid + 1, lowest(end - k)), highest(end + k) + 1)
        best_start = max(before, key=edge) if before else start
        best_end = max(after, key=edge) if after else end
        for i in range(best_start, best_end):
            layer[i % n] = False
        edges += [(best_start % n) / n, (best_end % n) / n]
    spans = []
    for m in range(n):
        if layer[m] and (m == 0 or not layer[m - 1]):
            spans.append([m / n, None])
        if layer[m] and (m == n - 1 or not layer[m + 1]):
            spans[-1][1] = (m + 1) / n
    return [[round(a, 4), round(b, 4)] for a, b in spans], edges


def weave_round(thread: dict, mask: Mask, min_gap: float) -> list[list[float]]:
    """Where a thread is drawn in front of her: [[u0, u1], ...] in share of its angle (the rest is drawn
    behind her). The thread weaves over and under her along its length: in each half turn its longest
    crossing of her silhouette keeps its side (the near half's in front of her body, the far half's behind),
    and the other crossings of that half turn (an arm, a hand, a prop) alternate under and over from there.
    The thread changes layer only in the middle of a gap between two crossings, outside her and at least
    min_gap px long, so the change never shows."""
    closed = thread["kind"] == "ring"
    turns = turns_of(thread)
    n = int(WEAVE_STEPS * turns)
    us = [(i + 0.5) / n for i in range(n)]
    pts = [point_at(thread, u) for u in us]
    inside = [mask.her(x, y) for x, y, _ in pts]
    step = [math.dist(pts[i][:2], pts[(i + 1) % n][:2]) for i in range(n)]

    # Runs of samples inside her: [start, end] (end inclusive; may pass the end of a closed ring)
    runs = [[a, b - 1] for a, b in runs_of(inside)]
    if closed and len(runs) > 1 and runs[0][0] == 0 and runs[-1][1] == n - 1:
        runs[0] = [runs[-1][0], runs[0][1] + n]
        runs.pop()
    if not runs:
        return []

    def length(a: int, b: int) -> float:
        return sum(step[k % n] for k in range(a, b))

    # Crossings closer than a clean gap are one crossing; a very short one is none
    merged = [runs[0]]
    for r in runs[1:]:
        if length(merged[-1][1], r[0]) < min_gap:
            merged[-1][1] = r[1]
        else:
            merged.append(r)
    if closed and len(merged) > 1 and length(merged[-1][1], merged[0][0] + n) < min_gap:
        merged[0] = [merged[-1][0], merged[0][1] + n]
        merged.pop()
    runs = [r for r in merged if length(r[0], r[1] + 1) >= WEAVE_MIN_RUN] or merged

    # Each crossing's side: the longest in each half turn keeps its own, the others alternate from it
    def half_of(r: list[int]) -> int:
        return int(pts[((r[0] + r[1]) // 2) % n][2] // math.pi) % (2 * int(math.ceil(turns)))

    front = {}
    for h in sorted({half_of(r) for r in runs}):
        group = [k for k, r in enumerate(runs) if half_of(r) == h]
        main = max(group, key=lambda k: length(runs[k][0], runs[k][1] + 1))
        near = math.sin(pts[((runs[main][0] + runs[main][1]) // 2) % n][2]) > 0
        for pos, k in enumerate(group):
            front[k] = near if (pos - group.index(main)) % 2 == 0 else not near

    # Every sample takes its crossing's side; a gap takes its neighbours', changing in its middle
    layer = [None] * n
    for k, r in enumerate(runs):
        for m in range(r[0], r[1] + 1):
            layer[m % n] = front[k]
    count = len(runs)
    pairs = range(count) if closed else range(count - 1)
    for k in pairs:
        a_end = runs[k][1]
        b_start = runs[(k + 1) % count][0] + (n if closed and k == count - 1 else 0)
        mid = (a_end + b_start) // 2
        for m in range(a_end + 1, b_start):
            layer[m % n] = front[k] if m <= mid else front[(k + 1) % count]
    if not closed:
        for m in range(0, runs[0][0]):
            layer[m] = front[0]
        for m in range(runs[-1][1] + 1, n):
            layer[m] = front[count - 1]

    # As intervals of u; a closed ring's interval over its start is split in two
    spans = []
    for m in range(n):
        if layer[m] and (m == 0 or not layer[m - 1]):
            spans.append([m / n, None])
        if layer[m] and (m == n - 1 or not layer[m + 1]):
            spans[-1][1] = (m + 1) / n
    return [[round(a, 4), round(b, 4)] for a, b in spans]


# ---- Scenes ----

def make_scene(scene: str) -> dict:
    spec = SCENES[scene]
    art = spec["art"]
    clean = art.replace(".jpg", "_clean.jpg")
    mask_name = art.replace(".jpg", "_mask.png")
    mask = Mask(ASSETS / mask_name).with_scene(ASSETS / art, spec.get("occluders", {}), spec.get("round", {}))
    if mask.size != SIZE:
        raise ValueError(f"{mask_name}: {mask.size}, not {SIZE}")
    threads = [make_ring(r, i, scene, mask) for i, r in enumerate(s for s in spec["rings"].split(";") if s.strip())]
    if "helix" in spec:
        threads.append(make_helix(spec["helix"], scene, mask))
    for t in threads:
        problems = shows_round_her(t, mask)
        if problems:
            raise ValueError(f"{scene}: thread {t['id']}: {'; '.join(problems)}")
        t["front"], problems = weave(t, mask)
        # A body thread changes layer only where it does not show; a small ring round a limb whose end lies
        # inside her keeps the WPF window's change at that end
        if problems and (t["kind"] == "helix" or t["rx"] >= HUG_MIN_RX):
            raise ValueError(f"{scene}: thread {t['id']}: {'; '.join(problems)}")
    out = {
        "scene": scene, "art": art, "clean": clean, "mask": mask_name,
        "size": list(SIZE), "focus": list(spec["focus"]), "box": box_round(mask), "threads": threads,
    }
    if spec.get("occluders"):
        out["occluders"] = [{"name": name, "points": [pts[i:i + 2] for i in range(0, len(pts), 2)],
                             "round": spec.get("round", {}).get(name, [])}
                            for name, pts in spec["occluders"].items()]
    if "spot" in spec:
        head, *rest = spec["spot"].split(";")
        x, y, r = parse_numbers(head)
        path = parse_numbers(rest[0]) if rest else []
        out["spot"] = {"x": x, "y": y, "r": r, "path": [path[i:i + 2] for i in range(0, len(path) - 1, 2)],
                       "beat": 1.0}
    return out


def box_round(mask: Mask) -> list[int]:
    """The part of the picture she fills [x0, y0, x1, y1], a few pixels more all round (her soft edge): the stage
    draws only that much of her layer."""
    x0, y0, x1, y1 = mask.bounds
    w, h = mask.size
    return [max(0, x0 - 6), max(0, y0 - 6), min(w, x1 + 6), min(h, y1 + 6)]


def render(data: dict) -> str:
    """The JSON as written: one thread per line block, short number lists on one line."""
    text = json.dumps(data, indent=1)
    # Keep each list of plain numbers on one line (profiles, points, sizes)
    import re

    def flat(m: re.Match) -> str:
        return "[" + ", ".join(p.strip() for p in m.group(1).split(",")) + "]"

    return re.sub(r"\[\s*((?:-?[\d.]+,\s*)*-?[\d.]+)\s*\]", flat, text) + "\n"


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--check", action="store_true", help="only compare the JSON files with what the masks give")
    parser.add_argument("scenes", nargs="*", help="scenes to make (default: all)")
    args = parser.parse_args(argv)
    scenes = args.scenes or sorted(SCENES)
    stale = []
    for scene in scenes:
        if scene not in SCENES:
            parser.error(f"unknown scene {scene}")
        text = render(make_scene(scene))
        file = OUT / f"{scene}.json"
        if args.check:
            if not file.is_file() or file.read_text(encoding="utf-8") != text:
                stale.append(file.name)
        else:
            OUT.mkdir(parents=True, exist_ok=True)
            with file.open("w", encoding="utf-8", newline="\n") as out:
                out.write(text)
            print(file.relative_to(REPO))
    if stale:
        print("out of date (run python tools/hero_threads.py): " + ", ".join(stale), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
