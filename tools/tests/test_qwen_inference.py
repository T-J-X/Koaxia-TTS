"""Pure metadata tests for the derived inference-only wheel; no downloads or model loads."""
import csv
import io
from pathlib import Path
import sys
import zipfile

import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import qwen_inference as qwen


def fake_wheel(path, newline=b"\n", bad=False):
    files = {"qwen_tts/__init__.py": b"test", "x.dist-info/METADATA": b"Name: qwen" + newline}
    rows = [(n, qwen.record_digest(data), str(len(data))) for n, data in files.items()]
    if bad:
        rows[0] = (rows[0][0], rows[0][1], "0")
    rows.append(("x.dist-info/RECORD", "", ""))
    buf = io.StringIO(newline="")
    csv.writer(buf, lineterminator="\n").writerows(rows)
    files["x.dist-info/RECORD"] = buf.getvalue().encode()
    with zipfile.ZipFile(path, "w") as archive:
        for name, data in files.items():
            archive.writestr(name, data)


class InferenceWheelTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp_path = Path(tmp.name)

    def test_canonicalization_normalizes_only_generated_metadata(self):
        tmp_path = self.tmp_path
        a, b, ca, cb = [tmp_path / n for n in ("a.whl", "b.whl", "a-out.whl", "b-out.whl")]
        fake_wheel(a, b"\r\n")
        fake_wheel(b)
        qwen.canonicalize(a, ca)
        qwen.canonicalize(b, cb)
        assert ca.read_bytes() == cb.read_bytes()
        with zipfile.ZipFile(ca) as archive:
            assert archive.read("qwen_tts/__init__.py") == b"test"
            assert archive.read("x.dist-info/METADATA") == b"Name: qwen\n"


    def test_canonicalization_refuses_invalid_record(self):
        tmp_path = self.tmp_path
        source, target = tmp_path / "bad.whl", tmp_path / "out.whl"
        fake_wheel(source, bad=True)
        with self.assertRaisesRegex(ValueError, "RECORD mismatch"):
            qwen.canonicalize(source, target)
        assert not target.exists()


    def test_qwen_receipt_not_generic_source_build_exemption(self):
        import kit
        assert qwen.PACKAGE not in kit.SDIST_BUILT
        assert qwen.patch_digest_ok()
        assert qwen.PACKAGE not in {kit.wheel_name_version(k)[0] for k in kit.wheel_sources(
            {"wheels/" + qwen.WHEEL_RECEIPT[0]: qwen.WHEEL_RECEIPT[1:]})}
