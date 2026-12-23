"""Every file and registry key that a run of the installer's checks looked for outside the places only administrators change."""
import collections, re, sys
from procmon_parser import ProcmonLogsReader

roots = ("c:\\windows", "c:\\program files", "c:\\program files (x86)", "c:\\programdata\\microsoft\\windows defender")
script = "whole_install_checks.ps1"

def fold(path):
    path = re.sub(r"\{?[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\}?", "<guid>", path)
    path = re.sub(r"[0-9a-f]{16,}", "<hex>", path)
    return re.sub(r"\d{3,}", "<n>", path)

with open(sys.argv[1], "rb") as f:
    log = ProcmonLogsReader(f, should_get_stacktrace=False, should_get_details=False)
    tree, names, events, total = set(), {}, collections.defaultdict(collections.Counter), 0
    for p in log.processes():
        names[p.pid] = (p.process_name, p.parent_pid, p.command_line)
    grown = True
    # the installer's and the uninstaller's own processes only, not those of the check that starts them
    ours = re.compile(r'\\(install|uninstall)\.ps1"', re.I)
    tree = {pid for pid, (n, pp, c) in names.items() if n.lower() == "powershell.exe" and ours.search(c or "")}
    print("started from:", sorted((names[p][2] or "")[:200] for p in tree))
    while grown:
        more = {pid for pid, (n, pp, c) in names.items() if pp in tree and pid not in tree}
        grown = bool(more)
        tree |= more
    print("processes in the tree:", collections.Counter(names[p][0].lower() for p in tree))
    skipped = 0
    for i in range(len(log)):
        total += 1
        try:
            e = log[i]
        except ValueError:   # an operation of a newer Windows that the reader does not know
            skipped += 1
            continue
        if e.process.pid not in tree:
            continue
        op, path = e.operation.name, (e.path or "").lower()
        if op not in ("CreateFile", "Load_Image", "RegOpenKey", "RegQueryValue", "RegCreateKey") or not path:
            continue
        if path.startswith(roots) or path.startswith(("hklm", "hkcr")):
            continue
        ok = "found" if e.result == 0 else f"{e.result:#010x}"
        events[(e.process.process_name.lower(), op)][(fold(path), ok)] += 1
print("events:", total, "not read:", skipped)
starts = collections.Counter()
for pid in tree:
    name, parent, command = names[pid]
    starts[(names.get(parent, ("?",))[0].lower(), name.lower(), fold((command or "").lower())[:230])] += 1
print("\n#### programs started")
for (parent, name, command), n in sorted(starts.items()):
    print(f"  {n:4} {parent} -> {name}: {command}")
for (name, op), counter in sorted(events.items()):
    print(f"\n#### {name} {op}: {len(counter)} different")
    # a folder of the check's own is named once for each of its first folders
    folded = collections.OrderedDict()
    for (path, ok), n in sorted(counter.items()):
        path = re.sub(r"^(c:\\modules\\az_[^\\]+|c:\\hostedtoolcache\\windows\\[^\\]+)\\.*", r"\1\\...", path)
        own = re.match(r"(d:\\kafka_whole(?:\\[^\\]+){0,2}|d:\\a\\[^\\]+\\[^\\]+(?:\\[^\\]+)?|d:\\kitpy(?:\\[^\\]+)?|c:\\programdata\\kafkatts-<guid>(?:\\[^\\]+)?|c:\\programdata\\kafkatts-[^\\]+(?:\\[^\\]+)?)", path)
        key = (own.group(1) + "\\..." if own else path, ok)
        folded[key] = folded.get(key, 0) + n
    for (path, ok), n in list(folded.items())[:4000]:
        print(f"  {n:6} {ok:10} {path}")
