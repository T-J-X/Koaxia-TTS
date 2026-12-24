"""Tests of the hero stage's thread layouts (app/ui/heroes/<scene>.json) against the art's masks.

The far half of every thread is drawn under Kafka and the near half over her (app/ui/js/hero/), so a far half
must show beside her (or its light would vanish for half of every lap) and a near half must cross her (or the
thread would not look wrapped round her). The points are worked out here from the JSON format as documented
in tools/hero_threads.py, independently of the tool.
"""

from __future__ import annotations

import functools
import json
import math
import re
import sys
from pathlib import Path

import pytest

pytest.importorskip("PIL")
from PIL import Image  # noqa: E402

TOOLS = Path(__file__).resolve().parent.parent
REPO = TOOLS.parent
ASSETS = REPO / "install" / "assets"
HEROES = REPO / "app" / "ui" / "heroes"
sys.path.insert(0, str(TOOLS))
import hero_threads  # noqa: E402

SCENES = sorted(p.stem for p in HEROES.glob("*.json"))


def layout(scene):
    return json.loads((HEROES / f"{scene}.json").read_text(encoding="utf-8"))


def her_mask(data):
    return mask_of(data["mask"])


@functools.lru_cache(maxsize=None)
def mask_of(name):
    with Image.open(ASSETS / name) as m:
        alpha = m.getchannel("A")
        w, h = alpha.size
        px = alpha.tobytes()

    def her(x, y):
        return 0 <= x < w and 0 <= y < h and px[int(y) * w + int(x)] >= 128

    return her


def on_ring(r, t, scale=1.0):
    roll = math.radians(r["tilt"])
    dx, dy = scale * r["rx"] * math.cos(t), scale * r["ry"] * math.sin(t)
    return r["cx"] + dx * math.cos(roll) - dy * math.sin(roll), r["cy"] + dx * math.sin(roll) + dy * math.cos(roll)


def profile_at(profile, t):
    if not profile:
        return 1.0
    n = len(profile)
    f = (t / (2 * math.pi)) % 1.0 * n
    i = int(f) % n
    return profile[i] + (profile[(i + 1) % n] - profile[i]) * (f - int(f))


def halves(thread, steps=96):
    """[(near, [(x, y), ...]), ...]: each half turn of a thread, sampled evenly in angle."""
    out = []
    turns = thread["turns"] if thread["kind"] == "helix" else 1
    for h in range(int(round(2 * turns))):
        pts = []
        for i in range(steps):
            t = math.pi * (h + (i + 0.5) / steps)
            if thread["kind"] == "ring":
                pts.append(on_ring(thread, t, profile_at(thread.get("profile"), t)))
            else:
                st = thread["stations"]
                f = t / (2 * math.pi * turns) * (len(st) - 1)
                j = min(int(f), len(st) - 2)
                k = f - j
                mid = {key: st[j][key] * (1 - k) + st[j + 1][key] * k for key in ("cx", "cy", "rx", "ry", "tilt")}
                pts.append(on_ring(mid, t))
        out.append((h % 2 == 0, pts))
    return out


@pytest.mark.parametrize("scene", SCENES)
def test_the_threads_really_go_round_her(scene):
    data = layout(scene)
    her = her_mask(data)
    for thread in data["threads"]:
        for near, pts in halves(thread):
            inside = [her(x, y) for x, y in pts]
            if near:
                crossing = sum(inside) / len(pts)
                assert crossing >= 0.2, f"{scene}: {thread['id']} crosses her for only {crossing:.0%} of a near half"
            else:
                shown = 1 - sum(inside) / len(pts)
                assert shown >= 0.3, f"{scene}: only {shown:.0%} of a far half of {thread['id']} shows beside her"
                assert not (inside[0] and inside[-1]), f"{scene}: both ends of a far half of {thread['id']} are inside her"


def test_every_scene_has_threads_of_its_own():
    """The threads are fitted to each pose, not one layout copied across scenes: no two scenes share a thread."""
    seen = {}
    for scene in SCENES:
        for thread in layout(scene)["threads"]:
            if thread["kind"] == "ring":
                key = ("ring",) + tuple(thread[k] for k in ("cx", "cy", "rx", "ry", "tilt"))
            else:
                key = ("helix",) + tuple(tuple(s[k] for k in ("cx", "cy", "rx")) for s in thread["stations"])
            assert key not in seen, f"{scene} and {seen.get(key)} share a thread"
            seen[key] = scene


def test_the_json_is_what_the_tool_makes_from_the_masks():
    assert hero_threads.main(["--check"]) == 0, "run python tools/hero_threads.py"
    assert set(SCENES) == set(hero_threads.SCENES), "a scene's JSON is missing or left over"


@pytest.mark.parametrize("scene", SCENES)
def test_the_layout_holds_what_the_stage_needs(scene):
    data = layout(scene)
    assert data["scene"] == scene
    assert data["size"] == [1920, 1080]
    assert all(0 < f < 1 for f in data["focus"])
    for name in ("art", "clean", "mask"):
        assert (ASSETS / data[name]).is_file(), f"{scene}: no {data[name]}"
    assert data["threads"], f"{scene}: no threads"
    for thread in data["threads"]:
        assert thread["kind"] in ("ring", "helix")
        assert thread["period"] > 0 and thread["dir"] in (1, -1)
        assert 0 < thread["share"] < 1 and 1 <= thread["width"] <= 8 and 0 <= thread["phase"] < 1
        if thread["kind"] == "ring":
            assert thread["rx"] > thread["ry"] > 0
            profile = thread.get("profile")
            if profile:
                assert len(profile) >= 16 and all(0.75 <= p <= 1.3 for p in profile)
        else:
            assert thread["turns"] >= 2 and thread["lights"] >= 1 and len(thread["stations"]) >= 4
    with Image.open(ASSETS / data["mask"]) as m:
        assert m.size == (1920, 1080) and "A" in m.getbands()


def test_the_body_rings_hug_her_and_the_runway_has_a_helix():
    profiled = sum(1 for s in SCENES for t in layout(s)["threads"] if t.get("profile"))
    assert profiled >= 8, "the body rings do not follow her silhouette"
    runway = layout("studio_models")["threads"]
    helix = [t for t in runway if t["kind"] == "helix"]
    assert helix, "the runway figure has no helix"
    ys = [s["cy"] for s in helix[0]["stations"]]
    assert ys == sorted(ys, reverse=True) and ys[0] - ys[-1] > 250, "the helix does not climb up her"


def test_the_exam_heartbeat_runs_down_the_tube_to_the_chestpiece():
    spot = layout("studio_health")["spot"]
    assert (spot["x"], spot["y"], spot["r"]) == (1362, 462, 15)
    path = spot["path"]
    assert len(path) >= 4
    assert path[0][1] < path[-1][1], "the light runs down the tube"
    assert math.dist(path[-1], (spot["x"], spot["y"])) < 3 * spot["r"], "the tube ends at the chestpiece"


def test_every_screen_of_the_app_has_a_layout_and_its_art_is_staged():
    hero_js = (REPO / "app" / "ui" / "js" / "hero.js").read_text(encoding="utf-8")
    block = re.search(r"export const SCENES = \{(.*?)\};", hero_js, re.S)
    assert block, "SCENES not found in hero.js"
    screens = re.findall(r"^\s*(\w+):", block.group(1), re.M)
    assert screens == ["studio", "studio_penthouse", "studio_wow", "studio_health", "studio_models", "install"]
    patterns = [
        re.compile("^" + ".*".join(re.escape(part) for part in line.strip().split("*")) + "$")
        for line in (REPO / "app" / "shell" / "ui-assets.txt").read_text(encoding="utf-8").splitlines()
        if line.strip() and not line.startswith("#")
    ]
    for scene in screens:
        data = layout(scene)
        for name in ("art", "clean", "mask"):
            assert any(p.match(data[name]) for p in patterns), f"{data[name]} is not in ui-assets.txt"


def point(thread, u):
    """The point at share u (0..1) of a thread's angle, and the angle."""
    turns = thread["turns"] if thread["kind"] == "helix" else 1
    t = 2 * math.pi * turns * u
    if thread["kind"] == "ring":
        return on_ring(thread, t, profile_at(thread.get("profile"), t)), t
    st = thread["stations"]
    f = min(max(u, 0.0), 1.0) * (len(st) - 1)
    j = min(int(f), len(st) - 2)
    k = f - j
    mid = {key: st[j][key] * (1 - k) + st[j + 1][key] * k for key in ("cx", "cy", "rx", "ry", "tilt")}
    return on_ring(mid, t), t


def in_front(front, u):
    return any(a <= u < b for a, b in front)


def occluders(data):
    """What lies in front of her body in a scene: [(polygon [(x, y), ...] in art px, the ids of the threads
    that go round it too rather than under it)]."""
    return [([tuple(p) for p in o["points"]], set(o.get("round", []))) for o in data.get("occluders", [])]


def in_polygon(poly, x, y):
    hit = False
    for (x0, y0), (x1, y1) in zip(poly, poly[1:] + poly[:1]):
        if (y0 > y) != (y1 > y) and x < x0 + (y - y0) * (x1 - x0) / (y1 - y0):
            hit = not hit
    return hit


def on_occluder(her, polys, x, y, thread_id=""):
    return her(x, y) and any(in_polygon(p, x, y) for p, round_ in polys if thread_id not in round_)


def body_thread(thread):
    """A thread round her body (a body ring or the helix), not a small ring round a limb or a prop."""
    return thread["kind"] == "helix" or thread["rx"] >= 150


def drawn(thread, her, polys, steps=2000):
    """What the stage draws along a thread: [(x, y, near half?, drawn over her?, on her?, under an occluder?)]."""
    turns = thread["turns"] if thread["kind"] == "helix" else 1
    out = []
    for i in range(int(steps * turns)):
        u = (i + 0.5) / int(steps * turns)
        (x, y), t = point(thread, u)
        on = her(x, y)
        out.append((x, y, math.sin(t) > 0, in_front(thread["front"], u), on,
                    body_thread(thread) and on_occluder(her, polys, x, y, thread["id"])))
    return out


@pytest.mark.parametrize("scene", SCENES)
def test_the_threads_weave_over_and_under_her(scene):
    """Each thread says where it is drawn over her ("front"). In every half turn its longest crossing of her
    keeps its side (the near half's over her, the far half's under her) for at least 80% of it, leaving out
    where an arm, a hand or a prop lies in front of her (the scene's occluders: a thread round her body passes
    under those). A thread round her body changes layer only where it, and a little either side, is outside
    her (or the change would show as a cut), or where it goes under an occluder (an arm lies on its hidden side).
    Small rings round a limb may keep the WPF window's change at a ring end."""
    data = layout(scene)
    her = her_mask(data)
    polys = occluders(data)
    for thread in data["threads"]:
        front = thread["front"]
        assert all(0 <= a < b <= 1 for a, b in front), f"{thread['id']}: bad intervals {front}"
        assert all(front[i][1] <= front[i + 1][0] for i in range(len(front) - 1)), f"{thread['id']}: overlapping"
        turns = thread["turns"] if thread["kind"] == "helix" else 1
        steps = 300
        for h in range(int(round(2 * turns))):
            us = [(h + (i + 0.5) / steps) / (2 * turns) for i in range(steps)]
            pts = [point(thread, u)[0] for u in us]
            inside = [her(x, y) for x, y in pts]
            best, start = (0, 0), None
            for i, on in enumerate(inside + [False]):
                if on and start is None:
                    start = i
                elif not on and start is not None:
                    best = max(best, (start, i), key=lambda r: r[1] - r[0])
                    start = None
            if best[1] - best[0] < 3:
                continue
            own = [i for i in range(*best)
                   if not (body_thread(thread) and on_occluder(her, polys, *pts[i], thread["id"]))] or list(range(*best))
            near = h % 2 == 0
            kept = sum(in_front(front, us[i]) == near for i in own) / len(own)
            assert kept >= 0.8, f"{scene}: {thread['id']} half turn {h} keeps its side for only {kept:.0%}"
        if not body_thread(thread):
            continue
        pts = [point(thread, i / 720)[0] for i in range(721)]
        lap = sum(math.dist(pts[i], pts[i + 1]) for i in range(720))
        du = (1.25 * thread["width"] + 3) / lap
        for a, b in front:
            for u in (a, b):
                if u in (0.0, 1.0):
                    continue
                # A change inside her is allowed where the thread goes under an arm: on its hidden side, within
                # 20 px along it, the thread is under an occluder
                hidden_side = -1 if u == a else 1   # a front stretch starts at a (hidden before) and ends at b
                step = 20 / lap
                if any(on_occluder(her, polys, *point(thread, min(max(u + hidden_side * step * j / 5, 0.0), 1.0))[0],
                                   thread["id"])
                       for j in range(1, 6)):
                    continue
                for k in (-1, -0.5, 0, 0.5, 1):
                    x, y = point(thread, min(max(u + k * du, 0.0), 1.0))[0]
                    assert not her(x, y), f"{scene}: {thread['id']} changes layer inside her at {u}"


@pytest.mark.parametrize("scene", SCENES)
def test_where_an_arm_lies_in_front_of_her_the_thread_passes_under_it(scene):
    """Checks the layers the stage draws (not the geometric halves): where an arm, a hand or a prop lies in
    front of her (the scene's occluders), the near side of a thread round her body is drawn under it for at
    least 75% (the change of layer sits on the arm's drawn edge, inside the rough outline)."""
    data = layout(scene)
    her = her_mask(data)
    polys = occluders(data)
    for thread in data["threads"]:
        if not body_thread(thread):
            continue
        covered = [s for s in drawn(thread, her, polys) if s[2] and s[5]]
        if covered:
            under = sum(not s[3] for s in covered) / len(covered)
            assert under >= 0.75, f"{scene}: {thread['id']} passes under her arms for only {under:.0%}"


def weaves(samples, closed):
    """Whether a thread goes over her, under something on its near side, and over her again: the stretches
    on her (drawn over: "O", drawn under on the near side: "U", under on the far side: "F"), each at least 8
    samples, in order along the thread (joined across a ring's start), contain O, U, O."""
    marks = [("O" if s[3] else "U" if s[2] else "F") if s[4] else "" for s in samples]
    if closed and "" in marks:
        cut = marks.index("")
        marks = marks[cut:] + marks[:cut]
    runs, last, length = [], None, 0
    for m in marks + [""]:
        if m == last:
            length += 1
            continue
        if last and length >= 8 and (not runs or runs[-1] != last):
            runs.append(last)
        last, length = m, 1
    return "OUO" in "".join(runs)


def test_the_threads_intertwine_with_her():
    """Not rings floating beside her: in the app's scenes, at least four threads round her body go over her,
    under an arm or a prop on their near side, and over her again."""
    woven = []
    for scene in ("studio", "studio_penthouse", "studio_wow", "studio_health", "studio_models"):
        data = layout(scene)
        her = her_mask(data)
        polys = occluders(data)
        for thread in data["threads"]:
            if body_thread(thread) and weaves(drawn(thread, her, polys), thread["kind"] == "ring"):
                woven.append(thread["id"])
    assert len(woven) >= 4, f"only {woven} go over, under and over her"
