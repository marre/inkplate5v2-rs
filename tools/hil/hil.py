#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Offline HIL planning and transcript screening. Never opens a device."""
import argparse
import hashlib
import json
import re
import subprocess
from pathlib import Path

CASES = {"logic-normal": "ARM LOGIC NORMAL", "logic-invert": "ARM LOGIC INVERT"}
BANNER = "Inkplate 5 Gen 2 demo: no automatic panel refresh"
FIELDS = (
    "idle_pads", "begin_pads", "vertical_pads", "handover_pads",
    "rows_pads", "second_begin_pads", "blocks", "max_refill_us",
    "min_margin_us", "max_late_us", "max_handoff_us",
)
REPORT = re.compile(
    r"Logic check: Ok\(ExplicitLogicReport \{ "
    + ", ".join(name + r": (\d+)" for name in FIELDS)
    + r" \}\); (\d+) us; state=Faulted"
)
TIMESTAMP = re.compile(r"^\[\s*\d+(?:\.\d+)?\]\s?")
RESET = re.compile(r"^(?:rst:0x[0-9a-f]+|ets |--- reset issued|I \(\d+\) boot:)", re.I)
ERROR = re.compile(r"^(?:ERROR:|FAIL:|Fault;|Rejected:|PANIC|Guru Meditation|Backtrace:)|panicked at|Logic check: Err\(", re.I)


def require(condition, message):
    if not condition:
        raise ValueError(message)


class Capture:
    """Incremental byte framing; a missing final newline is incomplete evidence."""

    def __init__(self):
        self.pending = bytearray()
        self.lines = []
        self.bytes_read = 0

    def feed(self, chunk):
        self.bytes_read += len(chunk)
        require(self.bytes_read <= 1_048_576, "capture exceeds one MiB limit")
        self.pending.extend(chunk)
        while b"\n" in self.pending:
            raw, _, rest = self.pending.partition(b"\n")
            self.pending = bytearray(rest)
            require(len(raw) <= 8192, "oversized serial line")
            line = TIMESTAMP.sub("", raw.rstrip(b"\r").decode("utf-8", "strict"))
            if line:
                self.lines.append(line)
        require(len(self.pending) <= 8192, "oversized serial line")

    def finish(self, case):
        require(not self.pending, "partial terminal serial line")
        return screen(self.lines, case)


def unique(lines, pattern, message, start=0):
    matches = [(index, re.fullmatch(pattern, line))
               for index, line in enumerate(lines) if re.fullmatch(pattern, line)]
    require(len(matches) == 1 and matches[0][0] >= start, message)
    return matches[0]


def screen_boot(lines):
    banner, _ = unique(lines, re.escape(BANNER), "expected exactly one application boot")
    # Require the leading reset record; reject all later ROM markers even
    # when capture was truncated before another application banner.
    resets = [i for i, line in enumerate(lines) if re.match(r"^rst:0x[0-9a-f]+", line, re.I)]
    require(len(resets) == 1 and resets[0] < banner, "missing or unexpected ROM reset")
    require(not any(RESET.search(line) for line in lines[banner+1:]),
            "unexpected reboot after application banner")
    require(not any(ERROR.search(line) for line in lines), "failure or rejected command")
    mode, _ = unique(lines, r"Supervision selected: (?:IRQ|POLLED)", "missing supported supervision", banner+1)
    init, _ = unique(lines, r"Initialize: Ok\(\(\)\); state=Idle", "missing Idle initialization", mode+1)
    psram, _ = unique(lines, r"PSRAM capacity: 4194304 bytes", "missing PSRAM capacity", init+1)
    mapping, _ = unique(lines, r"PSRAM mode: Normal \(single core only\); HAL request F80mS40m", "wrong PSRAM mode", psram+1)
    first, _ = unique(lines, r"PSRAM probe passed: 460800 bytes, mask 85, APP=false", "missing first memory probe", mapping+1)
    second, _ = unique(lines, r"PSRAM probe passed: 460800 bytes, mask 170, APP=false", "missing second memory probe", first+1)
    prompt, _ = unique(lines, r"Commands: STATUS.*ARM LOGIC NORMAL.*ARM LOGIC INVERT.*", "missing diagnostics prompt", second+1)
    return prompt


def screen(lines, case):
    command = CASES[case]
    prompt = screen_boot(lines)
    sent, _ = unique(lines, re.escape(">>> " + command), "missing or repeated recorded command", prompt+1)
    sent_lines = [line for line in lines if line.startswith(">>> ")]
    require(all(line in (">>> STATUS", ">>> INIT IRQ", ">>> INIT POLLED", ">>> " + command) for line in sent_lines),
            "unexpected recorded command")
    require(len([line for line in sent_lines if line.startswith(">>> ARM ")]) == 1,
            "unexpected armed command count")
    result, report = unique(lines, REPORT, "missing or repeated terminal logic report", sent+1)
    require(not any(line.startswith("Logic check:") for i, line in enumerate(lines) if i != result),
            "unexpected extra logic report")
    terminal, _ = unique(lines, r"Logic check is terminal; reset required", "missing terminal marker", result+1)
    require(terminal == len(lines)-1, "extra output after terminal marker")
    values = dict(zip(FIELDS, map(int, report.groups()[:-1])))
    require(tuple(values[k] for k in FIELDS[:7]) == (2, 2, 10, 10, 2, 2, 30),
            "pad/block evidence mismatch")
    require(0 < values["max_refill_us"] < 1911 and values["min_margin_us"] > 0
            and values["max_late_us"] <= 20 and values["max_handoff_us"] <= 250,
            "timing qualification screen failed")
    require(int(report.groups()[-1]) > 0, "missing elapsed time")
    return {"case": case, "result": "transcript_screen_passed",
            "device_run_performed_by_tool": False, "running_firmware_identity_verified": False,
            "warning": "Not hardware acceptance or permission to flash, reset, or energize.",
            **values}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def manifest(args):
    def git(*words):
        return subprocess.check_output(["git", "-C", str(args.repo), *words], text=True).strip()
    require(not git("status", "--porcelain", "--", ".", ":(exclude)Cargo.lock"), "repository is not clean")
    sha = git("rev-parse", "HEAD")
    require(sha == args.source, "source SHA differs")
    require(digest(args.lock) == digest(args.repo / "Cargo.lock"), "lock does not match checkout")
    build_id = args.build_id
    require(build_id is None or re.fullmatch(r"[0-9a-f]{32}", build_id),
            "build ID must be 32 lowercase hex digits")
    return {"source_sha": sha, "dirty": False, "elf": str(args.elf.resolve()),
            "elf_sha256": digest(args.elf), "lock_sha256": digest(args.lock),
            "features": "hil" if build_id else "diagnostics",
            "build_id": build_id, "running_firmware_identity_verified": False,
            "warning": "File hashes only; the manifest does not prove which ELF is running or that the file was built from this checkout."}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    sub.add_parser("list")
    plan = sub.add_parser("plan")
    plan.add_argument("case", choices=CASES)
    replay = sub.add_parser("replay")
    replay.add_argument("case", choices=CASES)
    replay.add_argument("capture", type=Path)
    identity = sub.add_parser("manifest")
    identity.add_argument("--repo", type=Path, default=Path("."))
    identity.add_argument("--source", required=True)
    identity.add_argument("--elf", type=Path, required=True)
    identity.add_argument("--lock", type=Path, required=True)
    identity.add_argument("--build-id", help="Unique ID embedded in opt-in HIL firmware")
    args = parser.parse_args()
    try:
        if args.action == "list":
            result = {"cases": list(CASES), "execution": "offline-only"}
        elif args.action == "plan":
            result = {"case": args.case, "recorded_command": CASES[args.case],
                      "execution": "offline-only", "fixture_cases": "see live.py plan",
                      "prerequisites": ["explicit operator-confirmed panel-off setup",
                                        "fresh verified boot; exact ELF identity",
                                        "operator captures complete serial transcript"],
                      "deadline_seconds": 10, "automatic_retry": False,
                      "expected_terminal_state": "Faulted"}
        elif args.action == "manifest":
            result = manifest(args)
        else:
            capture = Capture()
            with args.capture.open("rb") as stream:
                while chunk := stream.read(4096):
                    capture.feed(chunk)
            result = capture.finish(args.case)
    except (OSError, ValueError, UnicodeError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Evidence rejected: {error}\n")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
