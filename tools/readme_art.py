#!/usr/bin/env python3
"""Draws the README's pictures into docs/design/readme/ from the repository's own art.

    python tools/readme_art.py [--shots DIR] [--only NAME ...]

Everything GitHub shows in the README is an image, so the pictures carry their own type and motion:

- Text is drawn as outlines of the app's fonts (install/assets/fonts), shaped with HarfBuzz. An SVG shown as an
  image cannot load a font, and outlines look the same everywhere.
- Motion is CSS inside each SVG. Every picture stands still under prefers-reduced-motion.
- The hero is the app's stage: a scene's empty plate, Kafka cut out by her mask, and the threads of that scene's
  layout in app/ui/heroes, as tools/hero_threads.py fitted them.
- Every picture is a dark card of the stage, so it reads the same on GitHub's light and dark themes. Each comes wide
  and narrow (README.md picks with <picture> and a max-width), so its type stays readable on a phone.
- --shots DIR turns the app's own screenshots into the README's: DIR is what
  `node tools/shot_app.js --state ready --tab all --scale 2 --out DIR` wrote.

Needs Pillow, fonttools and uharfbuzz (build side only; nothing here ships in the kit).
"""

from __future__ import annotations

import argparse
import base64
import io
import json
import math
import re
import sys
from pathlib import Path

import uharfbuzz as hb
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.ttLib import TTFont
from PIL import Image, ImageEnhance, ImageFilter

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "install" / "assets"
HEROES = ROOT / "app" / "ui" / "heroes"
OUT = ROOT / "docs" / "design" / "readme"

FONTS = {
    "display": "Sora-SemiBold.ttf",
    "text": "Geist-Regular.ttf",
    "medium": "Geist-Medium.ttf",
    "semi": "Geist-SemiBold.ttf",
    "mono": "GeistMono-Regular.ttf",
    "monom": "GeistMono-Medium.ttf",
}

# The app's tokens (app/ui/css/kit.css).
DARK = {
    "name": "dark", "text": "#EEF0FF", "muted": "#ADB3D9", "faint": "#8C93C2", "white": "#FFFFFF",
    "line": "#ADB3D9", "line_a": 0.22, "fill": "#8C93C2", "fill_a": 0.10, "panel": "#12142E", "panel_a": 0.72,
    "mag": "#F0509F", "lilac": "#B48CFF", "blue": "#4FB2FF", "blue2": "#3D7BFF", "violet": "#A98BFF",
    "amber": "#FFB84D", "red": "#FF5C77", "green": "#4FD8A0",
    "party": "#AAB4FF", "raid": "#FF9A4D", "guild": "#5FE08A", "glow": 1.0,
}
TAU = math.pi * 2


def n(value: float, digits: int = 1) -> str:
    """A number as short as it can be written."""
    text = f"{value:.{digits}f}"
    if "." in text:
        text = text.rstrip("0").rstrip(".")
    return "0" if text in ("-0", "") else text


def data_uri(image: Image.Image, quality: int = 80, lossless: bool = False) -> str:
    buf = io.BytesIO()
    image.save(buf, "WEBP", quality=quality, method=6, lossless=lossless)
    return "data:image/webp;base64," + base64.b64encode(buf.getvalue()).decode("ascii")


class Type:
    """Text as outlines: each glyph once in <defs>, then one <use> for every letter."""

    def __init__(self) -> None:
        self.fonts: dict[str, tuple[TTFont, hb.Font, object]] = {}
        self.glyphs: dict[str, str] = {}

    def _font(self, key: str):
        if key not in self.fonts:
            path = ASSETS / "fonts" / FONTS[key]
            tt = TTFont(path)
            face = hb.Face(hb.Blob.from_file_path(str(path)))
            self.fonts[key] = (tt, hb.Font(face), tt.getGlyphSet())
        return self.fonts[key]

    def shape(self, key: str, text: str):
        tt, font, _ = self._font(key)
        buf = hb.Buffer()
        buf.add_str(text)
        buf.guess_segment_properties()
        hb.shape(font, buf, {"kern": True, "liga": False})
        order = tt.getGlyphOrder()
        return [(order[info.codepoint], pos.x_advance, pos.x_offset) for info, pos in zip(buf.glyph_infos, buf.glyph_positions)]

    def width(self, key: str, text: str, size: float, tracking: float = 0.0) -> float:
        shaped = self.shape(key, text)
        return sum(adv for _, adv, _ in shaped) * size / 1000 + tracking * size * max(0, len(shaped) - 1)

    def draw(self, key: str, text: str, size: float, x: float, y: float, fill: str, anchor: str = "start",
             tracking: float = 0.0, opacity: float = 1.0, extra: str = "") -> str:
        """`text` with its baseline at y. tracking is in em."""
        _, _, glyph_set = self._font(key)
        shaped = self.shape(key, text)
        total = self.width(key, text, size, tracking)
        if anchor == "middle":
            x -= total / 2
        elif anchor == "end":
            x -= total
        scale = size / 1000
        uses = []
        pen_x = 0.0
        for name, advance, offset in shaped:
            ref = f"{key}-{name}".replace(".", "_")
            if ref not in self.glyphs:
                pen = SVGPathPen(glyph_set, ntos=lambda v: str(int(round(v))))
                glyph_set[name].draw(pen)
                self.glyphs[ref] = pen.getCommands()
            if self.glyphs[ref]:
                uses.append(f'<use href="#{ref}" x="{n(pen_x + offset, 0)}"/>')
            pen_x += advance + tracking * 1000
        alpha = f' fill-opacity="{n(opacity, 2)}"' if opacity < 1 else ""
        return (f'<g transform="translate({n(x)} {n(y)}) scale({n(scale, 4)} -{n(scale, 4)})" fill="{fill}"{alpha}{extra}>'
                + "".join(uses) + "</g>")

    def defs(self) -> str:
        return "".join(f'<path id="{ref}" d="{d}"/>' for ref, d in sorted(self.glyphs.items()))


# ---- the logo: the app's animated lockup, cut down to the one symbol and what it uses -------------------------

def lockup_parts() -> tuple[str, str, str]:
    """(style, defs, drawing) of `koaxia-lockup` from install/assets/koaxia_lockup.svg, whose viewBox is 0 0 99 32."""
    source = (ASSETS / "koaxia_lockup.svg").read_text(encoding="utf-8")
    style = re.search(r"<style>(.*?)</style>", source, re.S).group(1)
    symbol = re.search(r'<symbol id="koaxia-lockup"[^>]*>(.*?)</symbol>', source, re.S).group(1)
    # every element that carries an id, by id (the file keeps each on its own start tag)
    by_id: dict[str, str] = {}
    for match in re.finditer(r'<(\w+)\b[^>]*\bid="(kx-[\w-]+)"[^>]*?(/?)>', source):
        tag, ident, closed = match.group(1), match.group(2), match.group(3)
        if tag == "symbol":
            continue
        if closed:
            by_id[ident] = match.group(0)
        else:
            depth, pos = 1, match.end()
            walker = re.compile(rf"<(/?){tag}\b[^>]*?(/?)>")
            while depth:
                step = walker.search(source, pos)
                if step.group(1):
                    depth -= 1
                elif not step.group(2):
                    depth += 1
                pos = step.end()
            by_id[ident] = source[match.start():pos]
    wanted: list[str] = []
    queue = [symbol]
    while queue:
        text = queue.pop()
        for ident in re.findall(r"#(kx-[\w-]+)", text):
            if ident in by_id and ident not in wanted and f'id="{ident}"' not in symbol:
                wanted.append(ident)
                queue.append(by_id[ident])
    nested = set()
    for ident in wanted:   # an element that lies inside another wanted one comes with it
        for other in wanted:
            if other != ident and f'id="{ident}"' in by_id[other]:
                nested.add(ident)
    defs = "".join(by_id[i] for i in wanted if i not in nested)
    return style, defs, symbol


# ---- the stage: a scene's plate, Kafka through her mask, and her threads -------------------------------------

def outline_at(profile: list[float], angle: float) -> float:
    if not profile:
        return 1.0
    f = ((angle / TAU) % 1) * len(profile)
    i = int(math.floor(f)) % len(profile)
    k = f - math.floor(f)
    return profile[i] * (1 - k) + profile[(i + 1) % len(profile)] * k


def thread_points(thread: dict) -> list[tuple[float, float, float, float]]:
    """A ring's points, with one exactly at every change between behind her and in front: (x, y, share, length)."""
    cuts = [edge for pair in thread.get("front", []) for edge in pair]
    shares = sorted(set([i / 150 for i in range(151)] + cuts))
    tilt = math.radians(thread["tilt"])
    points, length, last = [], 0.0, None
    for share in shares:
        angle = share * TAU
        reach = outline_at(thread.get("profile", []), angle)
        dx = reach * thread["rx"] * math.cos(angle)
        dy = reach * thread["ry"] * math.sin(angle)
        x = thread["cx"] + dx * math.cos(tilt) - dy * math.sin(tilt)
        y = thread["cy"] + dx * math.sin(tilt) + dy * math.cos(tilt)
        if last:
            length += math.hypot(x - last[0], y - last[1])
        last = (x, y, share, length)
        points.append(last)
    return points


def thread_markup(threads: list[dict], k: float, ink: str) -> tuple[str, str]:
    """(behind her, in front of her) as the Setup Guide draws them: far parts thinner and softer, a white head with a
    tail that fades in three steps running round each ring."""
    back, front = "", ""

    def path(points) -> str:
        return "M" + "L".join(f"{n(p[0] * k)} {n(p[1] * k)}" for p in points)

    for thread in threads:
        if thread.get("kind") != "ring":
            continue
        points = thread_points(thread)
        length = points[-1][3] * k
        width = thread["width"] * k
        tail = max(70 * k, thread["share"] * length * 0.55)
        head = 14 * k
        parts = [(head, 0, 1, "#FFFFFF"), (tail * 0.25, head, 0.62, "#E9DDFF"), (tail * 0.3, head + tail * 0.25, 0.32, "#D9CCFF"),
                 (tail * 0.45, head + tail * 0.55, 0.13, "#D9CCFF")]

        def light(d: str, start: float, w: float, strength: float) -> str:
            out = ""
            for size, behind, bright, colour in parts:
                at = thread["phase"] * length
                frm = start - at + (size + behind if thread["dir"] > 0 else -behind)
                out += (f'<path class="run" d="{d}" stroke="{colour}" stroke-width="{n(w)}" opacity="{n(bright * strength, 2)}" '
                        f'stroke-dasharray="{n(size)} {n(length - size)}" stroke-dashoffset="{n(frm)}" '
                        f'style="--t:{n(thread["period"])}s;--a:{n(frm)};--b:{n(frm - thread["dir"] * length)}"/>')
            return out

        runs: list[dict] = []
        for a, b in zip(points, points[1:]):
            mid = (a[2] + b[2]) / 2
            near = any(lo <= mid < hi for lo, hi in thread.get("front", []))
            if runs and runs[-1]["near"] == near:
                runs[-1]["points"].append(b)
            else:
                runs.append({"near": near, "points": [a, b]})
        for run in runs:
            d = path(run["points"])
            w = width if run["near"] else width * 0.7
            glow = [(w * 5.5, 0.09), (w * 2.8, 0.22), (w, 1)] if run["near"] else [(w * 3, 0.08), (w, 0.5)]
            line = "".join(f'<path d="{d}" stroke="url(#{ink})" stroke-width="{n(gw)}" opacity="{go}"/>' for gw, go in glow)
            if run["near"]:
                front += line + light(d, run["points"][0][3] * k, width * 0.9, 1)
            else:
                back += line
        back += light(path(points), 0, width * 0.6, 0.5)
    return back, front


EASE = [(0, 100), (8, 94.5), (15, 88.3), (22, 81.5), (29, 74.3), (35, 66.7), (41, 58.9), (46, 50.9), (52, 42.9), (57, 34.8),
        (63, 26.9), (69, 19.3), (75, 12.1), (83, 5.9), (91, 1.5), (100, 0)]

TJX_CSS = """
@keyframes tjx-base{0%,91.5%,100%{transform:none}92%{transform:translateX(-2.5px) skewX(-4deg)}93.8%{transform:translateX(3.5px) skewX(3deg)}95.6%{transform:translateX(-1.5px)}97.4%{transform:none}}
@keyframes tjx-cyan{0%,91.5%,97.4%,100%{opacity:0;transform:none;clip-path:inset(0)}92%{opacity:.94;transform:translate(-9px,-1px) skewX(-5deg);clip-path:inset(7% 0 52% 0)}93.8%{opacity:.9;transform:translate(8px,1px) skewX(4deg);clip-path:inset(44% 0 15% 0)}95.6%{opacity:.68;transform:translateX(-6px);clip-path:inset(22% 0 22% 0)}}
@keyframes tjx-mag{0%,91.5%,97.4%,100%{opacity:0;transform:none;clip-path:inset(0)}92%{opacity:.94;transform:translate(9px,1px) skewX(4deg);clip-path:inset(52% 0 4% 0)}93.8%{opacity:.9;transform:translate(-8px,-1px) skewX(-4deg);clip-path:inset(11% 0 44% 0)}95.6%{opacity:.68;transform:translateX(6px);clip-path:inset(30% 0 22% 0)}}
@keyframes tjx-tear{0%,91.5%,95.6%,100%{opacity:0;transform:none;clip-path:inset(0)}92%{opacity:.88;transform:translateX(11px);clip-path:inset(33% 0 46% 0)}93.8%{opacity:.8;transform:translateX(-10px);clip-path:inset(66% 0 15% 0)}}
.tjx image{transform-box:fill-box;transform-origin:center;animation:3.77s steps(1,end) infinite}
.tjx .b{animation-name:tjx-base}.tjx .c{opacity:0;animation-name:tjx-cyan}.tjx .m{opacity:0;animation-name:tjx-mag}.tjx .t{opacity:0;animation-name:tjx-tear}
"""


def tjx_mark(x: float, y: float, w: float, t: Type) -> str:
    """BY TJX, the app's signature, with its 0.26 s burst every 3.77 s."""
    h = w * 308 / 720
    size = (270, 116)
    layers = ""
    for cls, name in (("c", "tjx_logo_cyan.png"), ("m", "tjx_logo_mag.png"), ("b", "tjx_logo.png"), ("t", "tjx_logo.png")):
        # (the tear is a second copy of the mark: CSS cannot clip a <use> in every browser)
        uri = data_uri(Image.open(ASSETS / name).convert("RGBA").resize(size, Image.LANCZOS), 80)
        layers += f'<image class="{cls}" x="{n(x)}" y="{n(y)}" width="{n(w)}" height="{n(h)}" href="{uri}"/>'
    by = t.draw("display", "BY", w * 0.15, 0, 0, "#FFFFFF")
    by = f'<g transform="translate({n(x - w * 0.2)} {n(y + h * 0.66)}) skewX(-10)">{by}</g>'
    return f'<g class="tjx">{by}{layers}</g>'


def stage(width: int, height: int, scene: str, t: Type, art_x: float, art_scale: float, scrim_from: float, scrim_to: float,
          radius: int = 32) -> tuple[str, str, str]:
    """(defs, css, drawing) of a scene on a card of width x height. The 1920x1080 art is drawn at art_scale with its
    left edge at art_x (top aligned); the scrim under the words runs out between scrim_from and scrim_to."""
    layout = json.loads((HEROES / f"{scene}.json").read_text(encoding="utf-8"))
    k = art_scale
    aw, ah = layout["size"]
    plate = Image.open(ASSETS / layout["clean"]).convert("RGB")
    plate = plate.resize((1440, 810), Image.LANCZOS).filter(ImageFilter.GaussianBlur(1.2))
    plate = ImageEnhance.Color(ImageEnhance.Contrast(plate).enhance(0.92)).enhance(0.92)
    art = Image.open(ASSETS / layout["art"]).convert("RGB")
    mask = Image.open(ASSETS / layout["mask"])
    alpha = mask.getchannel("A") if mask.mode == "RGBA" and mask.getchannel("A").getextrema()[0] < 255 else mask.convert("L")
    her = art.copy()
    her.putalpha(alpha)
    box = alpha.getbbox()
    her = her.crop(box)
    back, front = thread_markup(layout["threads"], k, "ink")
    stops = "".join(f'<stop offset="{p}%" stop-color="#0A0816" stop-opacity="{n(a * 0.0092, 3)}"/>' for p, a in EASE)
    defs = (
        f'<clipPath id="card"><rect width="{width}" height="{height}" rx="{radius}"/></clipPath>'
        f'<linearGradient id="scrim" gradientUnits="userSpaceOnUse" x1="{n(scrim_from)}" x2="{n(scrim_to)}" y1="0" y2="0">{stops}</linearGradient>'
        f'<linearGradient id="ink" gradientUnits="userSpaceOnUse" x1="{n(950 * k)}" x2="{n(1900 * k)}" y1="0" y2="0">'
        '<stop offset="0" stop-color="#FF5FB4"/><stop offset="0.55" stop-color="#B48CFF"/><stop offset="1" stop-color="#4FC3FF"/></linearGradient>'
        '<linearGradient id="eL" x1="0" x2="1" y1="0" y2="0"><stop offset="0" stop-color="#F0509F" stop-opacity=".42"/><stop offset=".35" stop-color="#A076D5" stop-opacity=".12"/><stop offset="1" stop-color="#A076D5" stop-opacity="0"/></linearGradient>'
        '<linearGradient id="eR" x1="1" x2="0" y1="0" y2="0"><stop offset="0" stop-color="#4FB2FF" stop-opacity=".42"/><stop offset=".35" stop-color="#8F80DE" stop-opacity=".12"/><stop offset="1" stop-color="#8F80DE" stop-opacity="0"/></linearGradient>'
        '<linearGradient id="eB" x1="0" x2="0" y1="1" y2="0"><stop offset="0" stop-color="#8B5CF6" stop-opacity=".46"/><stop offset=".35" stop-color="#9979D9" stop-opacity=".12"/><stop offset="1" stop-color="#9979D9" stop-opacity="0"/></linearGradient>'
        '<linearGradient id="eT" x1="0" x2="1" y1="0" y2="0"><stop offset="0" stop-color="#F0509F" stop-opacity=".9"/><stop offset=".5" stop-color="#FFFFFF" stop-opacity=".5"/><stop offset="1" stop-color="#4FB2FF" stop-opacity=".9"/></linearGradient>'
        '<radialGradient id="pM" cx="0" cy="0" r="1"><stop offset="0" stop-color="#F0509F" stop-opacity=".30"/><stop offset="1" stop-color="#F0509F" stop-opacity="0"/></radialGradient>'
        '<radialGradient id="pB" cx="1" cy="1" r="1"><stop offset="0" stop-color="#6E64FF" stop-opacity=".34"/><stop offset="1" stop-color="#6E64FF" stop-opacity="0"/></radialGradient>'
    )
    css = ("@keyframes run{from{stroke-dashoffset:var(--a)}to{stroke-dashoffset:var(--b)}}"
           ".thr path{fill:none;stroke-linejoin:round}.thr .run{stroke-linecap:round;animation:run var(--t) linear infinite}")
    edge = 200
    drawing = (
        f'<g clip-path="url(#card)"><rect width="{width}" height="{height}" fill="#0A0816"/>'
        f'<image x="{n(art_x)}" y="0" width="{n(aw * k)}" height="{n(ah * k)}" preserveAspectRatio="none" href="{data_uri(plate, 70)}"/>'
        f'<rect width="{width}" height="{height}" fill="url(#scrim)"/>'
        f'<rect width="{edge}" height="{height}" fill="url(#eL)"/><rect x="{width - edge}" width="{edge}" height="{height}" fill="url(#eR)"/>'
        f'<rect y="{height - edge}" width="{width}" height="{edge}" fill="url(#eB)"/>'
        f'<rect width="{n(width * 0.32)}" height="{n(height * 0.5)}" fill="url(#pM)"/>'
        f'<rect x="{n(width * 0.6)}" y="{n(height * 0.45)}" width="{n(width * 0.4)}" height="{n(height * 0.55)}" fill="url(#pB)"/>'
        f'<g class="thr" transform="translate({n(art_x)} 0)">{back}</g>'
        f'<image x="{n(art_x + box[0] * k)}" y="{n(box[1] * k)}" width="{n((box[2] - box[0]) * k)}" height="{n((box[3] - box[1]) * k)}" '
        f'preserveAspectRatio="none" href="{data_uri(her, 84)}"/>'
        f'<g class="thr" transform="translate({n(art_x)} 0)">{front}</g>'
        f'<rect width="{width}" height="1.5" fill="url(#eT)"/></g>'
        f'<rect x=".75" y=".75" width="{width - 1.5}" height="{height - 1.5}" rx="{radius}" fill="none" stroke="#ADB3D9" stroke-opacity=".2" stroke-width="1.5"/>'
    )
    return defs, css, drawing


def lockup(x: float, y: float, height: float, badge: str, t: Type) -> tuple[str, str, str]:
    """(style, defs, drawing): the logo pill with the animated lockup and the holo badge, its top left at x, y."""
    style, defs, symbol = lockup_parts()
    mark_h = height * 0.72
    mark_w = mark_h * 99 / 32
    pad = height * 0.2
    size = height * 0.26
    badge_w = t.width("semi", badge, size) + size * 1.5
    badge_h = size * 1.72
    pill_w = pad + mark_w + pad * 0.6 + badge_w + pad
    bx = x + pad + mark_w + pad * 0.6
    by = y + (height - badge_h) / 2
    defs += ('<linearGradient id="holo" x1="0" x2="1" y1="0" y2=".35"><stop offset="0" stop-color="#FF8AD0"/><stop offset=".25" stop-color="#C7A6FF"/>'
             '<stop offset=".5" stop-color="#7CC4FF"/><stop offset=".72" stop-color="#7FF5E4"/><stop offset="1" stop-color="#FFE3A8"/></linearGradient>'
             '<linearGradient id="pillS" x1="0" x2=".6" y1="0" y2="1"><stop offset="0" stop-color="#FFFFFF" stop-opacity=".12"/><stop offset=".5" stop-color="#FFFFFF" stop-opacity=".02"/></linearGradient>')
    drawing = (
        f'<rect x="{n(x)}" y="{n(y)}" width="{n(pill_w)}" height="{n(height)}" rx="{n(height / 2)}" fill="#0A0C20" fill-opacity=".58"/>'
        f'<rect x="{n(x)}" y="{n(y)}" width="{n(pill_w)}" height="{n(height)}" rx="{n(height / 2)}" fill="url(#pillS)" stroke="#ADB3D9" stroke-opacity=".22" stroke-width="1.2"/>'
        f'<svg x="{n(x + pad)}" y="{n(y + (height - mark_h) / 2)}" width="{n(mark_w)}" height="{n(mark_h)}" viewBox="0 0 99 32" overflow="visible">{symbol}</svg>'
        f'<rect x="{n(bx)}" y="{n(by)}" width="{n(badge_w)}" height="{n(badge_h)}" rx="{n(badge_h / 2)}" fill="url(#holo)"/>'
        f'<rect x="{n(bx)}" y="{n(by)}" width="{n(badge_w)}" height="{n(badge_h / 2)}" rx="{n(badge_h / 2)}" fill="#FFFFFF" fill-opacity=".22"/>'
        + t.draw("semi", badge, size, bx + badge_w / 2, by + badge_h / 2 + size * 0.36, "#140A26", anchor="middle")
    )
    return style, defs, drawing


REDUCED = "@media (prefers-reduced-motion:reduce){*{animation:none!important;transition:none!important}}"


def svg(width: int, height: int, label: str, defs: str, css: str, body: str, t: Type) -> str:
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}" role="img" '
            f'aria-label="{label}"><title>{label}</title><style>{css}{REDUCED}</style><defs>{defs}{t.defs()}</defs>{body}</svg>\n')


def hero(phone: bool = False) -> str:
    t = Type()
    if phone:
        width, height, k = 900, 1120, 0.98
        art_x = width - 1790 * k
        defs, css, drawing = stage(width, height, "studio_penthouse", t, art_x, k, -200, 380)
        l_style, l_defs, l_draw = lockup(48, 48, 96, "Alpha", t)
        lines = [("Kafka reads your", 0), ("World of Warcraft", 0), ("chat aloud.", 0)]
        size, x, y0, lead = 78, 52, 720, 84
        sub = ["In her voice, made on your own PC."]
        sub_size, sub_y = 40, y0 + lead * 2 + 80
        shade = (f'<linearGradient id="low" x1="0" x2="0" y1="0" y2="1"><stop offset="0" stop-color="#0A0816" stop-opacity="0"/>'
                 f'<stop offset=".5" stop-color="#0A0816" stop-opacity=".82"/><stop offset="1" stop-color="#0A0816" stop-opacity=".96"/></linearGradient>')
        defs += shade
        drawing = drawing.replace('<rect width="900" height="1.5"', f'<rect y="{height - 620}" width="{width}" height="620" fill="url(#low)"/><rect width="900" height="1.5"')
        tjx = tjx_mark(width - 210, 60, 160, t)
    else:
        width, height, k = 1600, 800, 1600 / 1920
        defs, css, drawing = stage(width, height, "studio_penthouse", t, 0, k, 420, 1010)
        l_style, l_defs, l_draw = lockup(72, 64, 88, "Alpha", t)
        lines = [("Kafka reads your", 0), ("World of Warcraft", 0), ("chat aloud.", 0)]
        size, x, y0, lead = 92, 76, 318, 100
        sub = ["In her voice, made on your own PC.", "For the Spoken Players addon."]
        sub_size, sub_y = 34, y0 + lead * 2 + 84
        tjx = tjx_mark(width - 236, height - 112, 176, t)
    words = "".join(t.draw("display", text, size, x, y0 + i * lead, "#FFFFFF", tracking=-0.02) for i, (text, _) in enumerate(lines))
    words += "".join(t.draw("text", text, sub_size, x + 2, sub_y + i * sub_size * 1.42, "#EEF0FF", opacity=0.94 if i == 0 else 0.72)
                     for i, text in enumerate(sub))
    label = "Koaxia TTS by TJX. Kafka reads your World of Warcraft chat aloud, in her voice, made on your own PC."
    return svg(width, height, label, defs + l_defs, l_style + css + TJX_CSS, drawing + l_draw + words + tjx, t)


# The loudness of one of the kit's own sample lines (install/assets/voice/Kafka_03_dungeon_run.wav), as the Setup Guide
# draws it: 64 peaks of 0 to 99.
PEAKS = [4, 4, 4, 4, 4, 79, 70, 73, 61, 82, 79, 84, 70, 13, 5, 9, 75, 78, 19, 35, 84, 59, 55, 67, 61, 60, 86, 65, 53, 36, 54, 61, 52,
         48, 43, 8, 5, 4, 4, 4, 4, 4, 4, 6, 70, 99, 77, 30, 82, 66, 53, 55, 30, 18, 53, 68, 44, 16, 6, 5, 18, 16, 5, 4]

# The smallest type is 12 px on the page. The wide pictures are 1600 across and never shown under about 830 px; the
# narrow ones are 800 across and shown down to about 350 px (README.md picks with <picture> and a max-width).
WIDE, NARROW = 1600, 800


def card(width: int, height: int, label: str, defs: str, css: str, body: str, t: Type, pad: int = 28) -> str:
    """A diagram on a piece of the stage: the page's own dark, so it reads the same on GitHub's light and dark themes."""
    k = (width - 2 * pad) / width
    full = round(height * k + 2 * pad)
    back = ('<radialGradient id="cm" cx="0" cy="0" r="1" gradientUnits="objectBoundingBox"><stop offset="0" stop-color="#F0509F" stop-opacity=".17"/>'
            '<stop offset=".7" stop-color="#F0509F" stop-opacity="0"/></radialGradient>'
            '<radialGradient id="cb" cx="1" cy="1" r="1" gradientUnits="objectBoundingBox"><stop offset="0" stop-color="#3D7BFF" stop-opacity=".2"/>'
            '<stop offset=".7" stop-color="#3D7BFF" stop-opacity="0"/></radialGradient>')
    plate = (f'<rect width="{width}" height="{full}" rx="32" fill="#080A1A"/><rect width="{width}" height="{full}" rx="32" fill="url(#cm)"/>'
             f'<rect width="{width}" height="{full}" rx="32" fill="url(#cb)"/>')
    rim = (f'<rect x=".75" y=".75" width="{width - 1.5}" height="{full - 1.5}" rx="32" fill="none" stroke="#ADB3D9" stroke-opacity=".2" stroke-width="1.5"/>')
    return svg(width, full, label, defs + back, css, plate + f'<g transform="translate({pad} {pad}) scale({n(k, 4)})">{body}</g>' + rim, t)


def wave(x: float, y: float, w: float, h: float, fill: str = "url(#voice)") -> str:
    """The sample line's waveform, centred on y: bars that rise and fall while she speaks."""
    step = w / len(PEAKS)
    out = ""
    for i, peak in enumerate(PEAKS):
        bh = max(step * 0.5, peak / 99 * h)
        out += (f'<rect class="bar {"ba" if i % 2 else "bb"}" x="{n(x + i * step)}" y="{n(y - bh / 2)}" width="{n(step * 0.56)}" height="{n(bh)}" '
                f'rx="{n(step * 0.28)}" fill="{fill}" style="animation-delay:{n((i * 37 % 11) * -0.07, 2)}s"/>')
    return out


def voice_gradient(c: dict, x1: float, x2: float, vertical: bool = False) -> str:
    ends = f'x1="0" x2="0" y1="{n(x1)}" y2="{n(x2)}"' if vertical else f'x1="{n(x1)}" x2="{n(x2)}" y1="0" y2="0"'
    return (f'<linearGradient id="voice" gradientUnits="userSpaceOnUse" {ends}><stop offset="0" stop-color="{c["mag"]}"/>'
            f'<stop offset=".55" stop-color="{c["lilac"]}"/><stop offset="1" stop-color="{c["blue"]}"/></linearGradient>')


def panel(c: dict, x: float, y: float, w: float, h: float, r: float = 24, extra: str = "") -> str:
    """A container: a rounded rectangle with an even hairline all round."""
    return (f'<rect x="{n(x)}" y="{n(y)}" width="{n(w)}" height="{n(h)}" rx="{r}" fill="{c["fill"]}" fill-opacity="{c["fill_a"]}" '
            f'stroke="{c["line"]}" stroke-opacity="{c["line_a"]}" stroke-width="1.5"{extra}/>')


def pulse(d: str, c: dict, cls: str = "pulse", delay: float = 0.0) -> str:
    """A light that runs along a thread once a turn."""
    return (f'<path class="{cls}" d="{d}" fill="none" stroke="{c["white"]}" stroke-width="4" stroke-linecap="round" pathLength="100" '
            f'stroke-dasharray="14 200" stroke-dashoffset="14" style="animation-delay:{n(delay, 2)}s"/>')


def thread(d: str, c: dict) -> str:
    glow = f'<path d="{d}" fill="none" stroke="url(#voice)" stroke-width="12" stroke-linecap="round" opacity=".12"/>' if c["glow"] else ""
    return glow + f'<path d="{d}" fill="none" stroke="url(#voice)" stroke-width="3" stroke-linecap="round" opacity=".6"/>'


CHAT = [("raid", "[Raid]", "Tavi: stack on the star"),
        ("party", "[Party]", "Mira: gg, see you tomorrow"),
        ("guild", "[Guild]", "Oro: anyone up for a key?")]
WAVE_CSS = ("@keyframes ba{0%,22%{transform:scaleY(.16)}30%{transform:scaleY(1)}44%{transform:scaleY(.55)}58%{transform:scaleY(.95)}"
            "72%{transform:scaleY(.6)}84%{transform:scaleY(.9)}92%,100%{transform:scaleY(.16)}}"
            "@keyframes bb{0%,22%{transform:scaleY(.16)}32%{transform:scaleY(.7)}46%{transform:scaleY(1)}60%{transform:scaleY(.5)}"
            "74%{transform:scaleY(.92)}86%{transform:scaleY(.66)}92%,100%{transform:scaleY(.16)}}"
            ".bar{transform-box:fill-box;transform-origin:center}.ba{animation:ba 4s ease-in-out infinite}.bb{animation:bb 4s ease-in-out infinite}")
PULSE_CSS = ("@keyframes pulse{0%{stroke-dashoffset:14;opacity:0}3%{opacity:1}21%{stroke-dashoffset:-100;opacity:1}"
             "23%,100%{stroke-dashoffset:-100;opacity:0}}.pulse{opacity:0;animation:pulse 4s linear infinite}")


def flow(narrow: bool = False) -> str:
    """What it does in the game: a line of chat goes in, her voice comes out."""
    c, t = DARK, Type()
    avatar = data_uri(Image.open(ROOT / "docs" / "design" / "brand" / "kafka-avatar-frame-192.png").convert("RGBA"), 88)
    name, hint = "Spoken Players Kafka", "the voice you pick with /sp"

    def chat(x: float, y: float, size: float, lead: float) -> str:
        out = ""
        for i, (channel, tag, text) in enumerate(CHAT):
            tag_w = t.width("monom", tag + " ", size)
            out += (f'<g class="ln" style="animation-delay:{i * 4}s">' + t.draw("monom", tag, size, x, y + i * lead, c[channel])
                    + t.draw("mono", text, size, x + tag_w, y + i * lead, c[channel]) + "</g>")
        return out

    def pill(cx: float, y: float, size: float) -> str:
        w, h = t.width("semi", name, size) + size * 1.8, size * 1.9
        return (f'<rect x="{n(cx - w / 2)}" y="{n(y)}" width="{n(w)}" height="{n(h)}" rx="{n(h / 2)}" fill="{c["fill"]}" fill-opacity="{c["fill_a"] + 0.05}" '
                f'stroke="{c["line"]}" stroke-opacity="{c["line_a"]}" stroke-width="1.5"/>' + t.draw("semi", name, size, cx, y + h * 0.67, c["text"], anchor="middle"))

    if narrow:
        width, height = NARROW, 1010
        a, b = "M400 384 V440", "M400 562 V622"
        body = (t.draw("medium", "World of Warcraft chat", 30, 40, 58, c["muted"]) + panel(c, 24, 84, 752, 300) + chat(58, 172, 31, 82)
                + thread(a, c) + thread(b, c) + pulse(a, c) + pulse(b, c, delay=0.35)
                + pill(400, 440, 31) + t.draw("text", hint, 28, 400, 540, c["faint"], anchor="middle")
                + f'<image x="300" y="622" width="200" height="200" href="{avatar}"/>'
                + wave(120, 892, 560, 110) + t.draw("medium", "Kafka says it", 30, 400, 990, c["muted"], anchor="middle"))
        gradient = voice_gradient(c, 120, 680)
    else:
        width, height = WIDE, 384
        d = "M700 215 C 790 215, 790 158, 868 158 S 950 215, 1036 215"
        body = (t.draw("medium", "World of Warcraft chat", 26, 56, 46, c["muted"]) + panel(c, 24, 70, 676, 290) + chat(60, 154, 28, 76)
                + thread(d, c) + pulse(d, c) + pill(868, 236, 25) + t.draw("text", hint, 24, 868, 322, c["faint"], anchor="middle")
                + f'<image x="1036" y="127" width="176" height="176" href="{avatar}"/>'
                + wave(1240, 215, 336, 150) + t.draw("medium", "Kafka says it", 26, 1240, 46, c["muted"]))
        gradient = voice_gradient(c, 700, 1576)
    css = "@keyframes say{0%{opacity:.34}4%,31%{opacity:1}37%,100%{opacity:.34}}.ln{animation:say 12s linear infinite both}" + PULSE_CSS + WAVE_CSS
    label = "A line of World of Warcraft chat goes to the voice Spoken Players Kafka, the voice you pick with /sp, and Kafka says it aloud."
    return card(width, height, label, gradient, css, body, t)


STEPS = [("Paste the line", ["into Windows PowerShell", "and press Enter"]),
         ("Let it install", ["about 8 GB to download,", "on a PC with an NVIDIA card"]),
         ("Pick her in WoW", ["type /sp and choose", "Spoken Players Kafka"])]


def steps(narrow: bool = False) -> str:
    """Setting it up, in three steps."""
    c, t = DARK, Type()
    if narrow:
        width, height, cw, ch = NARROW, 760, 752, 212
        spots = [(24, 24 + i * 250) for i in range(3)]
        title, text, lead, r = 36, 28, 40, 34
        wires = [f"M{24 + 70} {y + ch} v38" for _, y in spots[:2]]
    else:
        width, height, cw, ch = WIDE, 252, 496, 200
        spots = [(24 + i * 528, 26) for i in range(3)]
        title, text, lead, r = 32, 24, 36, 30
        wires = [f"M{x + cw} {26 + ch / 2} h32" for x, _ in spots[:2]]
    body = ""
    for i, d in enumerate(wires):
        body += thread(d, c) + pulse(d, c, "hop", i * 3 + 2.4)
    for i, ((x, y), (head, lines)) in enumerate(zip(spots, STEPS)):
        cx, cy = x + 46 + r, y + ch / 2
        body += panel(c, x, y, cw, ch) + panel(c, x, y, cw, ch, extra=f' class="on" style="animation-delay:{i * 3}s"').replace(
            f'stroke="{c["line"]}" stroke-opacity="{c["line_a"]}" stroke-width="1.5"', 'stroke="url(#voice)" stroke-width="3"')
        body += (f'<circle cx="{n(cx)}" cy="{n(cy)}" r="{r}" fill="none" stroke="url(#voice)" stroke-width="3"/>'
                 + t.draw("display", str(i + 1), r * 1.1, cx, cy + r * 0.4, c["text"], anchor="middle"))
        tx = cx + r + 30
        body += t.draw("display", head, title, tx, cy - lead * 0.62, c["text"])
        for j, line in enumerate(lines):
            body += t.draw("text", line, text, tx, cy + lead * (0.5 + j), c["muted"])
    css = ("@keyframes on{0%{opacity:0}4%,30%{opacity:1}36%,100%{opacity:0}}.on{opacity:0;animation:on 9s linear infinite}"
           "@keyframes hop{0%{stroke-dashoffset:14;opacity:0}1%{opacity:1}7%{stroke-dashoffset:-100;opacity:1}8%,100%{stroke-dashoffset:-100;opacity:0}}"
           ".hop{opacity:0;animation:hop 9s linear infinite}")
    label = ("Three steps. One: paste the line into Windows PowerShell and press Enter. Two: let it install, about 8 GB to download, on a PC "
             "with an NVIDIA card. Three: in World of Warcraft type /sp and choose Spoken Players Kafka.")
    return card(width, height, label, voice_gradient(c, 0, width), css, body, t)


TOUR = [("voice", "Voice", "Type a line and she says it."),
        ("wow", "WoW", "The steps in the game, and your own word list."),
        ("health", "Health", "Six checks that WoW can use the voice."),
        ("models", "Models", "Which voice model speaks, and its memory.")]


def tour(shots: Path, narrow: bool = False) -> str:
    """The app's four tabs, in turn: the real window, as tools/shot_app.js renders it."""
    t = Type()
    width = NARROW if narrow else WIDE
    win_h = round(width * 676 / 1200)
    name_size, cap_size, foot = (30, 28, 170) if narrow else (30, 28, 150)
    height = win_h + foot
    pixels = (800, 451) if narrow else (1200, 676)
    frames, words = "", ""
    seg = width / len(TOUR)
    for i, (tab, name, caption) in enumerate(TOUR):
        shot = Image.open(shots / ("ready-voice-penthouse.png" if tab == "voice" else f"ready-{tab}.png")).convert("RGBA")
        scale = shot.width / 1224
        shell = shot.crop((int(12 * scale), int(12 * scale), int(1212 * scale), int(688 * scale)))
        flat = Image.new("RGB", shell.size, (8, 10, 26))
        flat.paste(shell, mask=shell.getchannel("A"))
        flat = flat.resize(pixels, Image.LANCZOS)
        frames += (f'<image class="f f{i}" width="{width}" height="{win_h}" preserveAspectRatio="none" href="{data_uri(flat, 74)}" '
                   f'style="animation-delay:{i * 4}s"/>')
        cx = seg * i + seg / 2
        words += (t.draw("semi", name, name_size, cx, win_h + foot * 0.4, "#ADB3D9", anchor="middle")
                  + f'<g class="w w{i}" style="animation-delay:{i * 4}s">' + t.draw("semi", name, name_size, cx, win_h + foot * 0.4, "#FFFFFF", anchor="middle")
                  + f'<rect class="p" x="{n(cx - 70)}" y="{n(win_h + foot * 0.4 + 18)}" width="140" height="4" rx="2" fill="url(#voice)" style="animation-delay:{i * 4}s"/></g>'
                  + f'<g class="w w{i} cap" style="animation-delay:{i * 4}s">' + t.draw("text", caption, cap_size, width / 2, win_h + foot * 0.86, "#ADB3D9", anchor="middle") + "</g>")
    half = f"translate({n(width / 2)}px,0)", f"translate(0,{n(win_h / 2)}px)", f"translate({n(width / 2)}px,{n(win_h / 2)}px)"
    css = ("@keyframes f{0%{opacity:0}2.5%,25%{opacity:1}27.5%,100%{opacity:0}}"
           # the first tab is there from the start, so the frame is never empty
           "@keyframes f0{0%,25%{opacity:1}27.5%,97.5%{opacity:0}100%{opacity:1}}"
           ".f{opacity:0;animation:f 16s linear infinite}.f0{opacity:1;animation-name:f0}"
           ".w{opacity:0;animation:f 16s linear infinite}.w0{animation-name:f0}"
           "@keyframes p{0%{transform:scaleX(0)}25%,100%{transform:scaleX(1)}}"
           ".p{transform-box:fill-box;transform-origin:left;animation:p 16s linear infinite}"
           # standing still, the four tabs lie side by side, two by two
           "@media (prefers-reduced-motion:reduce){.f{opacity:1;transform:scale(.5)}"
           f".f1{{transform:{half[0]} scale(.5)}}.f2{{transform:{half[1]} scale(.5)}}.f3{{transform:{half[2]} scale(.5)}}"
           ".w{opacity:1}.cap{display:none}.p{display:none}}")
    defs = f'<clipPath id="win"><rect width="{width}" height="{win_h}" rx="27"/></clipPath>' + voice_gradient(DARK, 0, width)
    body = (f'<rect width="{width}" height="{height}" rx="32" fill="#080A1A"/>'
            f'<g clip-path="url(#win)"><rect width="{width}" height="{win_h}" fill="#080A1A"/>{frames}</g>'
            f'<rect x=".75" y=".75" width="{width - 1.5}" height="{height - 1.5}" rx="32" fill="none" stroke="#ADB3D9" stroke-opacity=".2" stroke-width="1.5"/>'
            + words)
    label = ("The Koaxia TTS window, tab by tab. Voice: type a line and she says it. WoW: the steps in the game and your own word list. "
             "Health: six checks that WoW can use the voice. Models: which voice model speaks, and its memory.")
    return svg(width, height, label, defs, css, body, t)


LANES = [("blue", 0.2, "Her voice", "Qwen3-TTS on your graphics card", "about 0.2 s after the line, with a free card"),
         ("amber", 4.8, "Piper", "her voice, on the processor", "takes the line if she has made no sound by 4.8 s"),
         ("red", 6.0, "Backup voice", "Windows or Voicepack, in the bridge", "speaks if the server has brought no sound by 6 s")]


def voices(narrow: bool = False) -> str:
    """Three voices deep: who says a line, and when the next one takes over."""
    c, t = DARK, Type()
    if narrow:
        width, height, x0, x1, first, top, pitch = NARROW, 880, 40, 760, 96, 96, 256
        name_size, text_size, mark_size, bar_h = 38, 28, 28, 48
    else:
        width, height, x0, x1, first, top, pitch = WIDE, 500, 480, 1570, 126, 84, 130
        name_size, text_size, mark_size, bar_h = 34, 24, 25, 44
    tail = 60 if narrow else 70

    def at(sec: float) -> float:   # room for the first fifth of a second, then even
        return x0 + (first * sec / 0.2 if sec <= 0.2 else first + (sec - 0.2) / 5.8 * (x1 - x0 - first - tail))

    on_bar = "#080A1A"
    body = ""
    for sec, text in ((0.0, "0 s"), (0.2, "0.2 s"), (4.8, "4.8 s"), (6.0, "6 s")):
        x = at(sec)
        body += f'<path d="M{n(x)} {top - 14} V{height - 28}" stroke="{c["line"]}" stroke-opacity="{c["line_a"]}" stroke-width="1.5" stroke-dasharray="3 7"/>'
        start = narrow and sec <= 0.2
        body += t.draw("monom", text, mark_size, x + (10 if sec == 0.2 and narrow else 0) - (4 if sec == 0 and narrow else 0), top - 34, c["text"], anchor="start" if start else "middle")
    if not narrow:
        body += t.draw("text", "a line arrives", 24, at(0) - 40, top - 34, c["faint"], anchor="end")
    for i, (ink, start, name, what, when) in enumerate(LANES):
        solid = i == 0
        xs = at(start)
        if narrow:
            y0 = top + i * pitch
            y = y0 + 142
            body += t.draw("display", name, name_size, x0, y0 + 52, c["text"]) + t.draw("text", what, text_size, x0, y0 + 90, c["muted"])
            body += t.draw("text", when, text_size, x0, y + 62, c["faint"])
        else:
            y = top + 62 + i * pitch
            body += t.draw("display", name, name_size, 28, y + 2, c["text"]) + t.draw("text", what, text_size, 28, y + 38, c["muted"])
            if solid:
                body_when = t.draw("medium", when, text_size, xs + 380, y + 8, on_bar)
            else:
                body_when = t.draw("text", when, text_size, xs - 24, y + 42, c["muted"], anchor="end")
        body += f'<path d="M{n(at(0))} {y} H{n(xs)}" stroke="{c[ink]}" stroke-opacity=".5" stroke-width="2.5" stroke-dasharray="2 9" stroke-linecap="round"/>'
        dash = "" if solid else ' stroke-dasharray="10 8"'
        body += (f'<rect x="{n(xs)}" y="{n(y - bar_h / 2)}" width="{n(x1 - xs)}" height="{bar_h}" rx="{n(bar_h / 2)}" fill="{c[ink]}" '
                 f'fill-opacity="{0.92 if solid else 0.14}" stroke="{c[ink]}" stroke-width="{0 if solid else 2}"{dash}/>')
        body += (f'<circle cx="{n(xs)}" cy="{y}" r="11" fill="{c[ink]}"/>'
                 f'<circle class="ping g{i}" cx="{n(xs)}" cy="{y}" r="11" fill="none" stroke="{c[ink]}" stroke-width="3"/>')
        if solid:
            body += wave(xs + 46, y, 300, 26, on_bar)
        if not narrow:
            body += body_when
    # the playhead: time passing, once every 9 s
    body += (f'<g class="head"><path d="M{n(at(0))} {top - 14} V{height - 28}" stroke="{c["white"]}" stroke-width="2" stroke-opacity=".8"/>'
             f'<circle cx="{n(at(0))}" cy="{top - 14}" r="6" fill="{c["white"]}"/></g>')
    span = at(6) + 30 - at(0)

    def pct(sec: float) -> float:          # the playhead runs from 5% to 82% of the loop
        return 5 + (at(sec) - at(0)) / span * 77

    ping = "".join(f"@keyframes g{i}{{0%,{n(pct(s))}%{{transform:scale(1);opacity:0}}{n(pct(s) + .5)}%{{opacity:.9}}{n(pct(s) + 9)}%,100%{{transform:scale(3.2);opacity:0}}}}"
                   f".g{i}{{animation:g{i} 9s linear infinite}}" for i, (_, s, *_rest) in enumerate(LANES))
    css = (f"@keyframes head{{0%,4%{{transform:translateX(0);opacity:0}}5%{{transform:translateX(0);opacity:1}}82%{{transform:translateX({n(span)}px);opacity:1}}"
           f"86%,100%{{transform:translateX({n(span)}px);opacity:0}}}}"
           ".head{opacity:0;animation:head 9s linear infinite}.ping{transform-box:fill-box;transform-origin:center;opacity:0}" + ping +
           "@keyframes ba{0%,100%{transform:scaleY(.5)}50%{transform:scaleY(1)}}@keyframes bb{0%,100%{transform:scaleY(1)}50%{transform:scaleY(.45)}}"
           ".bar{transform-box:fill-box;transform-origin:center}.ba{animation:ba 1.3s ease-in-out infinite}.bb{animation:bb 1.1s ease-in-out infinite}")
    label = ("Who says a line. Her voice, Qwen3-TTS on your graphics card, starts about 0.2 seconds after the line arrives when the card is free. "
             "If she has made no sound by 4.8 seconds, Piper, her voice on the processor, takes the line. If the server has brought no sound by "
             "6 seconds, the Windows or Voicepack backup voice inside the bridge speaks.")
    return card(width, height, label, "", css, body, t)


def path_picture(narrow: bool = False) -> str:
    """Under the hood: the way a line takes from the game to her voice."""
    c, t = DARK, Type()
    nodes = [("World of Warcraft", ["Spoken Players addon", "64-bit SAPI 5"]),
             ("kafka_sapi.dll", ["the voice bridge, in Rust", "signed on your PC"]),
             ("Koaxia TTS.exe", ["the TTS server, in Rust", "word list and cache"])]
    outs = [("blue", "Her voice", ["Qwen3-TTS,", "graphics card"]), ("amber", "Piper", ["her voice,", "on the processor"])]
    body, wires = "", []

    def node(x, y, w, h, title, lines, title_size, text_size, lead):
        out = panel(c, x, y, w, h) + t.draw("display", title, title_size, x + w / 2, y + h * 0.34, c["text"], anchor="middle")
        for j, line in enumerate(lines):
            out += t.draw("text", line, text_size, x + w / 2, y + h * 0.34 + lead * (j + 1.15), c["muted"], anchor="middle")
        return out

    def out_box(x, y, w, h, ink, name, lines, name_size, text_size, lead):
        out = panel(c, x, y, w, h, 20) + f'<circle cx="{n(x + 34)}" cy="{n(y + name_size * 1.2)}" r="9" fill="{c[ink]}"/>'
        out += t.draw("semi", name, name_size, x + 58, y + name_size * 1.55, c["text"])
        for j, line in enumerate(lines):
            out += t.draw("text", line, text_size, x + 58, y + name_size * 1.55 + lead * (j + 1), c["muted"])
        return out

    if narrow:
        width, height = NARROW, 1262
        body += t.draw("medium", "A line of chat, from the game to her voice", 30, 40, 58, c["muted"])
        ys = [92, 332, 640]
        for (title, lines), y in zip(nodes, ys):
            body += node(40, y, 620, 186, title, lines, 36, 28, 40)
        wires = ["M350 278 V332", "M350 518 V640", "M192 826 V880", "M508 826 V880"]
        body += t.draw("semi", "named pipe", 28, 378, 572, c["text"]) + t.draw("mono", "0.03 ms a line in CI", 28, 378, 610, c["faint"])
        for (ink, name, lines), x in zip(outs, (40, 356)):
            body += out_box(x, 880, 304, 168, ink, name, lines, 30, 28, 36)
        back = "M660 425 H748 V1162 H660"
        body += out_box(40, 1078, 620, 168, "red", "Backup voice", ["Windows or Voicepack,", "if the server is off or silent for 6 s"], 30, 28, 36)
        gradient = voice_gradient(c, 278, 880, vertical=True)
    else:
        width, height = WIDE, 420
        body += t.draw("medium", "A line of chat, from the game to her voice", 26, 24, 50, c["muted"])
        xs = [24, 344, 850]
        for (title, lines), x in zip(nodes, xs):
            body += node(x, 92, 292, 196, title, lines, 28, 24, 34)
        wires = ["M316 190 H344", "M636 190 H850", "M1142 142 H1180", "M1142 250 H1180"]
        body += t.draw("semi", "named pipe", 24, 743, 168, c["text"], anchor="middle")
        body += t.draw("mono", "0.03 ms", 24, 743, 226, c["faint"], anchor="middle") + t.draw("mono", "a line in CI", 24, 743, 256, c["faint"], anchor="middle")
        body += out_box(1180, 92, 396, 100, "blue", "Her voice", ["Qwen3-TTS, graphics card"], 25, 24, 30)
        body += out_box(1180, 200, 396, 100, "amber", "Piper", ["her voice, on the processor"], 25, 24, 30)
        back = "M490 288 V358 H1180"
        body += out_box(1180, 308, 396, 100, "red", "Backup voice", ["Windows or Voicepack"], 25, 24, 30)
        body += t.draw("text", "if the server is off or silent for 6 s", 24, 830, 346, c["faint"], anchor="middle")
        gradient = voice_gradient(c, 316, 1180)
    lines = ""
    for i, d in enumerate(wires):
        lines += f'<path d="{d}" fill="none" stroke="{c["line"]}" stroke-opacity="{min(1, c["line_a"] * 2.2)}" stroke-width="2.5"/>'
        lines += (f'<path class="pk" d="{d}" fill="none" stroke="url(#voice)" stroke-width="5" stroke-linecap="round" pathLength="100" '
                  f'stroke-dasharray="30 200" stroke-dashoffset="30" style="animation-delay:{n(min(i, 2) * 0.55, 2)}s"/>')
    lines += f'<path d="{back}" fill="none" stroke="{c["red"]}" stroke-opacity=".75" stroke-width="2.5" stroke-dasharray="3 8" stroke-linecap="round"/>'
    css = ("@keyframes pk{0%{stroke-dashoffset:30;opacity:0}3%{opacity:1}17%{stroke-dashoffset:-100;opacity:1}19%,100%{stroke-dashoffset:-100;opacity:0}}"
           ".pk{opacity:0;animation:pk 3.6s linear infinite}")
    label = ("The way a line of chat takes. World of Warcraft with the Spoken Players addon speaks through 64-bit SAPI 5 into kafka_sapi.dll, "
             "the voice bridge written in Rust and signed on your PC. The bridge sends the line over a named pipe, 0.03 milliseconds a line in CI, "
             "to Koaxia TTS.exe, the TTS server in Rust. The server speaks with her voice, Qwen3-TTS on the graphics card, or with Piper on the "
             "processor. If the server is off or silent for 6 seconds, the bridge speaks with the Windows or Voicepack backup voice.")
    return card(width, height, label, gradient, css, lines + body, t)


MEMORY = [("Piper and the bridge", "on the processor", 0.0, "0 GB"),
          ("LuxTTS Turbo", "a 0.6 GB download", 0.5, "about 0.5 GB"),
          ("Qwen3-TTS 0.6B", "a 2.4 GB download", 2.2, "about 2.2 GB"),
          ("Qwen3-TTS 1.7B", "comes with the kit", 4.2, "about 4.2 GB")]


def memory(narrow: bool = False) -> str:
    """Graphics memory by voice model (the catalogue's figures, app/core/src/server/models.rs), on an 8 GB scale."""
    c, t = DARK, Type()

    def bar(x: float, y: float, w: float, h: float, i: int) -> str:
        return (f'<path class="fill" style="animation-delay:{n(i * 0.12, 2)}s" d="M{n(x)} {n(y)} h{n(w - 4)} a4 4 0 0 1 4 4 v{n(h - 8)} a4 4 0 0 1 -4 4 '
                f'h-{n(w - 4)} z" fill="{c["blue2"]}"/>')

    body = ""
    if narrow:
        width, height, x0, x1, row = NARROW, 650, 40, 760, 144
        for i, (name, what, gb, text) in enumerate(MEMORY):
            y = 30 + i * row
            body += t.draw("semi", name, 32, x0, y + 40, c["text"]) + t.draw("monom", text, 28, x1, y + 40, c["text"], anchor="end")
            body += t.draw("text", what, 28, x0, y + 78, c["muted"])
            body += f'<rect x="{x0}" y="{y + 96}" width="{x1 - x0}" height="22" rx="4" fill="{c["fill"]}" fill-opacity="{c["fill_a"] + 0.04}"/>'
            body += bar(x0, y + 96, max(6, (x1 - x0) * gb / 8), 22, i)
        body += t.draw("mono", "each bar is out of 8 GB", 28, x0, height - 22, c["faint"])
    else:
        width, height, x0, x1, top, row = WIDE, 410, 480, 1390, 82, 78
        for gb in (0, 2, 4, 6, 8):
            x = x0 + (x1 - x0) * gb / 8
            body += f'<path d="M{n(x)} {top - 14} V{top + row * 4 - 10}" stroke="{c["line"]}" stroke-opacity="{c["line_a"] * 0.8}" stroke-width="1.5"/>'
            body += t.draw("mono", f"{gb} GB", 24, x, top - 30, c["faint"], anchor="middle")
        for i, (name, what, gb, text) in enumerate(MEMORY):
            y = top + i * row + 26
            w = max(6, (x1 - x0) * gb / 8)
            body += t.draw("semi", name, 28, 28, y + 2, c["text"]) + t.draw("text", what, 24, 28, y + 34, c["muted"])
            body += bar(x0, y - 18, w, 36, i) + t.draw("monom", text, 24, x0 + w + 16, y + 9, c["text"])
    css = ("@keyframes fill{from{transform:scaleX(0)}to{transform:scaleX(1)}}"
           ".fill{transform-box:fill-box;transform-origin:left;animation:fill 1.1s cubic-bezier(.2,.7,.2,1) both}")
    label = ("Graphics memory by voice model. Piper and the bridge: none, they run on the processor. LuxTTS Turbo: about 0.5 GB. "
             "Qwen3-TTS 0.6B: about 2.2 GB. Qwen3-TTS 1.7B, which comes with the kit: about 4.2 GB.")
    return card(width, height, label, "", css, body, t)


def thread_rule() -> str:
    """The rule between sections: one of her threads, with its light."""
    d = "M8 20 C 300 4, 520 36, 800 20 S 1300 4, 1592 20"
    body = (f'<path d="{d}" fill="none" stroke="url(#ink)" stroke-width="2.5" stroke-linecap="round" opacity=".7"/>'
            f'<path class="run" d="{d}" fill="none" stroke="url(#ink)" stroke-width="5" stroke-linecap="round" pathLength="100" stroke-dasharray="7 93" stroke-dashoffset="7"/>')
    defs = ('<linearGradient id="ink" x1="0" x2="1" y1="0" y2="0"><stop offset="0" stop-color="#F0509F"/><stop offset=".55" stop-color="#A47CF3"/>'
            '<stop offset="1" stop-color="#3D9BEB"/></linearGradient>')
    css = "@keyframes run{to{stroke-dashoffset:-93}}.run{animation:run 7s linear infinite}"
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1600 40" width="1600" height="40" role="presentation" aria-hidden="true">'
            f'<style>{css}{REDUCED}</style><defs>{defs}</defs>{body}</svg>\n')


def tray_icons() -> dict[str, bytes]:
    """The icon by the clock in its three states, small: the app's own (install/assets/kafka_ring_*.png)."""
    out = {}
    for state, name in (("ready", "green"), ("piper", "amber"), ("offline", "red")):
        icon = Image.open(ASSETS / f"kafka_ring_{name}.png").convert("RGBA").resize((112, 112), Image.LANCZOS)
        buf = io.BytesIO()
        icon.save(buf, "WEBP", quality=90, method=6)
        out[f"tray-{state}.webp"] = buf.getvalue()
    return out


def two(make) -> dict[str, str]:
    """A diagram, wide and narrow."""
    name = make.__name__.replace("_picture", "")
    return {f"{name}.svg": make(), f"{name}-narrow.svg": make(True)}


PICTURES = {
    "hero": lambda args: {"hero.svg": hero(), "hero-narrow.svg": hero(phone=True)},
    "flow": lambda args: two(flow),
    "steps": lambda args: two(steps),
    "voices": lambda args: two(voices),
    "path": lambda args: two(path_picture),
    "memory": lambda args: two(memory),
    "thread": lambda args: {"thread.svg": thread_rule()},
    "tray": lambda args: tray_icons(),
    "tour": lambda args: {"tour.svg": tour(args.shots), "tour-narrow.svg": tour(args.shots, True)} if args.shots else {},
}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--only", nargs="*", help="draw only these: " + ", ".join(PICTURES))
    parser.add_argument("--shots", type=Path, help="a folder of tools/shot_app.js pictures (--scale 2); without it the tour is left as it is")
    args = parser.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    for name, make in PICTURES.items():
        if args.only and name not in args.only:
            continue
        for file, content in make(args).items():
            data = content.encode("utf-8") if isinstance(content, str) else content
            (OUT / file).write_bytes(data)
            print(f"{file}: {len(data) / 1024:.0f} KB")
    return 0


if __name__ == "__main__":
    sys.exit(main())
