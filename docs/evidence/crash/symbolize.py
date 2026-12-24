#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Offline symbolization of explicitly selected, normalized ESP32 PCs."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import struct
import subprocess

MAX_PCS = 10
SHA256 = re.compile(r"[0-9a-fA-F]{64}")
PC = re.compile(r"0x[0-9a-fA-F]{8}")


def checked_pcs(values):
    if not 1 <= len(values) <= MAX_PCS:
        raise ValueError(f"expected 1..{MAX_PCS} PCs")
    if any(not PC.fullmatch(value) for value in values):
        raise ValueError("PCs must be normalized 32-bit hex (0x12345678)")
    # Reject zero and window-encoded return addresses. Do not mask/adjust
    # captures here; caller must identify the PC semantics.
    if any(not 0x40000000 <= int(value, 16) < 0x80000000 for value in values):
        raise ValueError("PC outside normalized Xtensa code-address domain")
    return [value.lower() for value in values]


def verify_elf(path, expected):
    if not SHA256.fullmatch(expected):
        raise ValueError("expected SHA-256 must contain exactly 64 hex digits")
    with path.open("rb") as stream:
        header = stream.read(52)
        # ELF32, little-endian, current ELF version, executable, EM_XTENSA.
        if (len(header) != 52 or header[:7] != b"\x7fELF\x01\x01\x01"
                or struct.unpack_from("<HHI", header, 16) != (2, 94, 1)
                or struct.unpack_from("<H", header, 40)[0] != 52):
            raise ValueError("expected a linked little-endian ELF32 Xtensa executable")
        digest = hashlib.sha256(header)
        while chunk := stream.read(64 * 1024):
            digest.update(chunk)
    actual = digest.hexdigest()
    if actual != expected.lower():
        raise ValueError("ELF SHA-256 mismatch; use the exact archived executable")
    return actual


def symbolize(path, expected, values, addr2line):
    pcs = checked_pcs(values)
    digest = verify_elf(path, expected)
    frames = []
    for pc in pcs:
        output = subprocess.run(
            [addr2line, "-e", str(path.resolve()), "-f", "-C", "-i", pc],
            check=True, capture_output=True, text=True, timeout=5,
        ).stdout.strip()
        if not output:
            raise ValueError("addr2line returned no output")
        # A ROM PC or a stripped ELF may be unresolved; preserve that
        # result. Symbolization is diagnostic, not validation of a trace.
        frames.append({"pc": pc, "symbolization": output})
    return {"elf_sha256": digest, "frames": frames,
            "note": "Recorded PCs only; unresolved symbols and missing/corrupt frames are possible."}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--elf", required=True, type=Path)
    parser.add_argument("--sha256", required=True, help="hash from independent build evidence")
    parser.add_argument("--addr2line", default="xtensa-esp32-elf-addr2line",
                        help="trusted local Xtensa-compatible addr2line executable")
    parser.add_argument("pc", nargs="+", help="already normalized instruction PCs")
    args = parser.parse_args()
    try:
        result = symbolize(args.elf, args.sha256, args.pc, args.addr2line)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Symbolization failed: {error}\n")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
