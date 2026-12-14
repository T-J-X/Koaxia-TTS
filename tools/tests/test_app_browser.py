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


def test_neither_page_shows_the_browser_menu():
    main = (APP / "ui" / "js" / "main.js").read_text(encoding="utf-8")
    tray = (APP / "ui" / "js" / "tray.js").read_text(encoding="utf-8")
    # The main window: prevented everywhere but in a text field.
    assert re.search(
        r"addEventListener\('contextmenu',\s*\(e\)\s*=>\s*\{\s*if \(!e\.target\.closest\('input, textarea'\)\) "
        r"e\.preventDefault\(\);",
        main,
    )
    # The tray menu: prevented everywhere.
    assert "addEventListener('contextmenu', (e) => e.preventDefault())" in tray
