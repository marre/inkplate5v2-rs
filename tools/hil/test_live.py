# SPDX-License-Identifier: Apache-2.0
import io
import os
import pty
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import live
from hil_session import FIXTURE, SELECT, run_session
from test_hil import EVIDENCE
from test_hil_session import BOOT, ELF, LOCK, RECORD, FakeTransport, evidence


class LiveTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.args = SimpleNamespace(elf=ELF, lock=LOCK, out=Path(tmp.name),
                                    mode="IRQ", fixture=False)

    def test_linux_adapter_and_exclusive_open(self):
        master, slave = pty.openpty()
        self.addCleanup(os.close, master)
        self.addCleanup(os.close, slave)
        path = Path(os.ttyname(slave))
        with live.attach(path, path.stat().st_rdev) as port:
            self.assertEqual(port.read(1, .001), b"")
            os.write(master, b"\x00\r\n")
            self.assertEqual(port.read(32, .1), b"\x00\r\n")
            self.assertEqual(port.write(b"hello\n", .1), 6)
            self.assertEqual(os.read(master, 32), b"hello\n")
            with self.assertRaises(OSError):
                with live.attach(path, path.stat().st_rdev):
                    self.fail("duplicate owner")

    def test_plan_and_dry_run(self):
        self.assertEqual(live.plan("invert", False, "IRQ")[0]["case"], "logic-invert")
        self.assertEqual(live.plan("", False, "IRQ")[-1]["status"], "skipped")
        with self.assertRaises(ValueError):
            live.plan("refresh", True, "IRQ")
        for action in ("plan", "list", "run", "flash"):
            with patch("sys.argv", ["live", action, "--dry-run"]), patch("live.reserve") as lock, \
                    patch("live.flash") as flash, patch("sys.stdout", io.StringIO()):
                live.main()
                lock.assert_not_called()
                flash.assert_not_called()

    def test_suite_stops_with_raw_evidence(self):
        serial = FakeTransport(identity=lambda line: line.replace("Idle", "Faulted"))
        serial.pending.clear()

        def boot(_):
            return "BOOT"

        original = serial.read
        def read(size, timeout):
            if timeout == 0:
                serial.pending.extend(BOOT)
                return b""
            return original(size, timeout)
        serial.read = read
        results = {"tests": live.plan("", False, "IRQ")}
        with self.assertRaisesRegex(ValueError, "identity"):
            live.suite(self.args, results, RECORD, serial, boot)
        self.assertEqual([x["status"] for x in results["tests"]], ["failed", "planned", "skipped"])
        self.assertEqual(len(serial.writes), 1)
        self.assertIn(b"Faulted", (self.args.out / "logic-normal.rx").read_bytes())
        self.assertEqual((self.args.out / "logic-normal.tx").read_bytes(), serial.writes[0])

    def execute(self, serial, case, **kwargs):
        return run_session(case, RECORD, ELF, LOCK, serial, io.BytesIO(), io.BytesIO(),
                           confirmed_isolated_fresh_boot=True, confirmed_exclusive_access=True,
                           clock=serial.now, **kwargs)

    def test_fixture_confirmation_and_cleanup(self):
        _, lines = evidence((EVIDENCE / "device-fixture.log").read_bytes())
        serial = FakeTransport()
        with self.assertRaises(ValueError):
            self.execute(serial, FIXTURE, supervision="IRQ")
        self.assertFalse(serial.writes)
        for valid in (True, False):
            def report(text):
                return "\n".join([text.splitlines()[0], *lines, text.splitlines()[-1], ""]).replace(
                    "cleanup_verified: true", "cleanup_verified: " + str(valid).lower())
            serial = FakeTransport(run=report)
            if valid:
                self.assertTrue(self.execute(serial, FIXTURE, fixture=True, supervision="IRQ")["cleanup_verified"])
            else:
                with self.assertRaisesRegex(ValueError, "fixture evidence"):
                    self.execute(serial, FIXTURE, fixture=True, supervision="IRQ")

    def test_polled_boot_selection(self):
        first, rest = BOOT.split((SELECT + "\n").encode())
        serial = FakeTransport(first + (SELECT + "\n").encode())
        write = serial.write
        def select_mode(data, timeout):
            if data == b"INIT POLLED\n":
                serial.pending.extend(rest.replace(b"selected: IRQ", b"selected: POLLED"))
                return len(data)
            return write(data, timeout)
        serial.write = select_mode
        self.assertEqual(self.execute(serial, "logic-normal", supervision="POLLED")["supervision"], "POLLED")

    @patch("live.subprocess.check_output", return_value="espflash 4.7.0")
    @patch("live.subprocess.run")
    def test_factory_only(self, run, version):
        self.args.table = self.args.out / "table"
        self.args.table.write_bytes(b"stock")
        port = self.args.table
        results = {"device": port.stat().st_rdev}
        with self.assertRaisesRegex(ValueError, "table"):
            live.flash(self.args, port, results)
        run.assert_not_called()
        def execute(cmd, **kwargs):
            if cmd[1] == "save-image":
                Path(cmd[-1]).write_bytes(b"application")
        run.side_effect = execute
        with patch("live.TABLE_SHA", live.digest(self.args.table)):
            live.flash(self.args, port, results)
        self.assertEqual([c.args[0][1] for c in run.call_args_list], ["save-image", "write-bin"])
        cmd = run.call_args.args[0]
        self.assertEqual(cmd[-2], "0x10000")
        self.assertIn("no-reset-no-stub", cmd)
        self.assertNotIn("--monitor", cmd)
