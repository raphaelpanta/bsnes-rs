#!/usr/bin/env python3
"""Generate THIRD-PARTY-LICENSES.md.

Lists every third-party crate that is linked into the bsnes-rs executable for
aarch64-apple-darwin, with its licence expression and the licence, copyright and notice files
found in the crate (including those of the native libraries and fonts some crates bundle).

    scripts/third-party-licenses.py            rewrite THIRD-PARTY-LICENSES.md
    scripts/third-party-licenses.py --check    exit 1 if the committed file is out of date
    scripts/third-party-licenses.py --offline  never touch the network (cargo --offline)

It reads `cargo metadata`, so the dependencies must be in the local cargo registry (they are
after any build). Only the Python standard library is used.
"""

import argparse
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD-PARTY-LICENSES.md"
TARGET = "aarch64-apple-darwin"
ROOT_PACKAGE = "bsnes"

# Files that hold licence terms, copyright statements or attribution notices.
NAME_RE = re.compile(r"(^|[-_.])(licen[sc]es?|copying|copyright|notice|unlicense|patents)([-_.]|$)", re.I)
SKIP_SUFFIXES = {".rs", ".py", ".c", ".h", ".cpp", ".hpp", ".json", ".toml", ".yml", ".yaml", ".png", ".svg", ".cfg"}
# Fonts ship their licences under other names.
EXTRA_NAMES = {"ofl.txt", "ufl.txt", "hack-regular.txt"}
SKIP_DIRS = {".git", "target", "node_modules"}
MAX_BYTES = 200_000


def cargo_metadata(offline):
    cmd = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET]
    if offline:
        cmd.append("--offline")
    out = subprocess.run(cmd, cwd=ROOT, check=True, capture_output=True, text=True).stdout
    return json.loads(out)


def linked_packages(meta):
    """Packages reachable from the frontend through normal dependencies. Build scripts'
    dependencies and procedural macros run at build time only and are not linked in."""
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    members = set(meta["workspace_members"])
    root = next(i for i in members if packages[i]["name"] == ROOT_PACKAGE)

    def is_proc_macro(pkg):
        return any("proc-macro" in t["kind"] for t in pkg["targets"])

    seen, stack = {root}, [root]
    while stack:
        for dep in nodes[stack.pop()]["deps"]:
            if not any(k["kind"] is None for k in dep["dep_kinds"]):
                continue
            pid = dep["pkg"]
            if pid in seen or is_proc_macro(packages[pid]):
                continue
            seen.add(pid)
            stack.append(pid)
    third_party = [packages[i] for i in seen if i not in members]
    return sorted(third_party, key=lambda p: (p["name"].lower(), p["version"]))


def licence_files(pkg):
    base = Path(pkg["manifest_path"]).parent
    found = []
    stack = [base]
    while stack:
        d = stack.pop()
        try:
            entries = sorted(d.iterdir())
        except OSError:
            continue
        for e in entries:
            if e.is_dir():
                if e.name not in SKIP_DIRS and not e.is_symlink():
                    stack.append(e)
            elif e.is_file() and (NAME_RE.search(e.name) or e.name.lower() in EXTRA_NAMES or d.name.lower() == "licenses"):
                if e.suffix.lower() in SKIP_SUFFIXES or e.stat().st_size > MAX_BYTES:
                    continue
                try:
                    with e.open("rb") as fh:
                        if fh.read(2) == b"#!":  # a licence-checking script, not a licence
                            continue
                except OSError:
                    continue
                found.append(e)
    return base, sorted(found, key=lambda p: str(p.relative_to(base)).lower())


MIT_TEXT = """MIT License

Copyright (c) the authors of the crate, as listed above

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""


def apache_text_number(texts):
    """Number of a collected text that is the unmodified Apache License 2.0, if any."""
    for n, text in sorted(texts.values()):
        head = " ".join(text.split()[:12])
        if head.startswith("Apache License Version 2.0, January 2004") and "APPENDIX" in text:
            return n
    return None


def normalise(text):
    lines = [l.rstrip() for l in text.replace("\r\n", "\n").replace("\r", "\n").split("\n")]
    while lines and not lines[0]:
        lines.pop(0)
    while lines and not lines[-1]:
        lines.pop()
    return "\n".join(lines)


def fence(text):
    f = "```"
    while f in text:
        f += "`"
    return f


def generate(offline):
    meta = cargo_metadata(offline)
    pkgs = linked_packages(meta)
    texts = {}  # digest -> (number, text)
    users = {}  # number -> ["crate version: file", ...]
    entries = []
    for p in pkgs:
        base, files = licence_files(p)
        refs = []
        for f in files:
            try:
                text = normalise(f.read_text(encoding="utf-8", errors="replace"))
            except OSError:
                continue
            if not text:
                continue
            digest = hashlib.sha256(text.encode()).hexdigest()
            if digest not in texts:
                texts[digest] = (len(texts) + 1, text)
            n = texts[digest][0]
            rel = str(f.relative_to(base))
            refs.append((rel, n))
            users.setdefault(n, []).append(f"{p['name']} {p['version']}: {rel}")
        entries.append((p, refs))

    out = []
    w = out.append
    w("# Third-party licences")
    w("")
    w("Generated by `scripts/third-party-licenses.py` from `Cargo.lock`. Do not edit by hand.")
    w("")
    w("The bsnes-rs executable is built for `aarch64-apple-darwin` and statically links the")
    w(f"{len(entries)} third-party Rust crates listed here, together with the native libraries and fonts some")
    w("of them bundle (glslang and SPIRV-Cross for shader translation, the default egui fonts).")
    w("Each crate is used under the licence expression shown; where the expression offers a")
    w("choice (`OR`), bsnes-rs uses the crate under any one of the offered licences that is")
    w("compatible with the GNU General Public License version 3 or later, under which the")
    w("combined program is distributed. Crates that only run at build time (build scripts and")
    w("their dependencies, procedural macros) are not part of the executable and are not listed.")
    w("")
    w("The emulator itself, bsnes, SameBoy and the other works bsnes-rs is derived from are")
    w("covered by `LICENSE` and `NOTICE.md`, not by this file.")
    w("")
    w("## Crates")
    w("")
    w("| crate | version | licence | licence texts |")
    w("|---|---|---|---|")
    for p, refs in entries:
        nums = sorted({n for _, n in refs})
        cell = ", ".join(f"[{n}](#text-{n})" for n in nums) if nums else "[standard text](#crates-without-a-licence-file)"
        w(f"| {p['name']} | {p['version']} | `{p.get('license') or 'see licence file'}` | {cell} |")
    w("")
    w("## Crate details")
    w("")
    for p, refs in entries:
        w(f"### {p['name']} {p['version']}")
        w("")
        w(f"- Licence: `{p.get('license') or 'see licence file'}`")
        authors = [a for a in (p.get("authors") or []) if a]
        if authors:
            w(f"- Authors: {'; '.join(authors)}")
        src = p.get("repository") or p.get("homepage") or f"https://crates.io/crates/{p['name']}"
        w(f"- Source: <{src}>")
        if refs:
            w("- Files: " + "; ".join(f"`{rel}` ([text {n}](#text-{n}))" for rel, n in refs))
        else:
            w("- Files: the crate ships no licence file; see [crates without a licence file](#crates-without-a-licence-file).")
        w("")
    w("## Crates without a licence file")
    w("")
    w("Some crates above are published without a licence file of their own. Each is used under")
    w("the licence expression shown for it, with its listed authors as the copyright holders.")
    w("All of them offer the MIT License or the Apache License 2.0:")
    w("")
    apache = apache_text_number(texts)
    if apache:
        w(f"- Apache License 2.0: the standard text is reproduced as [text {apache}](#text-{apache}).")
    w("- MIT License: the standard text follows.")
    w("")
    w("```text")
    w(MIT_TEXT)
    w("```")
    w("")
    w("## Licence texts")
    w("")
    for digest, (n, text) in sorted(texts.items(), key=lambda kv: kv[1][0]):
        w(f'<a id="text-{n}"></a>')
        w(f"### Text {n}")
        w("")
        w("Used by: " + "; ".join(users[n]))
        w("")
        f = fence(text)
        w(f + "text")
        w(text)
        w(f)
        w("")
    return "\n".join(out).rstrip("\n") + "\n"


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--check", action="store_true", help="verify the committed file instead of writing it")
    ap.add_argument("--offline", action="store_true", help="pass --offline to cargo")
    ap.add_argument("--output", type=Path, default=OUT)
    args = ap.parse_args()
    text = generate(args.offline)
    if args.check:
        current = args.output.read_text(encoding="utf-8") if args.output.exists() else ""
        if current != text:
            print(f"{args.output.name} is out of date: run scripts/third-party-licenses.py", file=sys.stderr)
            return 1
        print(f"{args.output.name} is up to date")
        return 0
    args.output.write_text(text, encoding="utf-8")
    print(f"wrote {args.output} ({len(text) // 1024} KiB)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
