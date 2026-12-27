#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Linux Inkplate panel-off HIL. No automatic flash, reset or recovery."""
import argparse
import fcntl
import json
import os
import re
import select
import shutil
import socket
import stat
import subprocess
import sys
import termios
import time
from contextlib import contextmanager
from pathlib import Path

from hil import CASES, digest, require
from hil_session import FIXTURE, run_session, verify_manifest

TABLE = Path(__file__).resolve().parents[2] / "crates/config-storage/partitions-4m.csv"
CSV_SHA = "aa4f4e59b07bc66a54009d70e68bfbc0c7d04e9fa0a80ec463269414c9581a44"
TABLE_SHA = "ad735099ce1b37901a1fb1c5e2939c042a61ec4acd0fc05e52fe764793820232"


class Serial:
    def __init__(self, fd):
        self.fd = fd

    def read(self, size, timeout):
        if not select.select([self.fd], [], [], timeout)[0]:
            return b""
        data = os.read(self.fd, size)
        if not data:
            raise OSError("serial disconnect")
        return data

    def write(self, data, timeout):
        if not select.select([], [self.fd], [], timeout)[1]:
            raise TimeoutError("serial write timeout")
        return os.write(self.fd, data)


@contextmanager
def reserve(port):
    # Shared by the flash subprocess and live sessions, including path aliases.
    path = Path(port).resolve(strict=True)
    require(sys.platform.startswith("linux") and re.fullmatch(r"/dev/ttyUSB[0-9]+", str(path)),
            "select a Linux USB UART explicitly")
    device = path.stat()
    require(stat.S_ISCHR(device.st_mode), "expected character device")
    with socket.socket(socket.AF_UNIX) as lock:
        lock.bind(f"\0inkplate-hil-{device.st_rdev}")
        yield path, device.st_rdev


@contextmanager
def attach(path, expected):
    fd = os.open(path, os.O_RDWR | os.O_NONBLOCK | os.O_NOCTTY | os.O_NOFOLLOW)
    try:
        require(os.fstat(fd).st_rdev == expected, "port changed")
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        fcntl.ioctl(fd, termios.TIOCEXCL)
        attrs = termios.tcgetattr(fd)
        attrs[:6] = [0, 0, termios.CS8 | termios.CREAD | termios.CLOCAL, 0,
                     termios.B115200, termios.B115200]
        attrs[6][termios.VMIN] = 1
        attrs[6][termios.VTIME] = 0
        termios.tcsetattr(fd, termios.TCSANOW, attrs)
        yield Serial(fd)
    finally:
        os.close(fd)


def plan(pattern, fixture, mode):
    selected = [{"case": name, "supervision": mode,
                 "status": "skipped" if name == FIXTURE and not fixture else "planned"}
                for name in (*CASES, FIXTURE) if pattern in name]
    require(selected, "no matching test")
    require(not (fixture and mode != "IRQ"), "fixture requires IRQ")
    return selected


def save(path, data):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(data, indent=2) + "\n")
    tmp.replace(path)


def suite(args, results, record, serial, confirm=input):
    for item in results["tests"]:
        if item["status"] == "skipped":
            continue
        name = item["case"]
        item["status"] = "failed"
        with (args.out / (name + ".rx")).open("xb") as rx, (args.out / (name + ".tx")).open("xb") as tx:
            require(confirm(f"{name}: verify isolation, safe off-state and fresh boot authorization. "
                            "Type BOOT and wait for capture readiness: ") == "BOOT", "operator stopped")
            stale = serial.read(4096, 0)
            if stale:
                rx.write(stale)
                raise ValueError("unexpected serial data before fresh boot")
            print("Capture ready. Boot now.", flush=True)
            evidence = run_session(name, record, args.elf, args.lock, serial, rx, tx,
                                   confirmed_isolated_fresh_boot=True, confirmed_exclusive_access=True,
                                   supervision=args.mode, fixture=args.fixture)
            item.update(evidence, device_run_performed_by_tool=True)
        item["status"] = "screen_passed"
        save(args.out / "results.json", results)


def flash(args, path, results):
    require(digest(TABLE) == CSV_SHA and digest(args.table) == TABLE_SHA,
            "unsupported table, need exact current 4 MiB ink_cfg readback")
    version = subprocess.check_output(["espflash", "--version"], text=True, timeout=5).strip()
    require(version == "espflash 4.7.0", "unqualified espflash version")
    require(path.stat().st_rdev == results["device"], "port changed")
    image = args.out / "factory.bin"
    results.update(espflash=version, table_sha256=TABLE_SHA, commands=[])
    # Only emit a factory image. Never replace bootloader or partition table.
    with (args.out / "espflash.log").open("xb") as log:
        def execute(*words):
            cmd = ["espflash", *map(str, words)]
            results["commands"].append(cmd)
            save(args.out / "results.json", results)
            subprocess.run(cmd, check=True, timeout=120, stdin=subprocess.DEVNULL,
                           stdout=log, stderr=subprocess.STDOUT)

        execute("save-image", "--chip", "esp32", "--skip-update-check",
                "--partition-table", TABLE, "--target-app-partition", "factory", args.elf, image)
        require(0 < image.stat().st_size <= 0x3ee000, "factory image does not fit")
        results["factory_sha256"] = digest(image)
        require(path.stat().st_rdev == results["device"], "port changed")
        execute("write-bin", "--chip", "esp32", "--skip-update-check", "--non-interactive",
                "--port", path, "--before", "no-reset", "--after", "no-reset-no-stub",
                "0x10000", image)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["list", "plan", "run", "flash"])
    parser.add_argument("--filter", default="")
    parser.add_argument("--mode", choices=["IRQ", "POLLED"], default="IRQ")
    parser.add_argument("--fixture-confirmed", dest="fixture", action="store_true")
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--port")
    parser.add_argument("--isolated-exclusive", action="store_true")
    parser.add_argument("--authorize-factory-write", action="store_true")
    for option in ("elf", "lock", "manifest", "table", "out"):
        parser.add_argument("--" + option, type=Path)
    args = parser.parse_args()
    flashing = args.action == "flash"
    results = {"action": args.action, "port": args.port, "protocol": "HIL/1",
               "tests": [] if flashing else plan(args.filter, args.fixture, args.mode),
               "automatic_reset": False, "automatic_retry": False}
    if flashing:
        results["scope"] = "4 MiB ink_cfg factory only, separate operator-controlled ROM boot"
    if args.action in ("list", "plan") or args.dry_run:
        print(json.dumps(results, indent=2))
        return
    require(args.isolated_exclusive and args.port and args.out and args.manifest and args.elf and args.lock,
            "need --isolated-exclusive --port --out --manifest --elf --lock")
    require(not flashing or (args.authorize_factory_write and args.table and not args.fixture
                             and not args.filter and args.mode == "IRQ"),
            "flash needs write authorization and table, no test selection")
    args.out.mkdir(mode=0o700)
    results.update(status="incomplete", started=time.time(), python=sys.version)
    try:
        record = json.loads(args.manifest.read_text())
        require(isinstance(record, dict), "invalid manifest")
        results["build"] = record
        verify_manifest(record, args.elf, args.lock)
        require(record.get("rustc") and record.get("cargo") and record.get("command"),
                "missing toolchain evidence, use build.py")
        shutil.copyfile(args.elf, args.out / "demo.elf")
        shutil.copyfile(args.lock, args.out / "Cargo.lock")
        args.elf, args.lock = args.out / "demo.elf", args.out / "Cargo.lock"
        verify_manifest(record, args.elf, args.lock)
        binary = args.elf.read_bytes()
        require(all(record[key].encode() in binary for key in ("source_sha", "lock_sha256", "build_id")),
                "ELF missing recorded build labels")
        if flashing or any(t["status"] == "planned" for t in results["tests"]):
            save(args.out / "results.json", results)
            with reserve(args.port) as (path, device):
                results.update(resolved_port=str(path), device=device)
                if flashing:
                    flash(args, path, results)
                else:
                    with attach(path, device) as serial:
                        suite(args, results, record, serial)
            results["status"] = "write_completed" if flashing else "screens_completed"
        else:
            results["status"] = "skipped"
    except BaseException as error:
        results.update(status="stopped", error=str(error))
        raise
    finally:
        results["finished"] = time.time()
        save(args.out / "results.json", results)
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (OSError, EOFError, ValueError, subprocess.SubprocessError, KeyboardInterrupt) as exc:
        sys.exit(f"STOP: {exc}. Inspect before any further action.")
