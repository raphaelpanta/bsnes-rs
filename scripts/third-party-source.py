#!/usr/bin/env python3
"""Collect the sources of the third-party crates a release is built from.

    scripts/third-party-source.py [--commit COMMIT] [--mtime SECONDS] [--offline] OUTPUT.tar

Writes a tar archive holding the crates.io package (the `.crate` file, exactly as published)
of every third-party crate cargo compiles for the bsnes-rs executable on aarch64-apple-darwin:
the linked crates that THIRD-PARTY-LICENSES.md lists, and the ones used only while building
(procedural macros, build scripts' dependencies). Each file is checked against the checksum
that Cargo.lock records for it.

The release carries this archive next to the application, so that the source of everything in
the executable stays available in the same place (GPL version 3, section 6).

It reads `cargo metadata` and the local cargo registry, where the packages are after any
build. Only the Python standard library is used.
"""

import argparse
import hashlib
import io
import json
import re
import subprocess
import sys
import tarfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGET = "aarch64-apple-darwin"
ROOT_PACKAGE = "bsnes"
REPOSITORY = "https://github.com/raphaelpanta/bsnes-rs"
CRATES_IO = ("registry+https://github.com/rust-lang/crates.io-index", "sparse+https://index.crates.io/")

README = """\
Sources of the third-party crates of bsnes-rs {version}

bsnes-rs {version} for macOS on Apple Silicon is built from the tag v{version} of
{repository}{commit}
and from the {count} crates in this archive: every third-party crate cargo compiles for the
executable, including the ones used only while building it (procedural macros and the
dependencies of build scripts).

Each file in crates/ is the package published on https://crates.io, unchanged. A .crate file
is a gzip-compressed tar archive of the crate's source and licence files:

    tar -xzf crates/NAME-VERSION.crate

SHA256SUMS lists the checksums of the files. They are the `checksum` values that the
Cargo.lock of the tag records:

    shasum -a 256 -c SHA256SUMS

Building bsnes-rs does not need this archive: `cargo build --release --locked -p bsnes`
downloads the same packages from crates.io and checks them against Cargo.lock. The archive is
published so that the source of everything in the executable stays available next to it. To
build without crates.io, cargo can be pointed at a local copy of the packages: see "Source
Replacement" in the Cargo book,
https://doc.rust-lang.org/cargo/reference/source-replacement.html

The licences of these crates are reproduced in THIRD-PARTY-LICENSES.md, in the repository and
inside the application.
"""


def die(message):
    sys.exit(f"third-party-source: {message}")


def cargo_metadata(offline):
    cmd = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET]
    if offline:
        cmd.append("--offline")
    out = subprocess.run(cmd, cwd=ROOT, check=True, capture_output=True, text=True).stdout
    return json.loads(out)


def built_packages(meta):
    """The root package and everything it needs to be built: normal and build dependencies,
    transitively. Dependencies of tests (dev-dependencies) are left out."""
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = next(i for i in meta["workspace_members"] if packages[i]["name"] == ROOT_PACKAGE)
    seen, stack = {root}, [root]
    while stack:
        for dep in nodes[stack.pop()]["deps"]:
            if all(kind["kind"] == "dev" for kind in dep["dep_kinds"]):
                continue
            if dep["pkg"] not in seen:
                seen.add(dep["pkg"])
                stack.append(dep["pkg"])
    return [packages[i] for i in seen]


def lock_checksums():
    """(name, version) -> the checksum Cargo.lock records."""
    text = (ROOT / "Cargo.lock").read_text(encoding="utf-8")
    sums = {}
    for block in text.split("[[package]]")[1:]:
        fields = dict(re.findall(r'^(name|version|checksum) = "([^"]*)"$', block, re.M))
        if "checksum" in fields:
            sums[(fields["name"], fields["version"])] = fields["checksum"]
    return sums


def crate_file(package):
    """The downloaded package of a registry crate: cargo keeps it in registry/cache, next to
    the registry/src folder it was unpacked into."""
    src = Path(package["manifest_path"]).parent
    name = f"{package['name']}-{package['version']}"
    if src.name != name or src.parent.parent.name != "src":
        die(f"unexpected location for {name}: {src}")
    return src.parent.parent.parent / "cache" / src.parent.name / f"{name}.crate"


def add(tar, name, data, mtime):
    info = tarfile.TarInfo(name)
    info.size = len(data)
    info.mode = 0o644
    info.mtime = mtime
    # no owner: the archive says nothing about the machine that made it
    info.uid = info.gid = 0
    info.uname = info.gname = ""
    tar.addfile(info, io.BytesIO(data))


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("output", type=Path, help="the .tar file to write")
    parser.add_argument("--commit", default="", help="the commit the release is built from, for the README")
    parser.add_argument("--mtime", type=int, default=None, help="modification time of the archived files (default: now)")
    parser.add_argument("--offline", action="store_true", help="never touch the network (cargo --offline)")
    args = parser.parse_args()
    if args.output.suffix != ".tar":
        die("the output file must be named *.tar")

    meta = cargo_metadata(args.offline)
    members = set(meta["workspace_members"])
    packages = [p for p in built_packages(meta) if p["id"] not in members]
    version = next(p["version"] for p in meta["packages"] if p["id"] in members and p["name"] == ROOT_PACKAGE)
    checksums = lock_checksums()
    mtime = int(time.time()) if args.mtime is None else args.mtime
    top = args.output.stem

    files = []
    for package in sorted(packages, key=lambda p: (p["name"], p["version"])):
        name = f"{package['name']}-{package['version']}"
        if not (package["source"] or "").startswith(CRATES_IO):
            die(f"{name} does not come from crates.io ({package['source']})")
        want = checksums.get((package["name"], package["version"]))
        if not want:
            die(f"Cargo.lock has no checksum for {name}")
        path = crate_file(package)
        if not path.is_file():
            die(f"{path} is missing: build bsnes-rs once so that cargo downloads it")
        data = path.read_bytes()
        got = hashlib.sha256(data).hexdigest()
        if got != want:
            die(f"{path} does not match Cargo.lock: checksum {got}, expected {want}")
        files.append((f"{name}.crate", data, got))

    commit = f"\n(commit {args.commit})" if args.commit else ""
    readme = README.format(version=version, repository=REPOSITORY, commit=commit, count=len(files))
    sums = "".join(f"{digest}  crates/{name}\n" for name, _, digest in files)

    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tarfile.open(args.output, "w", format=tarfile.USTAR_FORMAT) as tar:
        add(tar, f"{top}/README.txt", readme.encode(), mtime)
        add(tar, f"{top}/SHA256SUMS", sums.encode(), mtime)
        for name, data, _ in files:
            add(tar, f"{top}/crates/{name}", data, mtime)
    size = sum(len(data) for _, data, _ in files)
    print(f"{args.output}: {len(files)} crates, {size / 1e6:.1f} MB")


if __name__ == "__main__":
    main()
