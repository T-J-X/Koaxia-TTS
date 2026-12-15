"""The app's windows are an app, not a browser (C8): WebView2's browser keys (Ctrl+R reloads the page, Ctrl+P,
Ctrl+F, ...) are off in both windows, and neither page shows the browser's context menu (Back, Reload, Save as,
Print), except that a text field in the main window keeps Cut, Copy and Paste. The WPF app had none of these.
"""

import json
import re
from pathlib import Path

APP = Path(__file__).resolve().parents[2] / "app"


def test_the_main_window_has_no_browser_keys():
    config = json.loads((APP / "shell" / "tauri.conf.json").read_text(encoding="utf-8"))
    main = next(w for w in config["app"]["windows"] if w["label"] == "main")
    assert main.get("browserAcceleratorKeys") is False


def test_the_tray_menu_window_has_no_browser_keys():
    tray = (APP / "shell" / "src" / "tray.rs").read_text(encoding="utf-8")
    builder = tray[tray.index("fn make_menu_window"):]
    builder = builder[: builder.index(".build()")]
    assert ".browser_accelerator_keys(false)" in builder


def _input_types():
    """Every <input> the main window has, by its type: the markup and the tabs' make('input', {...})."""
    ui = APP / "ui"
    types = set()
    for path in [ui / "index.html", *sorted((ui / "js").rglob("*.js"))]:
        text = path.read_text(encoding="utf-8")
        for m in re.finditer(r"<input\b[^>]*>", text):
            t = re.search(r'type="([^"]+)"', m.group(0))
            types.add(t.group(1) if t else "text")
        for m in re.finditer(r"make\('input',\s*\{(.*?)\}\)", text, re.S):
            t = re.search(r"type:\s*'([^']+)'", m.group(1))
            types.add(t.group(1) if t else "text")
    return types


def test_the_main_window_keeps_the_menu_only_in_text_fields():
    main = (APP / "ui" / "js" / "main.js").read_text(encoding="utf-8")
    fields = re.search(r"const TEXT_FIELDS = '([^']+)';", main).group(1)
    kept = {"textarea"} | set(re.findall(r'input\[type="([^"]+)"\]', fields))
    if "input:not([type])" in fields:
        kept.add("text")
    types = _input_types()
    if re.search(r"(^|,)\s*input\s*(,|$)", fields):   # a bare "input" keeps every input's menu, checkboxes too
        kept |= types
    assert {"text", "search", "checkbox"} <= types, types   # the name, composer and search fields; "show all"
    text_like = {"text", "search", "email", "url", "tel", "password", "number"}
    assert types & text_like <= kept, "a text field would lose its Cut, Copy and Paste menu"
    assert not (kept - text_like - {"textarea"}), "a checkbox or button would show the browser menu"
    # The listener prevents the menu unless the target is inside one of those fields.
    listener = main[main.index("addEventListener('contextmenu'"):]
    listener = listener[: listener.index("});")]
    assert "e.target instanceof Element && e.target.closest(TEXT_FIELDS)" in listener
    assert "e.preventDefault()" in listener


def test_the_tray_menu_shows_no_browser_menu():
    tray = (APP / "ui" / "js" / "tray.js").read_text(encoding="utf-8")
    assert "addEventListener('contextmenu', (e) => e.preventDefault())" in tray
