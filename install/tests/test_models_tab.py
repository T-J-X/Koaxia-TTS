"""The Models tab speaks to the server the server's way, and the greeting says the saved name.

The first tests read helper-ui.ps1 as text (no Windows needed): every control the tab's code looks up is in the
XAML, every server route it calls exists in server/kafkatts/supervisor.py, every JSON field it reads is one the
server writes, and no call can hold the window's thread. The last tests run the tab's pure functions (fit badge,
button, hardware line, greeting) in PowerShell when `pwsh` is on the PATH, fed with real server output.
"""

import json
import os
import re
import shutil
import subprocess
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
HELPER = ROOT / "install" / "helper-ui.ps1"
SERVER = ROOT / "server" / "kafkatts"
X = "{http://schemas.microsoft.com/winfx/2006/xaml}"
WPF = "{http://schemas.microsoft.com/winfx/2006/xaml/presentation}"


def text():
    return HELPER.read_bytes().decode("ascii").replace("\r\n", "\n")


def xaml():
    found = re.findall(r"\$xamlRaw = @'\n(.*?)\n'@", text(), re.S)
    assert len(found) == 1
    return ET.fromstring(found[0].replace("__DISPLAY_FONT__", "Segoe UI").replace("__MONO_FONT__", "Consolas"))


def extras():
    """The Models tab's script block: from its header to the voice chat's."""
    t = text()
    start = t.index("# ---- Models tab extras")
    return t[start: t.index("# ---- Voice chat", start)]


def function_body(name):
    t = text()
    m = re.search(r"(?m)^function " + re.escape(name) + r"\b", t)
    assert m, f"function {name} is missing"
    return t[m.start(): t.index("\n}", m.end()) + 2]


def by_name(root):
    return {el.get(X + "Name"): el for el in root.iter() if el.get(X + "Name")}


def server_text():
    return "\n".join(p.read_text(encoding="utf-8") for p in sorted(SERVER.glob("*.py")))


# ---- The XAML -------------------------------------------------------------------------------------------

NEW_CONTROLS = {
    "Button": ["StabilitySteadyBtn", "StabilityBalancedBtn", "StabilityExpressiveBtn", "FreeVramBtn",
               "IdleOffBtn", "Idle5Btn", "Idle10Btn", "Idle30Btn", "HfSearchBtn", "HfCancelBtn"],
    "TextBlock": ["StabilityNowText", "StabilityHintText", "MemoryNoteText", "HfHardwareText", "HfStatusText", "HfProgText"],
    "TextBox": ["HfSearchBox"],
    "CheckBox": ["HfShowAllCheck"],
    "StackPanel": ["HfResultsList"],
    "Grid": ["HfProgRow"],
    "Border": ["HfProgFill", "HfProgTrack", "StabilityCard", "HfCard"],
}


def test_the_models_tab_has_its_new_controls():
    names = by_name(xaml())
    for tag, wanted in NEW_CONTROLS.items():
        for n in wanted:
            assert n in names, f"{n} is not in the XAML"
            assert names[n].tag == WPF + tag, f"{n} is a {names[n].tag}, expected {tag}"


def test_the_models_tab_scrolls_and_keeps_its_cards():
    panel = by_name(xaml())["PanelModels"]
    assert panel.tag == WPF + "ScrollViewer", "the tab is taller than the column, so it must scroll"
    inside = {el.get(X + "Name") for el in panel.iter()}
    for n in ["ModelCard0", "ModelCard1", "ModelCard2", "StabilityCard", "HfCard", "ModelsNoteText"]:
        assert n in inside


def test_every_new_button_is_wired():
    t = text()
    for n in NEW_CONTROLS["Button"]:
        assert re.search(r"\(Find-El '" + n + r"'\)\.Add_Click\(", t), f"{n} has no click handler"
    assert "(Find-El 'HfSearchBox').Add_KeyDown(" in t, "Enter in the search box should search"
    assert "(Find-El 'HfShowAllCheck').Add_Click(" in t


def test_rows_built_in_code_wear_kit_styles():
    # test_ui_design.py checks the XAML's buttons; the result rows are built in code, so their styles are checked here
    styles = set(re.findall(r"FindResource\('([A-Za-z]+)'\)", extras()))
    assert styles, "the result rows should take kit styles"
    keys = {el.get(X + "Key") for el in xaml().iter() if el.get(X + "Key")}
    assert styles <= keys, f"styles that do not exist: {sorted(styles - keys)}"
    sizes = {int(s) for s in re.findall(r"\.FontSize = (\d+)", extras())}
    assert sizes <= {10, 11, 12, 13, 15, 20, 26}


def test_the_reference_clip_is_named_where_models_are_chosen():
    panel = ET.tostring(by_name(xaml())["PanelModels"], encoding="unicode")
    assert "refs\\kafka_ref_clean.wav" in panel
    assert "refs\\kafka_ref_clean.wav" in extras()


def test_new_text_names_the_app_true_kafka_tts():
    panel = ET.tostring(by_name(xaml())["PanelModels"], encoding="unicode")
    for chunk in (panel, extras()):
        assert "Voice Studio" not in chunk, "the app is called True Kafka TTS"


# ---- The calls to the server ------------------------------------------------------------------------------

CALLS = [
    ("GET", "/hardware"), ("GET", "/voice-settings"), ("POST", "/voice-settings"), ("POST", "/unload"),
    ("GET", "/hf/search"), ("POST", "/hf/download"), ("GET", "/hf/status"), ("POST", "/hf/cancel"), ("POST", "/model"),
]


def calls_made():
    return re.findall(r"Start-StudioCall '[\w-]+' '(GET|POST)' (?:'([^'?]+)[^']*'|\$route)", extras())


@pytest.mark.parametrize("method,route", CALLS)
def test_the_tab_calls_each_route(method, route):
    made = set(calls_made())
    if route == "/hf/search":
        assert "$route = '/hf/search?" in extras()
        assert (method, "") in made
    else:
        assert (method, route) in made, f"{method} {route} is not called"


@pytest.mark.parametrize("method,route", CALLS)
def test_each_route_the_tab_calls_is_served(method, route):
    sup = (SERVER / "supervisor.py").read_text(encoding="utf-8")
    handler = sup[sup.index(f"def do_{method}"):]
    handler = handler[: handler.index("\n    def ", 10)]
    assert f'"{route}"' in handler, f"supervisor.py do_{method} does not serve {route}"


def test_every_json_field_the_tab_reads_is_written_by_the_server():
    fields = set(re.findall(r"Get-JsonProp \$[\w:]+ '(\w+)'", extras()))
    fields |= set(re.findall(r"Get-JsonProp \(Get-JsonProp \$\w+ '\w+'\) '(\w+)'", extras()))
    fields |= set(re.findall(r"Get-JsonProp \$\w+ '(\w+)'", function_body("Get-HfActiveId")))
    assert {"compat_level", "runtime_support", "gated", "local_id", "est_vram_gb", "weights_gb"} <= fields
    src = server_text()
    missing = sorted(f for f in fields if f'"{f}"' not in src)
    assert not missing, f"fields the server never writes: {missing}"


def test_the_stability_names_are_the_server_presets():
    backends = (SERVER / "backends.py").read_text(encoding="utf-8")
    order = re.search(r"CONSISTENCY_PRESET_ORDER[^=]*= \(([^)]*)\)", backends).group(1)
    server = re.findall(r'"(\w+)"', order)
    block = re.search(r"\$script:stabilityPresets = \[ordered\]@\{(.*?)\n\}", extras(), re.S).group(1)
    ui = re.findall(r"(?m)^\s*(\w+)\s*=\s*@\{ Name = '(\w+)'", block)
    assert [k for k, _ in ui] == server
    assert [n for _, n in ui] == ["Steady", "Balanced", "Expressive"]
    t = text()
    for preset in server:
        assert f"Set-VoiceStability '{preset}'" in t


def test_idle_unload_and_consistency_go_by_the_server_names():
    e = extras()
    assert "@{ idle_unload_minutes = $Minutes }" in e
    assert "@{ consistency = $Preset }" in e
    assert "@{ repo = $Repo }" in e
    assert "@{ id = $Id }" in e
    sup = (SERVER / "supervisor.py").read_text(encoding="utf-8")
    for key in ("idle_unload_minutes", "consistency", "repo", "id"):
        assert f'req.get("{key}")' in sup


def test_no_call_can_hold_the_window():
    e = extras()
    for blocking in ("GetResponse(", "Invoke-WebRequest", "Invoke-RestMethod", ".DownloadString(", ".UploadString("):
        assert blocking not in e, f"{blocking} would block the window's thread"
    timeouts = [int(s) for s in re.findall(r"Start-StudioCall '[\w-]+' '(?:GET|POST)' \S+ (?:\$null|@\{[^}]*\}) (\d+) \{", e)]
    assert len(timeouts) == len(re.findall(r"Start-StudioCall '", e)), "every call names its timeout"
    assert timeouts and max(timeouts) <= 30
    assert "DownloadStringTaskAsync" in e and "UploadStringTaskAsync" in e
    assert "$wc.Proxy = $null" in e, "a call to 127.0.0.1 must not wait for proxy discovery"


def test_the_models_panel_refresh_starts_the_extras():
    body = function_body("Update-ModelsPanel")
    assert "Update-StudioExtras $false" in body and "Update-StudioExtras $true" in body


# ---- The greeting and the saved name (ALPHA_TODO section 9) ------------------------------------------------

def test_the_greeting_uses_the_saved_name():
    t = text()
    # Startup: a name saved without admin rights (HKCU) wins over the installer's (HKLM)
    assert "$savedName = Get-RegValue $UserSettingsKey 'PlayerName'" in t
    assert t.index("Get-RegValue $UserSettingsKey 'PlayerName'") < t.index("Get-RegValue $SettingsKey 'PlayerName'")
    assert "$script:playerName = $PlayerName" in t
    assert "$script:playerName" in function_body("Format-GreetingLine")
    save = function_body("Save-PlayerName")
    assert "Get-CleanPlayerName" in save
    assert "Set-ItemProperty -Path $UserSettingsKey -Name 'PlayerName'" in save
    assert "$script:playerName = $val" in save
    assert "(Find-El 'GreetingText').Text = Format-GreetingLine" in save
    assert "(Find-El 'GreetingText').Text    = Format-GreetingLine $h" in function_body("Update-LiveStatus")


def test_play_greeting_saves_a_name_still_being_typed():
    t = text()
    line = re.search(r"\(Find-El 'PlayGreetingBtn'\)\.Add_Click\(\{(.*?)\}\)", t).group(1)
    assert line.index("Save-PlayerName") < line.index("Format-GreetingLine")
    assert "(Find-El 'PlayerEditBox').Add_LostFocus({ Save-PlayerName })" in t


# ---- The pure functions, run in PowerShell ------------------------------------------------------------------

PWSH = shutil.which("pwsh")
needs_pwsh = pytest.mark.skipif(PWSH is None, reason="pwsh is not installed")

FUNCTIONS = [
    "Get-JsonProp", "Format-EtaText", "Format-GreetingLine", "Get-CleanPlayerName", "Format-HardwareLine",
    "Get-StabilityName", "Format-IdleNote", "Test-HfUsable", "Get-HfFit", "Get-HfAction", "Format-HfMeta", "Format-HfNote",
]


def run_ps(body, data=None):
    """Loads FUNCTIONS (and the presets table) from helper-ui.ps1, sets $data from JSON, runs `body`."""
    prelude = r"""
$ErrorActionPreference = 'Stop'
$tokens = $null; $errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($env:KAFKA_HELPER, [ref]$tokens, [ref]$errors)
$want = $env:KAFKA_FUNCS -split ','
foreach ($f in $ast.FindAll({ $args[0] -is [System.Management.Automation.Language.FunctionDefinitionAst] }, $true)) {
    if ($want -contains $f.Name) { . ([scriptblock]::Create($f.Extent.Text)) }
}
$presets = $ast.Find({ $args[0] -is [System.Management.Automation.Language.AssignmentStatementAst] -and
    $args[0].Left.Extent.Text -eq '$script:stabilityPresets' }, $true)
. ([scriptblock]::Create($presets.Extent.Text))
$data = [Console]::In.ReadToEnd() | ConvertFrom-Json
"""
    env = dict(os.environ, KAFKA_HELPER=str(HELPER), KAFKA_FUNCS=",".join(FUNCTIONS))
    proc = subprocess.run([PWSH, "-NoProfile", "-NonInteractive", "-Command", prelude + body],
                          input=json.dumps(data), capture_output=True, text=True, timeout=120, env=env)
    assert proc.returncode == 0, proc.stderr
    return proc.stdout.strip()


@needs_pwsh
def test_greeting_says_the_saved_name_in_every_state():
    out = run_ps(r"""
$script:playerName = Get-CleanPlayerName ("  Tyr" + [char]0x2019 + "ael {skull} [Thunderfury]  ")
$lines = @(
    $script:playerName,
    (Format-GreetingLine $null),
    (Format-GreetingLine ([pscustomobject]@{ state = 'ready' })),
    (Format-GreetingLine ([pscustomobject]@{ state = 'loading'; loading_s = 10; last_load_s = 20 })),
    (Format-GreetingLine ([pscustomobject]@{ state = 'error'; error = 'crashed, starting it again in 90 s' })),
    (Get-CleanPlayerName '   '),
    (Get-CleanPlayerName ('A' * 40)).Length
)
$lines | ConvertTo-Json -Compress
""")
    name, offline, ready, loading, retry, empty, long_len = json.loads(out)
    assert name == "Tyr'ael"
    for line in (offline, ready, loading, retry):
        assert line.startswith("Hi Tyr'ael, ")
    assert "less than a minute" in loading
    assert "about 2 minutes" in retry
    assert empty == ""
    assert long_len == 24


def real_search_results(monkeypatch, hardware):
    """What GET /hf/search returns for a few Hugging Face entries, made by the server's own code."""
    sys.path.insert(0, str(ROOT / "server"))
    from kafkatts import models

    def sib(name, gb):
        return {"rfilename": name, "size": int(gb * 1024 ** 3)}

    payload = [
        {"id": "Qwen/Qwen3-TTS-12Hz-0.6B-Base", "tags": ["qwen3_tts", "text-to-speech", "license:apache-2.0"],
         "siblings": [sib("model.safetensors", 1.8)], "downloads": 9},
        {"id": "Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice", "tags": ["qwen3_tts", "license:apache-2.0"],
         "siblings": [sib("model.safetensors", 3.9)], "downloads": 8},
        {"id": "someone/huge-tts", "tags": ["qwen3_tts"], "siblings": [sib("model.safetensors", 60.0)], "downloads": 7},
        {"id": "someone/locked-tts", "tags": ["qwen3_tts"], "gated": "auto", "siblings": [], "downloads": 6},
        {"id": "YatharthS/LuxTTS", "tags": ["license:apache-2.0"], "siblings": [sib("model.pt", 0.45)], "downloads": 5},
    ]

    class Resp:
        def __enter__(self):
            return self

        def __exit__(self, *a):
            return False

        def read(self):
            return json.dumps(payload).encode()

    monkeypatch.setattr(models.urllib.request, "urlopen", lambda req, timeout=10: Resp())
    return models.search_hf_models("", hardware, installed_repos={"YatharthS/LuxTTS"}, active_repo="YatharthS/LuxTTS")


HARDWARE = {
    "gpu": {"name": "NVIDIA GeForce RTX 3070 Ti", "vram_total_gb": 8.0, "vram_free_gb": 6.0, "cuda_available": True,
            "driver": "1", "count": 1},
    "cpu": {"name": "Some CPU", "physical_cores": 8, "logical_threads": 16},
    "ram": {"total_gb": 32.0, "available_gb": 20.0},
    "disk_free_gb": 200.0,
}


@needs_pwsh
def test_result_rows_from_real_search_output(monkeypatch):
    results = real_search_results(monkeypatch, HARDWARE)
    out = run_ps(r"""
$rows = foreach ($r in @($data)) {
    $fit = Get-HfFit $r
    $act = Get-HfAction $r 'luxtts'
    [pscustomobject]@{ repo = $r.repo; fit = $fit.Text; act = $act.Text; enabled = $act.Enabled; kind = $act.Kind
        usable = (Test-HfUsable $r); meta = (Format-HfMeta $r); note = (Format-HfNote $r) }
}
ConvertTo-Json -InputObject @($rows) -Compress
""", results)
    rows = {r["repo"]: r for r in json.loads(out)}
    base = rows["Qwen/Qwen3-TTS-12Hz-0.6B-Base"]
    assert (base["fit"], base["act"], base["kind"], base["usable"]) == ("Runs great", "DOWNLOAD", "download", True)
    assert "GB on disk" in base["meta"] and "GB VRAM" in base["meta"] and "apache-2.0" in base["meta"]
    assert "refs\\kafka_ref_clean.wav" in base["note"]
    custom = rows["Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice"]
    assert custom["usable"] is False and custom["note"].startswith("Download only")
    huge = rows["someone/huge-tts"]
    assert (huge["fit"], huge["act"], huge["enabled"]) == ("Too big", "TOO BIG", False)
    locked = rows["someone/locked-tts"]
    assert (locked["fit"], locked["act"], locked["enabled"]) == ("Needs login", "LOGIN NEEDED", False)
    assert "Hugging Face login" in locked["note"]
    lux = rows["YatharthS/LuxTTS"]
    assert (lux["act"], lux["enabled"], lux["usable"]) == ("ACTIVE", False, True)


@needs_pwsh
def test_installed_usable_model_says_use():
    row = {"repo": "Qwen/Qwen3-TTS-12Hz-0.6B-Base", "runtime_support": "native_qwen", "compat_level": "fits",
           "gated": False, "installed": True, "downloading": False, "download_pct": 100, "local_id": "qwen-0.6b",
           "tags": [], "weights_gb": None, "est_vram_gb": None, "author": "Qwen"}
    out = run_ps(r"""
$a = Get-HfAction $data 'qwen-1.7b'
$d = $data.PSObject.Copy(); $d.installed = $false; $d.downloading = $true; $d.download_pct = 42
$b = Get-HfAction $d 'qwen-1.7b'
@($a.Text, $a.Kind, $b.Text, $b.Enabled, (Format-HfMeta $data)) | ConvertTo-Json -Compress
""", row)
    use, kind, pct, enabled, meta = json.loads(out)
    assert (use, kind, pct, enabled) == ("USE", "use", "42%", False)
    assert "size unknown" in meta and "license not listed" in meta


@needs_pwsh
def test_hardware_line_and_settings_words():
    out = run_ps(r"""
@(
    (Format-HardwareLine $data),
    (Format-HardwareLine $null),
    (Format-HardwareLine ([pscustomobject]@{ gpu = [pscustomobject]@{ name = 'None / Unknown'; vram_total_gb = 0; cuda_available = $false } })),
    (Get-StabilityName 'deterministic'), (Get-StabilityName 'consistent'), (Get-StabilityName 'EXPRESSIVE'), (Get-StabilityName 'odd'),
    (Format-IdleNote 0), (Format-IdleNote 10), (Format-IdleNote 2.5)
) | ConvertTo-Json -Compress
""", HARDWARE)
    hw, offline, nogpu, steady, balanced, expressive, odd, never, ten, frac = json.loads(out)
    assert hw.startswith("This PC: RTX 3070 Ti 8 GB VRAM")
    assert "CPU 16 threads" in hw and "32 GB RAM" in hw and "200 GB free disk" in hw
    assert "start the server" in offline
    assert "No GPU found" in nogpu
    assert (steady, balanced, expressive, odd) == ("Steady", "Balanced", "Expressive", "")
    assert (never, ten, frac) == ("Stays loaded", "Unloads after 10 idle min", "Unloads after 2.5 idle min")
