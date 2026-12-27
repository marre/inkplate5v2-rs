#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Static placement gate for the exact multicore ELF; not a call-graph audit."""

import re
import sys
from pathlib import Path


def main():
    symbols = []
    for line in Path(sys.argv[1]).read_text().splitlines():
        match = re.match(r"\s*\d+:\s+([0-9a-fA-F]+)\s+(\d+)\s+\S+\s+\S+\s+\S+\s+\d+\s+(.+)$", line)
        if match:
            addr, size, name = match.groups()
            symbols.append((int(addr, 16), int(size), name))

    def check(label, predicate, low, high, min_size=1):
        matches = [(addr, size, name) for addr, size, name in symbols if predicate(name)]
        if not matches or not all(low <= addr and addr + max(size, 1) <= high for addr, size, _ in matches):
            raise SystemExit(f"missing or misplaced {label}: {matches}")
        if not any(size >= min_size for _, size, _ in matches):
            raise SystemExit(f"unexpected symbol size for {label}: {matches}")
        for addr, size, name in matches:
            print(f"{label}: {addr:#010x} size={size} {name}")

    iram = (0x40080000, 0x400A0000)
    dram = (0x3FFAE000, 0x40000000)
    check("HAL level-4 handler", lambda n: n == "__naked_level_4_interrupt", *iram, min_size=0)
    for name in ("await_region", "gap_probe", "observe_handler", "cpu_batch"):
        check(name, lambda n: "multicore_probe" in n and name in n, *iram)
    for name in ("STATE", "SAVED"):
        check("HAL " + name, lambda n: "cache_livelock" in n and name in n, *dram)
    check("APP stack", lambda n: "multicore_probe" in n and "APP_STACK" in n, *dram, min_size=8192)
    for name in ("REGION", "APP_PROGRESS"):
        check(name, lambda n: "multicore_probe" in n and name in n, *dram)
    print("Placement checks passed; inspect archived sections/symbols and reachable calls separately.")


if __name__ == "__main__":
    main()
