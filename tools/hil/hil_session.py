#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Bounded HIL/1 session core, for live and fake transports.

The caller must own exclusive, already isolated serial access. No USB-open,
DTR/RTS, flash, reset, powered commands or live CLI are implemented here.
"""
import re
import secrets
import time
from pathlib import Path
from typing import Protocol

from hil import BANNER, CASES, Capture, ERROR, RESET, digest, require, screen, screen_boot

DEADLINE_SECONDS = 10.0
CHALLENGE_SECONDS = 2.0
POLL_SECONDS = 0.1
TERMINAL_QUIET_SECONDS = 0.25


class Transport(Protocol):
    """Implement bounded reads/writes; empty read means timeout, not EOF.

    Disconnect raises OSError. A partial write is fatal; do not retry it.
    The USB adapter must establish exclusivity and qualify reset-line
    behavior before enabling live use.
    """

    def read(self, size: int, timeout: float) -> bytes: ...
    def write(self, data: bytes, timeout: float) -> int: ...


def verify_manifest(record, elf: Path, lock: Path):
    require(record.get("dirty") is False and record.get("features") == "hil",
            "expected clean HIL build manifest")
    for field, size in (("source_sha", 40), ("lock_sha256", 64),
                        ("elf_sha256", 64), ("build_id", 32)):
        value = record.get(field)
        require(isinstance(value, str) and re.fullmatch(r"[0-9a-f]{%d}" % size, value),
                "invalid manifest " + field)
    require(digest(elf) == record["elf_sha256"], "ELF hash mismatch")
    require(digest(lock) == record["lock_sha256"], "lock hash mismatch")


def _save(stream, data):
    require(stream.write(data) == len(data), "incomplete transcript write")
    stream.flush()


FIXTURE = "pgood-fixture"
SELECT = "Select supervision before initialize: INIT POLLED | INIT IRQ | INIT SHADOW (default IRQ after 2000 ms)"


def screen_fixture(report):
    positive = r"[1-9][0-9]*"
    fields = []
    for edge, level in (("low", 4), ("high", 132)):
        fields.extend([
            rf"{edge}_status_before: \[0, 128\]",
            rf"{edge}_input: \[0, {level}\]",
            rf"{edge}_status_after: \[0, 0\]",
            f"{edge}_sticky_retained: {positive}",
            rf"{edge}_edge_to_observe_cycles: Some\({positive}\)",
            f"{edge}_select_to_ack_us: {positive}",
        ])
    fields.extend([
        "disarm_active_high: true", f"disarm_active_sticky: {positive}",
        "disarm_post_high: true", f"disarm_post_sticky: {positive}",
        f"line_arm_us: {positive}", f"line_disarm_us: {positive}",
        "transport_aborted: true", "transport_event_observed: true", "cleanup_verified: true",
    ])
    pattern = (r"Pgood fixture: Ok\(PgoodFixtureReport \{ " + ", ".join(fields)
               + r" \}\); " + positive + " us; state=Faulted")
    require(re.fullmatch(pattern, report[0])
            and report[1] == "Pgood fixture is terminal; reset required",
            "invalid PGOOD fixture evidence")
    return {"case": FIXTURE, "cleanup_verified": True}


def run_session(case, record, elf, lock, transport: Transport, raw_rx, raw_tx, *,
                confirmed_isolated_fresh_boot=False, confirmed_exclusive_access=False,
                clock=time.monotonic, supervision=None, fixture=False):
    """Run exactly one panel-off case through a supplied transport.

    Manifest/file consistency and a nonce-bound build label are not
    cryptographic attestation of the flashed image. Save RX and TX separately
    even on failure. No automatic retry, recovery, flashing or reset.
    """
    require(supervision in (None, "IRQ", "POLLED"), "unsupported supervision")
    if case == FIXTURE:
        require(fixture is True and supervision == "IRQ", "fixture requires confirmed setup and IRQ")
    require(case in CASES or case == FIXTURE, "unsupported panel-off case")
    require(confirmed_isolated_fresh_boot is True
            and confirmed_exclusive_access is True,
            "operator must confirm isolation, fresh boot and exclusive serial access")
    verify_manifest(record, elf, lock)
    nonce = secrets.token_hex(16)
    deadline = clock() + DEADLINE_SECONDS
    capture = Capture()

    def remaining(limit=deadline):
        seconds = min(limit, deadline) - clock()
        require(seconds > 0, "HIL session deadline exceeded")
        return seconds

    def read_chunk(timeout):
        chunk = transport.read(4096, timeout)
        require(isinstance(chunk, bytes) and len(chunk) <= 4096,
                "invalid transport read")
        if chunk:
            _save(raw_rx, chunk)
            capture.feed(chunk)
        remaining()
        return chunk

    def phase(start, marker, *, boot=False, limit=deadline):
        while True:
            read_chunk(min(POLL_SECONDS, remaining(limit)))
            remaining(limit)
            new = capture.lines[start:]
            require(not any(ERROR.search(line) or line.startswith("Invalid ")
                            or line.startswith("Preflight failed")
                            or line.startswith("PSRAM probe failed")
                            or line.startswith(">>> ")
                            for line in new),
                    "failure or unexpected host marker in serial evidence")
            if not boot:
                require(not any(RESET.search(line) or line == BANNER for line in new),
                        "unexpected reset during HIL session")
            if any(marker(line) for line in new):
                require(marker(new[-1]) and not capture.pending,
                        "unexpected output after phase marker")
                return new

    def send(command, limit=deadline):
        data = (command + "\n").encode("ascii")
        _save(raw_tx, data)
        require(transport.write(data, remaining(limit)) == len(data),
                "partial serial command write; inspect before further action")
        remaining(limit)

    # POLLED is only selectable before initialization, during the boot prompt.
    if supervision == "POLLED":
        intro = phase(0, lambda line: line == SELECT, boot=True)
        require(len(intro) >= 5 and intro[-3] == BANNER and intro.count(BANNER) == 1
                and sum(line.startswith("rst:") for line in intro) == 1
                and any(line.startswith("rst:0x1 (POWERON_RESET)") for line in intro),
                "unexpected POLLED preamble")
        send("INIT POLLED")
    boot = phase(0, lambda line: line.startswith("HIL/"), boot=True)
    require(boot[-1] == "HIL/1 AVAILABLE", "missing or unexpected HIL protocol")
    require(screen_boot(boot[:-1]) == len(boot) - 2, "unexpected pre-HIL output")
    require(sum(line.startswith("ets ") for line in boot) <= 1
            and not any(line.startswith("--- reset issued") for line in boot),
            "repeated ROM preamble")
    require(boot.index(BANNER) == len(boot) - 11
            and boot[-9] == SELECT,
            "unexpected or stale application boot evidence")
    require(sum(line.startswith("rst:0x1 (POWERON_RESET)") for line in boot) == 1,
            "expected operator-confirmed power-on boot")
    require(boot.count("Watchdog: RTC WDT 30 s stage0 ResetSystem; TIMG1 left to HAL cache-livelock workaround") == 1,
            "missing independent watchdog evidence")

    observed = boot[-8].removeprefix("Supervision selected: ")
    require(supervision is None or observed == supervision, "incorrect supervision")
    start = len(capture.lines)
    challenge_deadline = min(deadline, clock() + CHALLENGE_SECONDS)
    send(f"HIL IDENT {case} {nonce}", challenge_deadline)
    ready = phase(start, lambda line: line.startswith("HIL/"), limit=challenge_deadline)
    expected = (f"HIL/1 READY {case} {nonce} {record['source_sha']} "
                f"{record['lock_sha256']} {record['build_id']} Idle")
    require(ready == [expected], "unexpected firmware identity/case/nonce/state")

    start = len(capture.lines)
    send(f"HIL RUN {case} {nonce}", challenge_deadline)
    report = phase(start, lambda line: line.startswith(("HIL/1 END", "HIL/1 REJECT")))
    require(len(report) == 4 and report[0] == f"HIL/1 BEGIN {case} {nonce}"
            and report[-1] == f"HIL/1 END {case} {nonce} OK",
            "missing, stale or unsuccessful operation markers")
    # Reuse the legacy evidence checks on the real boot/report lines and
    # a host-generated, case-bound command marker (never device-supplied).
    result = (screen_fixture(report[1:-1]) if case == FIXTURE else
              screen(boot[:-1] + [">>> " + CASES[case]] + report[1:-1], case))

    # Catch immediate trailing reset/partial output without an unbounded
    # wait. A later reset is still possible; this is not physical proof.
    quiet_until = clock() + TERMINAL_QUIET_SECONDS
    require(quiet_until < deadline, "insufficient terminal observation window")
    while (quiet_remaining := quiet_until - clock()) > 0:
        require(not read_chunk(min(POLL_SECONDS, quiet_remaining, remaining())),
                "unexpected serial output after terminal report")

    return {**result, "supervision": observed, "result": "session_evidence_screen_passed",
            "build_identity_matched": True,
            "running_firmware_identity_verified": False,
            "operation_nonce": nonce}
