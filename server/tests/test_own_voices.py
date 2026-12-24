"""A voice the player trained, in "Koaxia voices" in their user folder (app/core/src/server/voices.rs): listed, picked
and kept by the real Rust supervisor, with the voice that hums. Which folder counts as one: the Rust tests there."""

import json
import shutil

from supervisors import make_voice, skip_unless_available, start, wait_for
from test_supervisor import speak

NAME = "Secret-e8-s312"


def ready(sup, backend):
    return wait_for(lambda: (lambda h: h if h and (h["state"], h.get("backend")) == ("ready", backend) else None)(sup.health()),
                    30, backend)


def test_a_voice_of_the_players_own_is_picked_and_stays_picked(tmp_path, monkeypatch):
    skip_unless_available("rust")
    home = tmp_path / "home"
    for name in ("HOME", "USERPROFILE"):
        monkeypatch.setenv(name, str(home))
    make_voice(home / "Koaxia voices" / NAME)
    (home / "Koaxia voices" / "Listen").mkdir()
    (home / "Koaxia voices" / NAME / "sovits-onnx.json").write_text("{}", encoding="ascii")
    (home / "Koaxia voices" / NAME / "hums").touch()  # to the exe's test build: whole, though it holds no model

    sup = start("rust", tmp_path / "first", monkeypatch)
    state = sup.state_dir
    try:
        ready(sup, "stub")
        rows = sup.get("/models")[1]["models"]
        assert [m["name"] for m in rows[3:]] == [NAME]
        mine = rows[3]
        assert (mine["installed"], mine["active"], mine["can_delete"]) == (True, False, False)
        status, answer = sup.post("/model", {"id": mine["id"]})
        assert (status, answer["action"]) == (200, "switched")
        health = ready(sup, "sovits-v2pro (stub)")
        assert health["model_id"] == mine["id"]
        assert speak(sup.port, "Who is this?")[:2] == (200, "qwen")
        assert sup.post("/model/delete", {"id": mine["id"]})[0] == 400
        assert (home / "Koaxia voices" / NAME / "sovits-onnx.json").is_file()
    finally:
        sup.stop()
    assert mine["id"] == json.loads((state / "active-model.json").read_text(encoding="utf-8"))["model_id"]

    # The next start, from the same choice. In a folder of its own: the test reads the port from the log's first line.
    later = tmp_path / "second" / "state"
    later.mkdir(parents=True)
    shutil.copy(state / "active-model.json", later)
    again = start("rust", tmp_path / "second", monkeypatch, worker=(), checkpoint=tmp_path)
    try:
        health = ready(again, "sovits-v2pro (stub)")
        assert health["model_id"] == mine["id"]
        told = json.dumps(health)
    finally:
        again.stop()
    # The name is the page's alone.
    files = {str(f): f.read_text(encoding="utf-8", errors="replace")
             for folder in (state, later) for f in folder.iterdir() if f.is_file()}
    assert "switched active model" in files[str(state / "server.log")]
    for where, text in {**files, "/health": told}.items():
        assert NAME.lower() not in text.lower(), where
