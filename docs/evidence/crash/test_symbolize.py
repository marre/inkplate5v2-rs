# SPDX-License-Identifier: Apache-2.0
import hashlib
import io
from pathlib import Path
import struct
import subprocess
import unittest
from unittest.mock import patch

import symbolize


def elf_data(machine=94):
    header = bytearray(52)
    header[:7] = b"\x7fELF\x01\x01\x01"
    struct.pack_into("<HHI", header, 16, 2, machine, 1)
    struct.pack_into("<H", header, 40, 52)
    return bytes(header) + b"synthetic payload"


class SymbolizeTests(unittest.TestCase):
    def setUp(self):
        self.data = elf_data()
        self.digest = hashlib.sha256(self.data).hexdigest()
        self.path = Path("fake.elf")

    def test_hash_and_machine(self):
        with patch.object(Path, "open", return_value=io.BytesIO(self.data)):
            self.assertEqual(symbolize.verify_elf(self.path, self.digest), self.digest)
        with patch.object(Path, "open", return_value=io.BytesIO(self.data)):
            with self.assertRaisesRegex(ValueError, "mismatch"):
                symbolize.verify_elf(self.path, "0" * 64)
        wrong = elf_data(62)
        with patch.object(Path, "open", return_value=io.BytesIO(wrong)):
            with self.assertRaisesRegex(ValueError, "Xtensa"):
                symbolize.verify_elf(self.path, hashlib.sha256(wrong).hexdigest())

    def test_input_validation(self):
        for pcs in ([], ["0x40080000"] * 11, ["0x80080000"], ["0x00000000"],
                    ["0x4008000"], ["--help"]):
            with self.subTest(pcs=pcs), self.assertRaises(ValueError):
                symbolize.checked_pcs(pcs)
        self.assertEqual(symbolize.checked_pcs(["0x40080ABC"]), ["0x40080abc"])

    def test_exact_address_and_unknown_symbols(self):
        with patch.object(Path, "open", return_value=io.BytesIO(self.data)), \
                patch.object(subprocess, "run") as run:
            run.side_effect = [
                subprocess.CompletedProcess([], 0, "inner\nmain.rs:7\ncaller\nmain.rs:11\n"),
                subprocess.CompletedProcess([], 0, "??\n??:0\n"),
            ]
            report = symbolize.symbolize(self.path, self.digest,
                                         ["0x40080000", "0x40090000"], "test-addr2line")
            self.assertEqual(report["frames"][1]["symbolization"], "??\n??:0")
            self.assertEqual(run.call_args_list[0].args[0][-1], "0x40080000")
            self.assertEqual(run.call_args_list[1].args[0][-1], "0x40090000")
            self.assertEqual(run.call_args_list[0].kwargs["timeout"], 5)

    def test_wrong_hash_never_invokes_tool(self):
        with patch.object(Path, "open", return_value=io.BytesIO(self.data)), \
                patch.object(subprocess, "run") as run:
            with self.assertRaises(ValueError):
                symbolize.symbolize(self.path, "0" * 64, ["0x40080000"], "test")
            run.assert_not_called()

    def test_timeout_not_hidden(self):
        with patch.object(Path, "open", return_value=io.BytesIO(self.data)), \
                patch.object(subprocess, "run", side_effect=subprocess.TimeoutExpired("test", 5)):
            with self.assertRaises(subprocess.TimeoutExpired):
                symbolize.symbolize(self.path, self.digest, ["0x40080000"], "test")


if __name__ == "__main__":
    unittest.main()
