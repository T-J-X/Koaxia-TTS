"""The three WPF screens share one look, and this keeps it that way (reads the XAML as text; no Windows needed).

helper-ui.ps1, installer-ui.ps1 and download-ui.ps1 each carry their XAML in a here-string. Windows
PowerShell 5.1 only finds a broken name or style when the window opens, so the checks that can be made
from the text are made here: the shared kit is the same in all three, every style and name the XAML
uses exists, text sizes come from one scale, and every button wears a kit style.
"""

import math
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

import pytest

INSTALL = Path(__file__).resolve().parents[1]
SCREENS = ["helper-ui.ps1", "installer-ui.ps1", "download-ui.ps1"]
X = "{http://schemas.microsoft.com/winfx/2006/xaml}"
WPF = "{http://schemas.microsoft.com/winfx/2006/xaml/presentation}"

# 14 and 30: the Koaxia details and display heading (docs/REDESIGN.md section 3, measured on the installer renders)
FONT_SCALE = {10, 11, 12, 13, 14, 15, 20, 26, 30}
# Styles the kit replaced: a screen that still names one was only half moved over.
RETIRED = [
    "LuminousPrimaryPill", "GlassPillBtn", "GlowBluePurplePill", "StopGlassPill", "PromptChip",
    "WinCtrlBtn", "WinCloseBtn", "GlassInputBox", "CapsuleInput", "DarkScrollThumb", "ScrollTrackBtn",
]
# Glow is for the few things that are alive (Kafka's rings, the progress node, the TJX mark), not for boxes.
MAX_COLOURED_GLOWS = 8
TEMPLATES = {WPF + "ControlTemplate", WPF + "DataTemplate"}


def script(name):
    # A Windows checkout may turn LF into CRLF; the checks below read the text either way
    return (INSTALL / name).read_bytes().decode("ascii").replace("\r\n", "\n")


def xaml_of(name):
    found = re.findall(r"\$xamlRaw = @'\n(.*?)\n'@", script(name), re.S)
    assert len(found) == 1, f"{name}: expected one $xamlRaw here-string"
    return found[0].replace("__DISPLAY_FONT__", "Segoe UI").replace("__MONO_FONT__", "Consolas")


def tree_of(name):
    return ET.fromstring(xaml_of(name))


def kit_of(name):
    found = re.findall(r"<!-- KIT:BEGIN.*?<!-- KIT:END -->", xaml_of(name), re.S)
    assert len(found) == 1, f"{name}: expected one KIT:BEGIN ... KIT:END block"
    return found[0]


def names_outside_templates(root):
    """x:Name values a script can reach with FindName: those inside a template are another scope."""
    out = []

    def walk(el):
        if el.tag in TEMPLATES:
            return
        if el.get(X + "Name"):
            out.append(el.get(X + "Name"))
        for child in el:
            walk(child)

    walk(root)
    return out


def test_the_kit_is_the_same_in_all_three_screens():
    kits = {name: kit_of(name) for name in SCREENS}
    assert len(kits[SCREENS[0]]) > 5000
    for name in SCREENS[1:]:
        assert kits[name] == kits[SCREENS[0]], f"{name}: its kit differs from {SCREENS[0]}'s"


def test_the_koaxia_look_is_the_same_in_the_installer_and_the_downloader():
    """The installer and the downloader share the Koaxia styles (KX:BEGIN ... KX:END, outside the kit)."""
    blocks = {name: re.findall(r"    <!-- KX:BEGIN.*?<!-- KX:END -->", xaml_of(name), re.S) for name in SCREENS[1:]}
    for name, found in blocks.items():
        assert len(found) == 1, f"{name}: expected one KX:BEGIN ... KX:END block"
    assert blocks["download-ui.ps1"] == blocks["installer-ui.ps1"], "download-ui.ps1: its Koaxia block differs from the installer's"


@pytest.mark.parametrize("name", SCREENS)
def test_script_is_ascii_with_unix_newlines(name):
    raw = (INSTALL / name).read_bytes()
    assert max(raw) < 128, f"{name}: a byte above 127 (Windows PowerShell 5.1 reads it as ANSI)"
    if sys.platform != "win32":
        # Git may convert line endings on a Windows checkout, so the committed LF is checked on the other runs
        assert b"\r" not in raw, f"{name}: a carriage return"


@pytest.mark.parametrize("name", SCREENS)
def test_xaml_is_well_formed(name):
    assert tree_of(name).tag == WPF + "Window"


@pytest.mark.parametrize("name", SCREENS)
def test_every_static_resource_is_defined_before_it_is_used(name):
    text = xaml_of(name)
    defined_at = {}
    for m in re.finditer(r'x:Key="([^"]+)"', text):
        defined_at.setdefault(m.group(1), m.start())
    late = sorted({
        m.group(1) for m in re.finditer(r"\{StaticResource ([A-Za-z0-9_]+)\}", text)
        if m.group(1) not in defined_at or defined_at[m.group(1)] > m.start()
    })
    assert not late, f"{name}: StaticResource used before (or without) its definition: {late}"


@pytest.mark.parametrize("name", SCREENS)
def test_names_are_unique_and_the_script_only_looks_up_names_that_exist(name):
    names = names_outside_templates(tree_of(name))
    twice = sorted({n for n in names if names.count(n) > 1})
    assert not twice, f"{name}: x:Name used more than once: {twice}"
    wanted = set(re.findall(r"Find-El\s+['\"]([A-Za-z_][A-Za-z0-9_]*)['\"]", script(name)))
    missing = sorted(wanted - set(names))
    assert not missing, f"{name}: Find-El names that are not in the XAML: {missing}"


@pytest.mark.parametrize("name", SCREENS)
def test_template_triggers_and_storyboards_point_at_parts_of_their_own_template(name):
    bad = []
    for template in tree_of(name).iter():
        if template.tag not in TEMPLATES:
            continue
        parts = {el.get(X + "Name") for el in template.iter() if el.get(X + "Name")}
        for el in template.iter():
            for attr in ("TargetName", "Storyboard.TargetName", "SourceName"):
                target = el.get(attr)
                if target and target not in parts:
                    bad.append(f"{attr}={target}")
    assert not bad, f"{name}: a template names a part it does not have: {sorted(set(bad))}"


@pytest.mark.parametrize("name", SCREENS)
def test_text_sizes_come_from_the_scale(name):
    text = xaml_of(name)
    sizes = re.findall(r'\bFontSize="([0-9.]+)"', text) + re.findall(r'Property="FontSize" Value="([0-9.]+)"', text)
    off = sorted({s for s in sizes if float(s) not in FONT_SCALE}, key=float)
    assert not off, f"{name}: font sizes off the scale {sorted(FONT_SCALE)}: {off}"


@pytest.mark.parametrize("name", SCREENS)
def test_no_retired_style_is_left(name):
    text = script(name)
    left = [key for key in RETIRED if re.search(r"(?<![A-Za-z0-9_])" + key + r"(?![A-Za-z0-9_])", text)]
    assert not left, f"{name}: retired styles still named: {left}"


@pytest.mark.parametrize("name", SCREENS)
def test_every_button_wears_a_style_that_exists(name):
    root = tree_of(name)
    keys = {el.get(X + "Key") for el in root.iter() if el.get(X + "Key")}
    bare = []
    for button in root.iter(WPF + "Button"):
        style = re.fullmatch(r"\{StaticResource ([A-Za-z0-9_]+)\}", button.get("Style", ""))
        if not style or style.group(1) not in keys:
            bare.append(button.get(X + "Name") or button.get("Content") or "?")
    assert not bare, f"{name}: buttons without a style from this window's resources: {bare}"


@pytest.mark.parametrize("name", SCREENS)
def test_glow_is_rare(name):
    glows = [
        el for el in tree_of(name).iter(WPF + "DropShadowEffect")
        if el.get("ShadowDepth") == "0" and not re.fullmatch(r"#(?:FF)?0[0-9A-Fa-f]{5}", el.get("Color", ""))
    ]
    assert len(glows) <= MAX_COLOURED_GLOWS, f"{name}: {len(glows)} coloured glows (at most {MAX_COLOURED_GLOWS})"


# ---- Kafka in 3D (the HERO block) -----------------------------------------------------------------------

ASSETS = INSTALL / "assets"


def hero_of(name):
    found = re.findall(r"^# HERO:BEGIN.*?^# HERO:END$", script(name), re.S | re.M)
    assert len(found) == 1, f"{name}: expected one '# HERO:BEGIN' ... '# HERO:END' block"
    return found[0]


def hero_specs():
    """id -> {Art, Focus, Rings[, Spot]} from the block's $script:HeroSpec table."""
    table = re.search(r"\$script:HeroSpec = @\{\n(.*?)\n\}", hero_of(SCREENS[0]), re.S)
    assert table, "HeroSpec table not found"
    specs = {}
    for line in table.group(1).splitlines():
        row = re.match(r"\s*'(\w+)'\s*=\s*@\{(.*)\}\s*$", line)
        assert row, f"HeroSpec line not understood: {line!r}"
        fields = dict(re.findall(r"(\w+)\s*=\s*'([^']*)'", row.group(2)))
        assert {"Art", "Focus", "Rings"} <= set(fields) <= {"Art", "Focus", "Rings", "Spot"}, f"{row.group(1)}: fields {sorted(fields)}"
        specs[row.group(1)] = fields
    return specs


def test_the_hero_block_is_the_same_in_all_three_screens():
    blocks = {name: hero_of(name) for name in SCREENS}
    assert len(blocks[SCREENS[0]]) > 5000
    for name in SCREENS[1:]:
        assert blocks[name] == blocks[SCREENS[0]], f"{name}: its HERO block differs from {SCREENS[0]}'s"


@pytest.mark.parametrize("name", SCREENS)
def test_each_screen_shows_a_hero_the_block_knows(name):
    shown = re.findall(r"Show-Hero '(\w+)'", script(name))
    shown += re.findall(r"'(\w+)'", (re.search(r"\$script:tabHero = @\(([^)]*)\)", script(name)) or [None, ""])[1])
    assert shown, f"{name}: never calls Show-Hero"
    unknown = sorted(set(shown) - set(hero_specs()))
    assert not unknown, f"{name}: shows heroes the HeroSpec table lacks: {unknown}"
    assert "HeroStage" in names_outside_templates(tree_of(name)), f"{name}: no HeroStage in the XAML"


def test_alternate_scenes_belong_to_a_screen_and_stay_out_of_the_screenshots():
    """'<id>_alt1', ... are other scenes for screen <id>: a window picks one per launch, only among the ones whose
    art is on disk, and the screenshot runs always show the main scene."""
    specs = hero_specs()
    for key in specs:
        alt = re.match(r"(\w+?)_alt\d+$", key)
        if alt:
            assert alt.group(1) in specs, f"{key}: no main scene '{alt.group(1)}'"
    block = hero_of(SCREENS[0])
    pick = re.search(r"^function Get-HeroPick.*?^}$", block, re.S | re.M)
    assert pick, "Get-HeroPick not found"
    assert "KAFKA_UI_SHOT" in pick.group(0) and "Test-Path" in pick.group(0) and "heroPick[$Id] = $pick" in pick.group(0)
    assert "KAFKA_UI_HERO" in pick.group(0), "a screenshot run cannot ask for an alternate scene (KAFKA_UI_HERO)"
    assert "$pick = Get-HeroPick $Id" in block and "Set-HeroSlot $new $pick" in block


def test_every_alternate_scene_has_its_own_screenshot():
    """The screenshot runs show the main scenes, so each alternate gets a shot of its own (Hero = '<id>_altN' sets
    KAFKA_UI_HERO) that must come up in 3D: an alternate that fails to load in the window then fails CI too."""
    checks = (INSTALL / "tests" / "ui_checks.ps1").read_bytes().decode("ascii").replace("\r\n", "\n")
    assert "$env:KAFKA_UI_HERO = " in checks, "ui_checks.ps1 never sets KAFKA_UI_HERO for a shot"
    for key in hero_specs():
        alt = re.match(r"(\w+?)_alt\d+$", key)
        if not alt:
            continue
        shot = re.search(r"@\{[^}]*Hero = '" + re.escape(key) + r"';[^}]*\}", checks)
        assert shot, f"ui_checks.ps1 has no shot with Hero = '{key}'"
        want = f"Expect = 'ui-info: hero {alt.group(1)} 3d ({key})'"
        assert want in shot.group(0), f"{key}: its shot should say {want}"


def test_every_3d_expectation_has_its_cut_out():
    """ui_checks.ps1 expects 'hero X 3d' on the Windows screens job: X shows layered only with its _clean.jpg and
    _mask.png beside the art (Set-HeroSlot shows it 'flat' otherwise), so expect it only once both are in."""
    checks = (INSTALL / "tests" / "ui_checks.ps1").read_bytes().decode("ascii").replace("\r\n", "\n")
    expected = re.findall(r"ui-info: hero (\w+) 3d", checks) + re.findall(r"ui-info: hero \w+ 3d \((\w+)\)", checks)
    assert expected, "ui_checks.ps1 expects no hero in 3d"
    specs = hero_specs()
    for hero in expected:
        assert hero in specs, f"ui_checks.ps1 expects hero {hero}, which HeroSpec lacks"
        for part in ("_clean.jpg", "_mask.png"):
            f = specs[hero]["Art"].replace(".jpg", part)
            assert (ASSETS / f).is_file(), f"ui_checks.ps1 expects {hero} in 3d, but assets/{f} is missing"


@pytest.mark.parametrize("hero", sorted(hero_specs()))
def test_hero_files_line_up(hero):
    from PIL import Image

    spec = hero_specs()[hero]
    art = ASSETS / spec["Art"]
    assert art.is_file(), f"{hero}: {spec['Art']} is missing"
    clean = ASSETS / spec["Art"].replace(".jpg", "_clean.jpg")
    mask = ASSETS / spec["Art"].replace(".jpg", "_mask.png")
    rings = [r for r in spec["Rings"].split(";") if r.strip()]
    if rings:
        assert clean.is_file() and mask.is_file(), f"{hero}: threads need {clean.name} and {mask.name}"
    assert clean.is_file() == mask.is_file(), f"{hero}: has one of {clean.name} / {mask.name} without the other"
    with Image.open(art) as a:
        size = a.size
    if clean.is_file():
        with Image.open(clean) as c, Image.open(mask) as m:
            assert c.size == size, f"{clean.name} is {c.size}, the art is {size}"
            assert m.size == size, f"{mask.name} is {m.size}, the art is {size}"
            # WPF's OpacityMask reads alpha only: a grey mask without alpha would show the whole picture
            assert m.mode in ("LA", "RGBA"), f"{mask.name}: mode {m.mode}, needs an alpha channel"
            alpha = m.getchannel("A")
            low, high = alpha.getextrema()
            assert low == 0 and high == 255, f"{mask.name}: alpha {low}..{high}, expected a cut-out"
            covered = sum(n for v, n in enumerate(alpha.histogram()) if v >= 128) / (size[0] * size[1])
            assert 0.08 < covered < 0.6, f"{mask.name}: Kafka covers {covered:.0%} of the frame"
    focus = [float(v) for v in spec["Focus"].split(",")]
    assert len(focus) == 2 and all(0 <= v <= 1 for v in focus), f"{hero}: focus {spec['Focus']}"
    for ring in rings:
        v = [float(n) for n in ring.replace(",", " ").split()]
        assert len(v) == 9, f"{hero}: ring '{ring}' needs 9 numbers"
        cx, cy, rx, ry, roll, period, direction, frac, width = v
        assert 0 < cx < size[0] and 0 < cy < size[1], f"{hero}: ring centre off the picture"
        assert rx > 0 and ry > 0 and period >= 4, f"{hero}: ring '{ring}' too small or too fast"
        assert direction in (1, -1) and 0 < frac < 1 and 0 < width <= 12, f"{hero}: ring '{ring}'"


@pytest.mark.parametrize("hero", sorted(h for h, s in hero_specs().items() if "Spot" in s))
def test_a_heartbeat_spot_sits_on_her_and_its_light_arrives_at_it(hero):
    """Spot = 'x y r; x1,y1 x2,y2 ...': the glowing point must be on her (inside her cut-out, which is what moves
    with the front layer), and the light that runs along the path must end at the point it beats on."""
    from PIL import Image

    spec = hero_specs()[hero]
    parts = [p for p in spec["Spot"].split(";") if p.strip()]
    x, y, r = [float(n) for n in parts[0].replace(",", " ").split()]
    assert 6 <= r <= 60, f"{hero}: spot radius {r}"
    with Image.open(ASSETS / spec["Art"].replace(".jpg", "_mask.png")) as m:
        alpha = m.getchannel("A")
        assert 0 < x < alpha.size[0] and 0 < y < alpha.size[1], f"{hero}: spot off the picture"
        assert alpha.getpixel((int(x), int(y))) >= 128, f"{hero}: spot ({x:.0f}, {y:.0f}) is not on her"
        if len(parts) > 1:
            v = [float(n) for n in parts[1].replace(",", " ").split()]
            assert len(v) >= 4 and len(v) % 2 == 0, f"{hero}: spot path needs x,y pairs"
            pts = list(zip(v[0::2], v[1::2]))
            assert all(0 <= px < alpha.size[0] and 0 <= py < alpha.size[1] for px, py in pts), f"{hero}: path off the picture"
            on = sum(alpha.getpixel((int(px), int(py))) >= 128 for px, py in pts) / len(pts)
            assert on >= 0.8, f"{hero}: only {on:.0%} of the spot's path is on her"
            ex, ey = pts[-1]
            assert math.hypot(ex - x, ey - y) <= 1.5 * r, f"{hero}: the path ends {math.hypot(ex - x, ey - y):.0f} px from the spot"


def test_the_heartbeat_clocks_stop_with_the_threads():
    """The spot's clocks live in the slot's Beats list: Stop-HeroClocks must remove them (a running clock outlives
    the picture), and her voice sets their speed in Set-HeroLook."""
    block = hero_of(SCREENS[0])
    stop = re.search(r"^function Stop-HeroClocks.*?^}$", block, re.S | re.M).group(0)
    assert "$Slot.Beats" in stop and "$Slot.Beats.Clear()" in stop
    look = re.search(r"^function Set-HeroLook.*?^}$", block, re.S | re.M).group(0)
    assert "$Slot.Beats" in look
    assert "if ($layered -and $spec.Spot) { Add-HeroSpot $Slot $spec.Spot $Motion }" in block


def ring_points(ring, half, steps=96):
    """Points along one half of a ring as the stage draws it (art pixels): 'far' runs behind her, 'near' in front."""
    cx, cy, rx, ry, roll = [float(n) for n in ring.replace(",", " ").split()][:5]
    r = math.radians(roll)
    points = []
    for i in range(steps):
        t = math.pi * (i + 0.5) / steps + (math.pi if half == "far" else 0.0)
        dx, dy = rx * math.cos(t), ry * math.sin(t)
        points.append((cx + dx * math.cos(r) - dy * math.sin(r), cy + dx * math.sin(r) + dy * math.cos(r)))
    return points


@pytest.mark.parametrize("hero", sorted(hero_specs()))
def test_the_threads_really_go_round_her(hero):
    """A thread's far half is drawn under Kafka: some of it must show beside her, both ends included, or the
    light would vanish for half of every lap. Its near half must cross her, or it would not look wrapped round."""
    from PIL import Image

    spec = hero_specs()[hero]
    mask = ASSETS / spec["Art"].replace(".jpg", "_mask.png")
    if not mask.is_file():
        pytest.skip(f"{hero} has no cut-out")
    with Image.open(mask) as m:
        alpha = m.getchannel("A")
        W, H = alpha.size

        def her(x, y):
            return 0 <= x < W and 0 <= y < H and alpha.getpixel((int(x), int(y))) >= 128

        for ring in [r for r in spec["Rings"].split(";") if r.strip()]:
            far = ring_points(ring, "far")
            near = ring_points(ring, "near")
            shown = sum(not her(x, y) for x, y in far) / len(far)
            assert shown >= 0.3, f"{hero}: only {shown:.0%} of ring '{ring.strip()}' shows behind her"
            assert not her(*far[0]) or not her(*far[-1]), f"{hero}: both ends of ring '{ring.strip()}' are inside her"
            crossing = sum(her(x, y) for x, y in near) / len(near)
            assert crossing >= 0.2, f"{hero}: ring '{ring.strip()}' crosses her for only {crossing:.0%} of its near half"


def test_every_scene_has_threads_of_its_own():
    """The threads are fitted to each pose, not one layout copied across scenes: no two scenes share a thread."""
    seen = {}
    for hero, spec in hero_specs().items():
        for ring in [" ".join(r.split()) for r in spec["Rings"].split(";") if r.strip()]:
            assert ring not in seen, f"{hero} and {seen.get(ring)} share the thread '{ring}'"
            seen[ring] = hero


@pytest.mark.parametrize("hero", sorted(hero_specs()))
def test_the_clean_plate_is_the_art_round_her(hero):
    """The stage shows clean * (1 - alpha) + art * alpha, so a still frame equals the art only if the painted-out
    plate is the untouched art wherever she is not solid."""
    from PIL import Image, ImageChops

    spec = hero_specs()[hero]
    art = ASSETS / spec["Art"]
    clean = ASSETS / spec["Art"].replace(".jpg", "_clean.jpg")
    mask = ASSETS / spec["Art"].replace(".jpg", "_mask.png")
    if not mask.is_file():
        pytest.skip(f"{hero} has no cut-out")
    with Image.open(art) as a, Image.open(clean) as c, Image.open(mask) as m:
        diff = ImageChops.difference(a.convert("L"), c.convert("L"))
        outside = m.getchannel("A").point(lambda v: 255 if v < 250 else 0)
        stat = diff.histogram(mask=outside)
        count = sum(stat)
        mean = sum(v * n for v, n in enumerate(stat)) / max(1, count)
        assert mean < 3.0, f"{clean.name}: differs from the art by {mean:.1f} on average where she is not solid"


@pytest.mark.parametrize("name", SCREENS)
def test_the_glass_blurs_a_live_copy_of_the_stage(name):
    """The frosted lens is filled from the stage itself (a VisualBrush), so it can never drift from it."""
    assert "HeroLens" in names_outside_templates(tree_of(name)), f"{name}: no HeroLens in the XAML"
    assert "HeroBlurImage" not in script(name), f"{name}: still has the old fixed blur pictures"
    assert "VisualBrush" in hero_of(name)


def test_the_downloader_fetches_its_hero_files():
    """get-kafka.ps1 downloads download-ui.ps1 and its pictures from main before the kit exists."""
    get = (INSTALL.parent / "get-kafka.ps1").read_text(encoding="ascii")
    art = hero_specs()["download"]["Art"]
    wanted = [art]
    if (ASSETS / art.replace(".jpg", "_mask.png")).is_file():
        wanted += [art.replace(".jpg", "_clean.jpg"), art.replace(".jpg", "_mask.png")]
    for file in wanted:
        assert f"/assets/{file}\"" in get, f"get-kafka.ps1 does not fetch {file} for the downloader"


def hero_look():
    """name -> (at rest, when loud) from the block's Get-HeroLook: 'Name = base + gain * $Voice'."""
    body = re.search(r"function Get-HeroLook\(\[double\]\$Voice\) \{.*?return @\{\n(.*?)\n    \}", hero_of(SCREENS[0]), re.S)
    assert body, "Get-HeroLook not found"
    look = {}
    for name, base, gain in re.findall(r"^\s*(\w+)\s*=\s*([\d.]+)\s*\+\s*([\d.]+)\s*\*\s*\$Voice", body.group(1), re.M):
        look[name] = (float(base), float(base) + float(gain))
    assert set(look) >= {"Threads", "Glow", "Swell", "Speed"}, f"Get-HeroLook sets {sorted(look)}"
    return look


def test_the_threads_are_calm_at_rest_and_follow_her_voice():
    """At rest the threads are dim and slow; her voice makes every part of them rise. They open out only a
    little when she is loud, so they still pass behind her and back over her (the ring test above)."""
    look = hero_look()
    for name, (rest, loud) in look.items():
        assert loud > rest, f"{name}: does not rise with her voice ({rest} -> {loud})"
    assert look["Threads"][0] <= 0.6 and look["Glow"][0] <= 0.4, "the threads are not calm at rest"
    assert look["Speed"][0] < 0.7 <= 1.0 <= look["Speed"][1], "the light should run slower than listed at rest, faster when she speaks"
    assert look["Swell"] == (1.0, look["Swell"][1]) and look["Swell"][1] <= 1.08, "the rings should only open out a little"
    helper = script("helper-ui.ps1")
    assert "$voiceLevel = Get-SpeechLevel $isSpeaking" in helper and "Set-HeroVoice $voiceLevel" in helper, \
        "Voice Studio's timer no longer feeds her voice to the threads"
    tick = helper[helper.index("$animTimer.Add_Tick({"):]
    assert "Add-Type" not in tick[:tick.index("\n})")], "nothing may be compiled in the timer tick (it would freeze the window)"
    assert "[PowerShell]::Create()" in helper and ".BeginInvoke()" in helper, "the speech meter should be built off the window's thread"
    for name in SCREENS:
        assert "Set-HeroEnergy" not in script(name) and "heroEnergy" not in script(name), f"{name}: still uses the old energy call"


def hero_depths():
    """layer -> how far it moves with the mouse (and how much more it grows as the camera drifts in)."""
    table = re.search(r"\$script:HeroDepth = @\((.*)\)\n", hero_of(SCREENS[0]))
    assert table, "HeroDepth not found"
    return {name: float(depth) for name, depth in re.findall(r"@\('(\w+)', ([\d.]+)\)", table.group(1))}


def test_the_scene_has_depth():
    """Her shadow lies between the backdrop and her, her rim light moves exactly with her (so it never slides off
    her outline), near layers move and grow more than far ones, and the rim light rises with her voice."""
    depth = hero_depths()
    assert depth["Plate"] < depth["Shade"] < depth["Fig"], f"her shadow should sit between the backdrop and her: {depth}"
    for name in ("Aura", "Back", "Front"):
        assert depth[name] == depth["Fig"], f"{name} must move with her"
    assert depth["Near"] > depth["Fig"] > depth["Dust"] > depth["Plate"]
    block = hero_of(SCREENS[0])
    layers = re.search(r"foreach \(\$layerName in ((?:'\w+',? ?)+)\) \{\n        if \(\$layerName -eq 'Plate'", block)
    assert layers, "the slot's layer list was not found"
    order = re.findall(r"'(\w+)'", layers.group(1))
    assert order.index("Plate") < order.index("Shade") < order.index("Aura") < order.index("Fig") < order.index("Front"), order
    drift = block[block.index("function Start-HeroDrift"):block.index("function Stop-HeroDrift")]
    assert "0.002 * $depth[1]" in drift and "27 $true" in drift, "each layer should grow by its depth on the camera's beat"
    glow = block[block.index("function New-HeroGlow"):block.index("function New-HeroSlot")]
    assert "BlurEffect" in glow and "BitmapCache" in glow, "the shadow and rim light are blurred once and kept"
    look = hero_look()
    assert "Aura" in look and look["Aura"][0] <= 0.5 < look["Aura"][1] <= 0.85, f"rim light: {look.get('Aura')}"


def test_the_speech_meter_keeps_windows_own_return_codes():
    """Every COM method in the meter is [PreserveSig]: without it .NET reads the method's return code as an extra
    out value and every call lands one slot off."""
    code = re.search(r"\$script:SpeechMeterCode = @'\n(.*?)\n'@", script("helper-ui.ps1"), re.S)
    assert code, "the speech meter code is not in helper-ui.ps1"
    for iface in re.findall(r"\[ComImport[^\]]*InterfaceIsIUnknown\)\]\s*interface (\w+)\s*\{(.*?)\}", code.group(1), re.S):
        methods = [line.strip() for line in iface[1].splitlines() if "(" in line]
        assert methods, f"{iface[0]}: no methods"
        for m in methods:
            assert m.startswith("[PreserveSig] int "), f"{iface[0]}: {m}"


def test_ci_shows_her_speaking():
    checks = script("tests/ui_checks.ps1")
    assert "'-PreviewVoice', '0.9'" in checks and "'ui-info: speech meter ready'" in checks


# ---- One sheen (in the KIT block) ------------------------------------------------------------------------

SHEEN_KEYS = ["KSheenFrom", "KSheenTo", "KSheenLight", "KSheenClear", "KSheenPass", "KSheenEvery", "KSheenLayer"]


def raw_kit_of(name):
    found = re.findall(r"    <!-- KIT:BEGIN.*?<!-- KIT:END -->", script(name), re.S)
    assert len(found) == 1, f"{name}: expected one KIT:BEGIN ... KIT:END block"
    return found[0]


def kit_tree():
    return ET.fromstring(f'<kit xmlns="{WPF[1:-1]}" xmlns:x="{X[1:-1]}">{raw_kit_of(SCREENS[0])}</kit>')


def outside_kit(name):
    """The whole script with its KIT block cut out: what a screen says for itself."""
    return script(name).replace(raw_kit_of(name), "")


def test_the_kit_holds_the_one_sheen():
    """Angle, strength and speed are named once in the kit, and every sheen in it (the primary button's hover pass
    and the screen-wide layer) is drawn and timed from those names, never from numbers of its own."""
    kit = raw_kit_of(SCREENS[0])
    for key in SHEEN_KEYS:
        assert kit.count(f'x:Key="{key}"') == 1, f"the kit should define {key} once"
    tree = kit_tree()
    parts = [el for el in tree.iter() if el.get(X + "Name") == "sheen"]
    assert len(parts) >= 2, "the primary button and the screen layer should both draw the kit's sheen"
    drawn = set()
    for part in parts:
        brush = part.find(f"{WPF}Border.Background/{WPF}LinearGradientBrush")
        assert brush is not None, "a sheen part without its band"
        assert brush.get("StartPoint") == "{StaticResource KSheenFrom}" and brush.get("EndPoint") == "{StaticResource KSheenTo}", \
            "a sheen at an angle of its own"
        colours = [stop.get("Color") for stop in brush.iter(WPF + "GradientStop")]
        assert colours == ["{StaticResource KSheenClear}", "{StaticResource KSheenLight}", "{StaticResource KSheenClear}"], \
            f"a sheen of its own strength: {colours}"
        drawn.add((brush.get("StartPoint"), brush.get("EndPoint"),
                   tuple((stop.get("Color"), stop.get("Offset")) for stop in brush.iter(WPF + "GradientStop"))))
    assert len(drawn) == 1, "the sheen bands differ"
    runs = [a for a in tree.iter(WPF + "DoubleAnimation") if "GradientStop" in a.get("Storyboard.TargetProperty", "")]
    assert len(runs) >= 6, "both sheens should move their band"
    for run in runs:
        assert run.get("Storyboard.TargetName") == "sheen", "only the sheen part may move a gradient"
        assert run.get("Duration") == "{StaticResource KSheenPass}", f"a sheen at a speed of its own: {run.get('Duration')}"


def test_endless_storyboards_in_the_kit_stop_when_their_element_is_not_visible():
    """A screen stops the screen-wide sheen by collapsing its layer, so every endless storyboard in the kit must
    start on IsVisible and be stopped when it goes."""
    tree = kit_tree()
    parent = {child: el for el in tree.iter() for child in el}
    endless = [sb for sb in tree.iter(WPF + "Storyboard") if sb.get("RepeatBehavior") == "Forever"]
    assert endless, "the screen-wide sheen should repeat"
    for sb in endless:
        begin = parent[sb]
        enter = parent[begin]
        trigger = parent[enter]
        assert begin.tag == WPF + "BeginStoryboard" and begin.get("Name"), "an endless storyboard needs a named BeginStoryboard"
        assert enter.tag == WPF + "Trigger.EnterActions" and trigger.get("Property") == "IsVisible" and trigger.get("Value") == "True", \
            "an endless storyboard should start when its element becomes visible"
        stops = [s.get("BeginStoryboardName") for s in trigger.iter(WPF + "StopStoryboard")]
        assert begin.get("Name") in stops, "an endless storyboard should stop when its element is hidden"


@pytest.mark.parametrize("name", SCREENS)
def test_no_screen_tunes_its_own_sheen(name):
    """Outside the kit a screen only places the kit's layer: no sheen values, no moving gradients, no light beam
    of its own (the old timer-driven beam, TrackY, is gone)."""
    own = outside_kit(name)
    assert set(re.findall(r"KSheen\w*", own)) == {"KSheenLayer"}, f"{name}: names sheen values outside the kit"
    assert own.count("{StaticResource KSheenLayer}") == 1, f"{name}: should place the kit's sheen layer once"
    assert re.search(r'<ContentControl x:Name="SheenLayer" Style="\{StaticResource KSheenLayer\}" Visibility="Collapsed"/>', own), \
        f"{name}: should place the kit's sheen layer once, collapsed until the HERO block shows it"
    for marker in ("GradientStop.Offset", "GradientStops)[", "GradientStop]::OffsetProperty", "TrackY"):
        assert marker not in own, f"{name}: moves a light of its own ({marker})"
    own_xaml = xaml_of(name).replace(raw_kit_of(name), "")
    assert "RepeatBehavior" not in own_xaml, f"{name}: an endless storyboard outside the kit"


# ---- Nothing moves while nobody can see the window --------------------------------------------------------

# Timers that keep running while the window is hidden or minimised, and why. Every other DispatcherTimer must be
# handed to Add-HeroTimer (stopped by Suspend-Hero, started again by Resume-Hero).
TIMERS_THAT_KEEP_RUNNING = {
    ("helper-ui.ps1", "pollTimer"): "health poll (3.5 s): keeps the server status and the taskbar / tray icon current while hidden",
    ("helper-ui.ps1", "updatePoll"): "runs only while an update check downloads, and stops itself",
    ("helper-ui.ps1", "updateTimer"): "one update check every 30 minutes",
    ("helper-ui.ps1", "shotTimer"): "screenshot runs only (KAFKA_UI_SHOT), fires once",
    ("helper-ui.ps1", "studioCallPoll"): "reads the Models tab's server calls (250 ms) only while one is in flight, and "
                                         "stops itself: a model download goes on while the app is in the tray",
    ("helper-ui.ps1", "appEventTimer"): "the app's show and exit events (400 ms, two zero-wait checks): a hidden app must "
                                        "still open when started again, and close when the installer asks",
    ("installer-ui.ps1", "pollTimer"): "follows the running install, which goes on while the window is minimised",
    ("installer-ui.ps1", "shotTimer"): "screenshot runs only (KAFKA_UI_SHOT), fires once",
    ("download-ui.ps1", "pollTimer"): "follows the download and closes the window when the script that owns it is gone",
    ("download-ui.ps1", "shotTimer"): "screenshot runs only (KAFKA_UI_SHOT), fires once",
}


def function_body(text, fname):
    body = re.search(r"^function " + re.escape(fname) + r"\b.*?^}$", text, re.S | re.M)
    assert body, f"{fname} not found"
    return body.group(0)


@pytest.mark.parametrize("name", SCREENS)
def test_every_timer_stops_while_nobody_can_see_the_window(name):
    text = script(name)
    created = re.findall(r"\$(?:script:)?(\w+)\s*=\s*New-Object\s+(?:System\.)?Windows\.Threading\.DispatcherTimer\b", text)
    assert len(created) == text.count("DispatcherTimer"), f"{name}: a timer made some other way than New-Object"
    assert len(set(created)) == len(created), f"{name}: two timers in one variable: {created}"
    suspend = function_body(hero_of(name), "Suspend-Hero")
    for var in created:
        if (name, var) in TIMERS_THAT_KEEP_RUNNING:
            continue
        if var == "heroTimer":
            assert "$script:heroTimer.Stop()" in suspend
            continue
        assert re.search(r"^Add-HeroTimer \$" + var + r"$", text, re.M), \
            f"{name}: ${var} is not stopped while the window is hidden (hand it to Add-HeroTimer, or list it as kept running)"
        assert not re.search(r"(?<![\w:])\$" + var + r"\.Start\(\)", text.replace(hero_of(name), "")), \
            f"{name}: ${var} is started outside Add-HeroTimer / Resume-Hero"
    stale = [var for (screen, var) in TIMERS_THAT_KEEP_RUNNING if screen == name and var not in created]
    assert not stale, f"{name}: kept-running list names timers that no longer exist: {stale}"


@pytest.mark.parametrize("name", SCREENS)
def test_endless_animations_stop_while_nobody_can_see_the_window(name):
    """Outside the HERO block an endless animation (the portrait rings) goes through Add-HeroSpin, which takes it
    off in Suspend-Hero; inside the block every moving part of the hero is cleared there too."""
    own = outside_kit(name).replace(hero_of(name), "")
    for m in re.finditer(r"RepeatBehavior", own):
        start = own.rfind("\nfunction ", 0, m.start())
        assert start >= 0, f"{name}: an endless animation outside a function"
        body = own[start:own.index("\n}\n", m.start())]
        assert "Add-HeroSpin" in body and ".BeginAnimation(" not in body, \
            f"{name}: an endless animation that keeps running while hidden (begin it with Add-HeroSpin)"
    block = hero_of(name)
    suspend = function_body(block, "Suspend-Hero")
    resume = function_body(block, "Resume-Hero")
    for needed in ("$script:heroTimers", "$showTimer.Stop()", "$script:heroSpins", "BeginAnimation($spin[1], $null)",
                   "Update-HeroSheen", "Stop-HeroClocks $slot", "Stop-HeroDrift $slot", "'Dust', 'Back', 'Front', 'Near'"):
        assert needed in suspend, f"Suspend-Hero no longer does: {needed}"
    for needed in ("$showTimer.Start()", "BeginAnimation($spin[1], $spin[2])", "Update-HeroSheen", "Set-HeroSlot $script:heroTop (Get-HeroPick $script:heroShown) $true"):
        assert needed in resume, f"Resume-Hero no longer does: {needed}"
    sheen = function_body(block, "Update-HeroSheen")
    assert "Find-El 'SheenLayer'" in sheen and "$script:heroAwake -and $script:heroMotion" in sheen


def test_the_window_is_watched_whether_or_not_the_hero_moves():
    """The hooks that suspend and resume are made once, for every window (with Windows' animations off the hero is
    still, but the logo glitch and the rings would run on), and 'seen' means shown and not minimised."""
    block = hero_of(SCREENS[0])
    watch = function_body(block, "Watch-HeroWindow")
    assert "$window.Add_StateChanged({ Update-HeroAwake })" in watch and "$window.Add_IsVisibleChanged({ Update-HeroAwake })" in watch
    assert "Add_StateChanged" not in function_body(block, "Start-HeroParallax"), "the hooks should not depend on the hero moving"
    assert "Watch-HeroWindow" in function_body(block, "Show-Hero")
    assert "Watch-HeroWindow" in function_body(block, "Add-HeroTimer") and "Watch-HeroWindow" in function_body(block, "Add-HeroSpin")
    awake = function_body(block, "Update-HeroAwake")
    assert "$window.IsVisible" in awake and "Minimized" in awake
