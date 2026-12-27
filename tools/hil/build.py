#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Build a single clean opt-level 2 HIL image and archive its identity."""
import argparse
import json
import os
import secrets
import shutil
import subprocess
from pathlib import Path

from hil import digest, require

ROOT = Path(__file__).resolve().parents[2]


def output(*cmd):
    return subprocess.check_output(cmd, cwd=ROOT, text=True).strip()


def clean_head():
    # The library checkout has an untracked root lock, archived independently.
    status = output("git", "status", "--porcelain", "--untracked-files=all")
    require(status in ("", "?? Cargo.lock"), "expected clean source checkout")
    return output("git", "rev-parse", "HEAD")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    archive = parser.parse_args().out.resolve()
    require(not archive.is_relative_to(ROOT), "archive outside the checkout")
    source = clean_head()
    archive.mkdir(mode=0o700)
    lock = ROOT / "Cargo.lock"
    if not lock.exists():
        subprocess.run(["cargo", "+esp", "generate-lockfile"], check=True, cwd=ROOT)
    lock_hash = digest(lock)
    build_id = secrets.token_hex(16)
    target = ROOT / "target" / "hil" / build_id
    cmd = ["cargo", "+esp", "build", "--locked", "--release", "--example", "demo",
           "--features", "hil", "--target", "xtensa-esp32-none-elf", "-Zbuild-std=core",
           "--target-dir", str(target)]
    record = dict(source_sha=source, lock_sha256=lock_hash, build_id=build_id,
                  features="hil", dirty=False, command=cmd, rustc=output("rustc", "+esp", "-Vv"),
                  cargo=output("cargo", "+esp", "-V"))
    subprocess.run(cmd, check=True, cwd=ROOT, env=dict(
        os.environ, INKPLATE_HIL_SOURCE=source, INKPLATE_HIL_LOCK=lock_hash,
        INKPLATE_HIL_BUILD=build_id))
    require(clean_head() == source and digest(lock) == lock_hash, "source or lock changed")
    elf = archive / "demo.elf"
    shutil.copyfile(target / "xtensa-esp32-none-elf/release/examples/demo", elf)
    shutil.copyfile(lock, archive / "Cargo.lock")
    record["elf_sha256"] = digest(elf)
    (archive / "manifest.json").write_text(json.dumps(record, indent=2) + "\n")


if __name__ == "__main__":
    main()
