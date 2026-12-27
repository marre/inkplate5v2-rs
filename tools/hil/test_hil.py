#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
import unittest
from pathlib import Path
from hil import Capture


ROOT = Path(__file__).resolve().parents[2]
EVIDENCE = ROOT / "docs/evidence/async-display"
NORMAL = (EVIDENCE / "device-logic-normal.log").read_bytes()
INVERT = (EVIDENCE / "device-logic-invert.log").read_bytes()


def replay(data, case="logic-normal"):
    capture = Capture()
    for i in range(0, len(data), 13):
        capture.feed(data[i:i+13])
    return capture.finish(case)


class ReplayTests(unittest.TestCase):
    def test_fragmented_real_logs(self):
        for data, case in ((NORMAL, "logic-normal"), (INVERT, "logic-invert")):
            with self.subTest(case=case):
                result = replay(data, case)
                self.assertEqual(result["result"], "transcript_screen_passed")
                self.assertFalse(result["running_firmware_identity_verified"])

    def test_negative_evidence(self):
        for data in (
            NORMAL + b"rst:0x10 (RTCWDT_RTC_RESET),boot:0x12\n",
            NORMAL + b"[ 12.000] rst:0x10 (RTCWDT_RTC_RESET)\n",
            NORMAL + b"rst:0x10",
            NORMAL.replace(b"Logic check: Ok", b"rst:0x10 (RTCWDT_RTC_RESET)\nLogic check: Ok"),
            NORMAL.replace(b"min_margin_us: 252", b"min_margin_us: 0"),
            NORMAL.replace(b"blocks: 30", b"blocks: 29"),
            NORMAL.replace(b"state=Faulted", b"state=Idle"),
            NORMAL.replace(b"Logic check is terminal; reset required", b""),
            NORMAL.replace(b">>> ARM LOGIC NORMAL", b">>> ARM REFRESH NORMAL"),
            NORMAL.replace(b">>> ARM LOGIC NORMAL", b">>> ARM LOGIC NORMAL\n>>> ARM LOGIC NORMAL"),
            NORMAL.replace(b"Initialize: Ok", b"Initialize: Err"),
            NORMAL.replace(b"PSRAM capacity: 4194304", b"PSRAM capacity: 2097152"),
        ):
            with self.subTest(data=data[-150:]):
                with self.assertRaises(ValueError):
                    replay(data)

    def test_mismatched_case(self):
        with self.assertRaises(ValueError):
            replay(NORMAL, "logic-invert")

    def test_incomplete_line(self):
        with self.assertRaises(ValueError):
            replay(NORMAL.rstrip(b"\n"))

    def test_crlf(self):
        self.assertEqual(replay(NORMAL.replace(b"\n", b"\r\n"))["blocks"], 30)


if __name__ == "__main__":
    unittest.main()
