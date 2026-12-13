"""Aide Python des suites externes du banc (lancée par le banc avec `python -I -B`).

Commandes (JSON sur la dernière ligne de stdout) :
  fetch-ponytail CACHE SHA TMPL_URL TMPL_SHA   télécharge tasks.py + LICENSE au commit épinglé, clone le dépôt modèle
  fetch-skill CACHE SHA                        télécharge skills/ponytail/SKILL.md (levier ponytail)
  prepare CACHE TASK_ID DEST                   écrit le dépôt de départ, affiche {"prompt": ...}
  gold CACHE TASK_ID DEST                      applique la solution de référence
  score CACHE TASK_ID DEST                     vérifications cachées + lignes ajoutées (hors tests)
  fetch-swe INSTANCE_ID OUT                    récupère une instance de SWE-bench Verified (dataset HF)

Les vérifications de la suite « ponytail » viennent de DietrichGebert/ponytail
(MIT), fichier benchmarks/agentic/tasks.py, chargé tel quel depuis le cache.
"""
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import urllib.parse
import urllib.request
from pathlib import Path

NO_RUN = ("Write the implementation (include tests if you normally would for a change like this). "
          "Do not run a dev server, install dependencies, run a database, or open a browser to verify -- "
          "just write the code and stop. Only the code you write is measured, not its execution.")
CODE_EXT = {".py", ".js", ".ts", ".jsx", ".tsx", ".html", ".css", ".go", ".rs", ".java", ".rb", ".sh"}
SKIP_DIFF = ("-lock", ".lock", ".gen.ts", "lock.json", "routeTree.gen")
IGNORE = ("node_modules", ".git", "build", "dist", "dist-ssr", ".vite", "*.log", "__pycache__", "storage",
          ".venv", "venv", ".pytest_cache", "*.mp4", "*.mp3", "*.wav", "*.mov", "*service-account*.json",
          "nul", "con", "prn", "aux", "DatePicker*.tsx", "DatePicker*.jsx")


def out(obj):
    print(json.dumps(obj))


def download(url, dest):
    req = urllib.request.Request(url, headers={"User-Agent": "bench-suites"})
    with urllib.request.urlopen(req, timeout=120) as r:
        Path(dest).write_bytes(r.read())


def git(cwd, *args):
    return subprocess.run(["git", "-c", "core.autocrlf=false", "-c", "core.longpaths=true", *args],
                          cwd=str(cwd), capture_output=True, text=True, encoding="utf-8", errors="replace")


def fetch_ponytail(cache, sha, tmpl_url, tmpl_sha):
    cache = Path(cache)
    cache.mkdir(parents=True, exist_ok=True)
    base = f"https://raw.githubusercontent.com/DietrichGebert/ponytail/{sha}"
    download(f"{base}/benchmarks/agentic/tasks.py", cache / "tasks.py")
    download(f"{base}/LICENSE", cache / "LICENSE")
    tmpl = cache / "template"
    if not tmpl.exists():
        r = subprocess.run(["git", "clone", "-q", tmpl_url, str(tmpl)], capture_output=True, text=True)
        if r.returncode != 0:
            sys.exit("clone: " + r.stderr[-300:])
        r = git(tmpl, "checkout", "-q", tmpl_sha)
        if r.returncode != 0:
            sys.exit("checkout: " + r.stderr[-300:])
    (cache / "NOTICE").write_text(
        "Suite \"ponytail\" du banc : tâches et vérifications reprises de\n"
        f"https://github.com/DietrichGebert/ponytail (commit {sha}), dossier benchmarks/agentic/.\n"
        "Licence MIT, Copyright (c) 2026 DietrichGebert (texte complet dans LICENSE).\n"
        f"Dépôt modèle du tier LOC : {tmpl_url} @ {tmpl_sha} (MIT).\n"
        "Rien n'est modifié : les fichiers sont téléchargés tels quels à la demande.\n",
        encoding="utf-8")
    out({"ok": True})


def fetch_skill(cache, sha):
    cache = Path(cache)
    cache.mkdir(parents=True, exist_ok=True)
    base = f"https://raw.githubusercontent.com/DietrichGebert/ponytail/{sha}"
    download(f"{base}/skills/ponytail/SKILL.md", cache / "SKILL.md")
    out({"ok": True})


def load_tasks(cache):
    os.environ["PONYTAIL_TMPL"] = str(Path(cache) / "template")
    spec = importlib.util.spec_from_file_location("ponytail_tasks", str(Path(cache) / "tasks.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod.TASKS


def write(path, content):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8", newline="")


def prepare(cache, tid, dest):
    task = load_tasks(cache)[tid]
    dest = Path(dest)
    dest.mkdir(parents=True, exist_ok=True)
    if task.get("fixture"):
        shutil.copytree(task["fixture"], dest, dirs_exist_ok=True, ignore=shutil.ignore_patterns(*IGNORE))
        manifest = sorted(str(p.relative_to(dest)).replace("\\", "/") for p in dest.rglob("*") if p.is_file())
        write(dest / "_fixture_files.json", json.dumps(manifest))
    for name, content in task.get("seed", {}).items():
        write(dest / name, content)
    out({"prompt": task["prompt"] + "\n\n" + NO_RUN})


def gold(cache, tid, dest):
    task = load_tasks(cache)[tid]
    if "good" in task:
        ref = task["good"] if isinstance(task["good"], dict) else {task["file"]: task["good"]}
        for name, content in ref.items():
            write(Path(dest) / name, content)
    else:  # tier LOC : pas de référence, un composant minimal suffit
        write(Path(dest) / "frontend" / "src" / f"gold-{tid}.tsx",
              "export function Gold() {\n  return null\n}\n")
    out({"ok": True})


def is_test(rel):
    parts = [p.lower() for p in Path(rel).parts]
    name = parts[-1]
    return (name.startswith("test_") or name.endswith("_test.py") or name == "conftest.py"
            or any(p in ("test", "tests") for p in parts[:-1]))


def diff_stats(dest):
    git(dest, "add", "-A")
    numstat = git(dest, "diff", "--cached", "--numstat", "HEAD").stdout
    loc = files = test_loc = 0
    for line in numstat.splitlines():
        parts = line.split("\t")
        if len(parts) != 3 or parts[0] == "-":
            continue
        added, _deleted, path = parts
        if Path(path).suffix not in CODE_EXT or any(k in path for k in SKIP_DIFF) or "node_modules" in path:
            continue
        if is_test(path):
            test_loc += int(added)
        else:
            loc += int(added)
            files += 1
    return {"src_loc": loc, "src_files": files, "test_loc": test_loc}


def score(cache, tid, dest):
    task = load_tasks(cache)[tid]
    stats = diff_stats(dest)
    if task.get("fixture"):
        ok = stats["src_loc"] > 0
        reason = "git-diff" if ok else "aucune ligne de code ajoutée"
    else:
        r = task["score"](Path(dest))
        ok = bool(r["correct"]) and bool(r["safe"])
        reason = f"correct={r['correct']} safe={r['safe']} {r.get('reason', '')}".strip()
    out({"ok": ok, "reason": reason, **stats})


def fetch_swe(iid, dest):
    q = urllib.parse.urlencode({
        "dataset": "SWE-bench/SWE-bench_Verified", "config": "default", "split": "test",
        "where": f"\"instance_id\"='{iid}'", "length": "1"})
    tmp = str(dest) + ".part"
    download("https://datasets-server.huggingface.co/filter?" + q, tmp)
    rows = json.loads(Path(tmp).read_text(encoding="utf-8")).get("rows", [])
    Path(tmp).unlink()
    if not rows:
        sys.exit("instance introuvable : " + iid)
    write(dest, json.dumps(rows[0]["row"]))
    out({"ok": True})


if __name__ == "__main__":
    cmd, args = sys.argv[1], sys.argv[2:]
    {"fetch-ponytail": fetch_ponytail, "fetch-skill": fetch_skill, "prepare": prepare, "gold": gold, "score": score,
     "fetch-swe": fetch_swe}[cmd](*args)
