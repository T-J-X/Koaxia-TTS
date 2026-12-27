import hashlib, io, json, stat, tempfile, unittest, zipfile
from pathlib import Path
import sys
from unittest.mock import patch
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from verify_beta_artifact import verify, VERSION, ZIP, ROOT, HELPER, CRITICAL

SHA = "46c7a0bd3849eaafc7b4d6590810b3f5998a27a2"
def checked(path, expected, commit, bad_run=False, bad_artifact=False, bad_repo=False):
    run={"id":1,"head_sha":SHA,"head_branch":"main","path":".github/workflows/kit.yml","event":"workflow_dispatch","status":"completed","conclusion":"success"}
    record={"workflow_run":{"id":1,"head_sha":SHA,"head_branch":"main"},"name":f"KafkaTTS_{VERSION}-dry-run","digest":"sha256:"+expected,"expired":False}
    repo={"id":123,"full_name":"T-J-X/Koaxia-TTS"}; run.update(repository=repo,head_repository=repo)
    record["workflow_run"].update(repository_id=123, head_repository_id=123)
    if bad_repo: record["workflow_run"]["repository_id"]=456
    if bad_run: run["head_sha"]="0"*40
    if bad_artifact: record["workflow_run"]["id"]=2
    # Tiny format fixtures do not contain the multi-GB reviewed public voice.
    with patch("verify_beta_artifact.require_candidate_voice"):
        return verify(path,expected,commit,run,record)
def sha(b): return hashlib.sha256(b).hexdigest()

def artifact(path, *, wrong_stamp=False, bare=False, small=False, corrupt=False, bad_joiner=False, python=False, missing_binary=False, reserved=False, conflict=False, symlink=False, altered_inventory=False, duplicate=False):
    data = io.BytesIO(); helper=b"fixture helper"; joiner=b"fixture joiner"
    payload={n:b"fixture" for n in CRITICAL-{"native-files.sha256","kit-manifest.txt"}}
    payload["kit-version.txt"]=(VERSION+"\n" if bare else VERSION+" ("+("0000000" if wrong_stamp else SHA[:7])+")\n").encode()
    payload["notices/Source.sha256"]=(sha(helper)+"  "+HELPER+"\n").encode()
    if python: payload["python.exe"]=b"x"
    if missing_binary: del payload["app/Koaxia TTS.exe"]
    if reserved: payload["app/NUL.txt"]=b"x"
    if conflict: payload["app"]=b"x"
    payload["native-files.sha256"]="".join(f"{sha(b)} {len(b)} {n}\n" for n,b in sorted(payload.items())).encode()
    payload["kit-manifest.txt"]="".join(f"{len(b)} {n}\n" for n,b in sorted(payload.items())).encode()
    if altered_inventory: payload["app/Koaxia TTS.exe"]=b"tamper!"
    with zipfile.ZipFile(data,"w") as z:
        for n,b in payload.items():
            info=zipfile.ZipInfo(ROOT+n); info.external_attr=((stat.S_IFLNK if symlink and n=="app/Koaxia TTS.exe" else stat.S_IFREG)|0o644)<<16
            z.writestr(info,b)
        if duplicate:
            info=zipfile.ZipInfo(ROOT+"APP/Koaxia TTS.exe"); info.external_attr=(stat.S_IFREG|0o644)<<16; z.writestr(info,b"duplicate")
    kit=data.getvalue(); name=ZIP+".001"
    files={ZIP:kit,name:kit,HELPER:helper,"Join-Kafka-kit.cmd":joiner}
    manifest={"version":VERSION,"zip":ZIP,"sha256":sha(kit),"size":len(kit),"parts":[{"name":name,"size":len(kit),"sha256":sha(kit)}]}
    with zipfile.ZipFile(path,"w") as z:
        for n,b in files.items():
            if n != ZIP: z.writestr(n,b+b"x" if ((corrupt and n==name) or (bad_joiner and n=="Join-Kafka-kit.cmd")) else b)
        z.writestr("kit.json",json.dumps(manifest))
        z.writestr("SHA256SUMS.txt","".join(sha(b)+"  "+n+"\n" for n,b in files.items()))
        z.writestr("release-notes.md","# Koaxia TTS Beta 0.1.1\n")
        if small: z.writestr("KafkaTTS_update.zip",b"bad")
    return sha(path.read_bytes())

class Tests(unittest.TestCase):
    def test_valid(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/"artifact.zip"; self.assertEqual(checked(p,artifact(p),SHA)["release_tag"],"beta-v0.1.1")
    def test_bare_stamp(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/"artifact.zip"; self.assertEqual(checked(p,artifact(p,bare=True),SHA)["commit"],SHA)
    def test_provenance(self):
        for flag in ("bad_run","bad_artifact","bad_repo"):
            with self.subTest(flag=flag), tempfile.TemporaryDirectory() as d:
                p=Path(d)/"artifact.zip"
                with self.assertRaises(ValueError): checked(p,artifact(p),SHA,**{flag:True})
    def test_reject(self):
        for flag in ("wrong_stamp","small","corrupt","bad_joiner","python","missing_binary","reserved","conflict","symlink","altered_inventory","duplicate"):
            with self.subTest(flag=flag), tempfile.TemporaryDirectory() as d:
                p=Path(d)/"artifact.zip"
                with self.assertRaises(ValueError): checked(p,artifact(p,**{flag:True}),SHA)
    def test_outer_digest(self):
        with tempfile.TemporaryDirectory() as d:
            p=Path(d)/"artifact.zip"; artifact(p)
            with self.assertRaises(ValueError): checked(p,"0"*64,SHA)
if __name__=="__main__": unittest.main()
