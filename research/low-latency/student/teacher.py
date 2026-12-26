"""Build only. Collect synthetic 16 kHz speech, phone labels and pitch from Debian Flite 2.2."""

import ctypes as c
import hashlib
from pathlib import Path
from typing import NamedTuple

import numpy as np


# Pin the actual shared libraries used for the experiment. The structures below
# depend on Flite's C ABI. Refuse a different build before using any pointer.
LIBRARIES = {
    "flite": "490ffd91ee67acbe4279a6b736dafdacba7a88211985960282e27c0d2d7c6eaf",
    "flite_cmulex": "0bbf45f1cdc8f045ea04723494e6f870fe695f9926e75a4c8c2c9916e3970bb8",
    "flite_usenglish": "bd46f4507c4cfd14a470ea4775778518af55d7ce9a688c77606607c3414b0357",
    "flite_cmu_us_slt": "bc025b00db2d651a244f66e85d80a234284921e8d141d96e3189d75839a7980a",
}

P, S, I, F = c.c_void_p, c.c_char_p, c.c_int, c.c_float


class Segment(NamedTuple):
    phone: str
    end: float
    word_id: int
    stress: bool
    spelling: bytes


class Wave(c.Structure):
    _fields_ = [("type", S), ("rate", I), ("size", I), ("channels", I), ("pcm", c.POINTER(c.c_short))]


class Track(c.Structure):
    _fields_ = [("type", S), ("size", I), ("channels", I), ("times", c.POINTER(F)),
                ("frames", c.POINTER(c.POINTER(F)))]


def bind(lib, name, result, *args):
    fn = getattr(lib, name)
    fn.restype, fn.argtypes = result, args
    return fn


class Teacher:
    def __init__(self):
        paths = {name: Path(f"/usr/lib/x86_64-linux-gnu/lib{name}.so.1") for name in LIBRARIES}
        for name, path in paths.items():
            if hashlib.sha256(path.read_bytes()).hexdigest() != LIBRARIES[name]:
                raise ValueError(f"Expected Debian libflite1 2.2-7 (amd64), different build of {name}")
        self.libs = {name: c.CDLL(str(path)) for name, path in paths.items()}
        lib = self.libs["flite"]
        bind(lib, "flite_init", I)()
        self.voice = bind(self.libs["flite_cmu_us_slt"], "register_cmu_us_slt", P, S)(None)
        self.lex = bind(self.libs["flite_cmulex"], "cmu_lex_init", P)()
        if not self.voice or not self.lex:
            raise ValueError("Cannot load the synthetic teacher")
        self.synth = bind(lib, "flite_synth_text", P, S, P)
        self.delete = bind(lib, "delete_utterance", None, P)
        self.wave = bind(lib, "utt_wave", c.POINTER(Wave), P)
        self.relation = bind(lib, "utt_relation", P, P, S)
        self.head = bind(lib, "relation_head", P, P)
        self.next_item = bind(lib, "item_next", P, P)
        self.word_item = bind(lib, "flite_path_to_item", P, P, S)
        self.feature = bind(lib, "flite_ffeature_string", S, P, S)
        self.number = bind(lib, "flite_ffeature_float", F, P, S)
        self.feat_val = bind(lib, "feat_val", P, P, S)
        self.track = bind(lib, "val_track", c.POINTER(Track), P)
        self.lookup = bind(lib, "lex_lookup", P, P, S, S)
        self.car = bind(lib, "val_car", P, P)
        self.cdr = bind(lib, "val_cdr", P, P)
        self.as_str = bind(lib, "val_string", S, P)
        self.drop = bind(lib, "delete_val", None, P)
        # Flite uses libc rand for noise in the synthetic excitation.
        bind(c.CDLL(None), "srand", None, c.c_uint)(1234)

    def say(self, text):
        """Copy public synthetic targets while the Flite utterance still owns the data."""
        utt = self.synth(text.encode("ascii"), self.voice)
        if not utt:
            raise ValueError("Teacher could not generate an utterance")
        try:
            wave = self.wave(utt).contents
            # The first member of cst_utterance is a cst_features pointer.
            params = self.feat_val(c.cast(utt, c.POINTER(P))[0], b"param_track")
            if not params or wave.rate != 16000 or wave.channels != 1 or not 0 < wave.size < 16000 * 60:
                raise ValueError("Unexpected teacher output")
            track = self.track(params).contents
            if track.size != wave.size // 80 + 1 or track.channels < 1 or abs(track.times[1] - .005) > 1e-5:
                raise ValueError("Unexpected teacher pitch grid")
            pcm = np.ctypeslib.as_array(wave.pcm, shape=(wave.size,)).copy()
            f0 = np.array([track.frames[i][0] for i in range(track.size)])
            labels = []
            # Identity is local to this utterance. Keep only dense integers
            # after deleting it. Adjacent words can have the same spelling.
            word_ids = {None: 0}
            item = self.head(self.relation(utt, b"Segment"))
            while item:
                phone = self.feature(item, b"name").decode("ascii")
                end = self.number(item, b"end")
                item_id = self.word_item(item, b"R:SylStructure.parent.parent")
                if item_id is None and phone != "pau":
                    raise ValueError("Missing word identity for a speech segment")
                word = word_ids.setdefault(item_id, len(word_ids))
                spelling = self.feature(item, b"R:SylStructure.parent.parent.name")
                stress = self.feature(item, b"R:SylStructure.parent.stress") == b"1"
                labels.append(Segment(phone, end, word, stress, spelling))
                item = self.next_item(item)
            return labels, pcm, f0
        finally:
            self.delete(utt)

    def pronounce(self, word):
        vals = self.lookup(self.lex, word.encode("ascii"), None)
        try:
            rest, phones = vals, []
            while rest:
                phones.append(self.as_str(self.car(rest)).decode("ascii"))
                rest = self.cdr(rest)
            return phones
        finally:
            self.drop(vals)
