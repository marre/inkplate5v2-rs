#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
import hashlib
import io
import unittest

from hil import Capture, screen_boot
from hil_session import run_session
from test_hil import NORMAL, INVERT


def evidence(data):
    capture = Capture()
    capture.feed(data)
    prompt = screen_boot(capture.lines)
    boot = [line for line in capture.lines[:prompt + 1]
            if not line.startswith("--- reset issued")]
    report = capture.lines[-2:]
    return ("\n".join(boot + ["HIL/1 AVAILABLE"]) + "\n").encode(), report


BOOT, REPORT_NORMAL = evidence(NORMAL)
_, REPORT_INVERT = evidence(INVERT)


class Artifact:
    def __init__(self, data):
        self.data = data

    def open(self, mode):
        assert mode == "rb"
        return io.BytesIO(self.data)


ELF = Artifact(b"synthetic ELF bytes")
LOCK = Artifact(b"synthetic Cargo.lock")
RECORD = {
    "source_sha": "1" * 40,
    "lock_sha256": hashlib.sha256(LOCK.data).hexdigest(),
    "elf_sha256": hashlib.sha256(ELF.data).hexdigest(),
    "features": "hil",
    "dirty": False,
    "build_id": "2" * 32,
}


class FakeTransport:
    def __init__(self, boot=BOOT, identity=None, run=None, partial_write=False,
                 identity_delay=0):
        self.pending = bytearray(boot)
        self.clock = 0.0
        self.writes = []
        self.read_count = 0
        self.identity = identity or (lambda line: line)
        self.run = run or (lambda line: line)
        self.partial_write = partial_write
        self.disconnected = False
        self.identity_delay = identity_delay

    def now(self):
        return self.clock

    def read(self, size, timeout):
        self.read_count += 1
        assert size > 0 and timeout > 0
        if len(self.writes) == 1 and self.identity_delay > 0:
            self.identity_delay -= timeout
            self.clock += timeout
            return b""
        if self.disconnected and not self.pending:
            raise OSError("fake disconnect")
        if not self.pending:
            self.clock += timeout
            return b""
        self.clock += min(0.001, timeout)
        # Fragment across arbitrary serial boundaries, including protocol
        # fields, UTF-8 bytes and the newline.
        chunk = bytes(self.pending[:min(13, size)])
        del self.pending[:len(chunk)]
        return chunk

    def write(self, data, timeout):
        assert timeout > 0
        self.writes.append(data)
        self.clock += min(0.001, timeout)
        if self.partial_write:
            return len(data) - 1
        protocol, action, case, nonce = data.decode().split()
        assert protocol == "HIL"
        if action == "IDENT":
            ready = (f"HIL/1 READY {case} {nonce} {RECORD['source_sha']} "
                     f"{RECORD['lock_sha256']} {RECORD['build_id']} Idle\n")
            response = self.identity(ready)
        else:
            assert action == "RUN"
            printout = REPORT_NORMAL if case == "logic-normal" else REPORT_INVERT
            response = self.run("\n".join(
                [f"HIL/1 BEGIN {case} {nonce}", *printout,
                 f"HIL/1 END {case} {nonce} OK", ""]
            ))
        if response is None:
            self.disconnected = True
        else:
            self.pending.extend(response.encode())
        return len(data)


class SessionTests(unittest.TestCase):
    def execute(self, transport, case="logic-normal", **overrides):
        self.rx = io.BytesIO()
        self.tx = io.BytesIO()
        args = {
            "record": RECORD, "elf": ELF, "lock": LOCK,
            "confirmed_isolated_fresh_boot": True,
            "confirmed_exclusive_access": True,
        }
        args.update(overrides)
        return run_session(case, transport=transport, raw_rx=self.rx,
                           raw_tx=self.tx, clock=transport.now, **args)

    def test_fragmented_session_real_evidence(self):
        for case in ("logic-normal", "logic-invert"):
            with self.subTest(case=case):
                transport = FakeTransport()
                result = self.execute(transport, case)
                nonce = result["operation_nonce"]
                self.assertEqual(transport.writes, [
                    f"HIL IDENT {case} {nonce}\n".encode(),
                    f"HIL RUN {case} {nonce}\n".encode(),
                ])
                self.assertEqual(self.tx.getvalue(), b"".join(transport.writes))
                self.assertIn(b"HIL/1 END", self.rx.getvalue())
                self.assertTrue(result["build_identity_matched"])
                self.assertFalse(result["running_firmware_identity_verified"])
                self.assertEqual(result["blocks"], 30)

    def test_no_transport_access_without_authorization_and_exact_files(self):
        for overrides in (
            {"confirmed_isolated_fresh_boot": False},
            {"confirmed_exclusive_access": False},
            {"elf": Artifact(b"wrong")},
            {"lock": Artifact(b"wrong")},
            {"record": {**RECORD, "dirty": True}},
            {"record": {**RECORD, "build_id": "bad"}},
        ):
            with self.subTest(overrides=overrides):
                transport = FakeTransport()
                with self.assertRaises(ValueError):
                    self.execute(transport, **overrides)
                self.assertEqual(transport.read_count, 0)
                self.assertEqual(transport.writes, [])

    def test_no_identity_request_for_stale_or_incomplete_boot(self):
        for boot in (
            BOOT.replace(b"HIL/1 AVAILABLE\n", b""),
            BOOT.replace(b"HIL/1 AVAILABLE\n", b"HIL/1 AVAILABLE"),
            BOOT.replace(b"HIL/1 AVAILABLE\n", b"Logic check: Ok(fake)\nHIL/1 AVAILABLE\n"),
            BOOT.replace(b"POWERON_RESET", b"RTCWDT_RTC_RESET"),
            BOOT.replace(b"PSRAM capacity: 4194304", b"PSRAM capacity: 2097152"),
            BOOT.replace(b"Supervision selected: IRQ", b"Supervision selected: SHADOW"),
            BOOT + b"rst:0x10 (RTCWDT_RTC_RESET)\n",
            BOOT.replace(b"Initialize: Ok", b"Initialize: Err"),
        ):
            with self.subTest(boot=boot[-100:]):
                transport = FakeTransport(boot=boot)
                with self.assertRaises(ValueError):
                    self.execute(transport)
                # If reset arrives in a subsequent read, the identity
                # challenge may be sent; never send an armed command.
                self.assertFalse(any(b"HIL RUN" in data for data in transport.writes))

    def test_wrong_identity_nonce_state_or_stale_response_blocks_run(self):
        for change in (
            lambda line: line.replace(RECORD["source_sha"], "0" * 40),
            lambda line: line.replace(RECORD["lock_sha256"], "0" * 64),
            lambda line: line.replace(RECORD["build_id"], "0" * 32),
            lambda line: line.replace(line.split()[3], "0" * 32),
            lambda line: line.replace("logic-normal", "logic-invert"),
            lambda line: line.replace("Idle", "Faulted"),
            lambda line: "rst:0x10 (RTCWDT_RTC_RESET)\n" + line,
            lambda line: "HIL/1 REJECT\n" + line,
            lambda line: line.rstrip("\n"),
            lambda line: "",
        ):
            with self.subTest(change=change):
                transport = FakeTransport(identity=change)
                with self.assertRaises(ValueError):
                    self.execute(transport)
                self.assertEqual(len(transport.writes), 1)
                self.assertIn(b"HIL IDENT", self.tx.getvalue())
                self.assertNotIn(b"HIL RUN", self.tx.getvalue())

    def test_operation_failure_preserves_evidence_and_never_retries(self):
        for change in (
            lambda text: text.replace("blocks: 30", "blocks: 29"),
            lambda text: text.replace("min_margin_us: 252", "min_margin_us: 0"),
            lambda text: text.replace("state=Faulted", "state=Idle"),
            lambda text: text.replace("Logic check is terminal; reset required\n", ""),
            lambda text: text.replace("HIL/1 BEGIN logic-normal", "HIL/1 BEGIN logic-invert"),
            lambda text: text.replace(" OK\n", " ERROR\n"),
            lambda text: text + "rst:0x10 (RTCWDT_RTC_RESET)\n",
            lambda text: text + "rst:0x10",
            lambda text: "",
        ):
            with self.subTest(change=change):
                transport = FakeTransport(run=change)
                with self.assertRaises(ValueError):
                    self.execute(transport)
                self.assertEqual(len(transport.writes), 2)
                self.assertIn(b"HIL/1 READY", self.rx.getvalue())

    def test_late_identity_cannot_authorize_run(self):
        transport = FakeTransport(identity_delay=2.1)
        with self.assertRaises(ValueError):
            self.execute(transport)
        self.assertEqual(len(transport.writes), 1)
        self.assertNotIn(b"HIL RUN", self.tx.getvalue())

    def test_disconnect_and_partial_write_stop(self):
        for transport, writes, exception in (
            (FakeTransport(identity=lambda _: None), 1, OSError),
            (FakeTransport(run=lambda _: None), 2, OSError),
            (FakeTransport(partial_write=True), 1, ValueError),
        ):
            with self.subTest(writes=writes, exception=exception):
                with self.assertRaises(exception):
                    self.execute(transport)
                self.assertEqual(len(transport.writes), writes)
                self.assertEqual(self.tx.getvalue(), b"".join(transport.writes))


if __name__ == "__main__":
    unittest.main()
