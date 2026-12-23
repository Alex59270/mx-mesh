"""Tokens par modèle et par branche, lus dans les transcripts Claude Code de cette machine.

Usage : python scripts/bench/tokens.py [--branches]
Un enregistrement compte une fois (id du message + requestId). `isSidechain` = sous-agent.
Ne couvre ni les workers d'autres fournisseurs ni les autres machines.
"""
import collections
import glob
import json
import os
import sys

home = os.path.expanduser("~/.claude/projects")
by_model = collections.defaultdict(lambda: [0, 0, 0, 0, 0])
by_branch = collections.defaultdict(lambda: [0, 0, 0, 0, 0])
seen = set()
for f in glob.glob(os.path.join(home, "*Lattice-Mesh*", "**", "*.jsonl"), recursive=True):
    for line in open(f, encoding="utf-8", errors="ignore"):
        try:
            o = json.loads(line)
        except ValueError:
            continue
        m = o.get("message")
        if not isinstance(m, dict) or "usage" not in m:
            continue
        key = (m.get("id"), o.get("requestId"))
        if key[0] and key in seen:
            continue
        seen.add(key)
        u = m["usage"]
        row = [u.get("input_tokens", 0), u.get("output_tokens", 0),
               u.get("cache_read_input_tokens", 0), u.get("cache_creation_input_tokens", 0), 1]
        model = m.get("model", "?") + (" (sous-agent)" if o.get("isSidechain") else "")
        for tab, k in ((by_model, model), (by_branch, o.get("gitBranch") or "?")):
            for i, v in enumerate(row):
                tab[k][i] += v

def show(title, tab):
    print(f"\n{title} | appels | sortie | cache lu | cache écrit")
    for k, t in sorted(tab.items(), key=lambda x: -x[1][1]):
        print(f"{k[:48]:48} {t[4]:6} {t[1]/1e6:7.2f}M {t[2]/1e6:8.1f}M {t[3]/1e6:7.1f}M")

show("modèle", by_model)
if "--branches" in sys.argv:
    show("branche", by_branch)
