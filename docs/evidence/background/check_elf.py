#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Check critical background-example symbols in exact ELF readelf -W -s output.

This is a static placement screen, not proof of reachable calls, stack high
water, interrupt activation, absence of bias, or hardware timing.
"""

import argparse
import re
from pathlib import Path

IRAM = (0x40080000, 0x400A0000)
DRAM = (0x3FFAE000, 0x40000000)


def symbols(text):
    result = []
    for line in text.splitlines():
        match = re.match(
            r"\s*\d+:\s+([0-9a-fA-F]+)\s+(\d+)\s+\S+\s+\S+\s+\S+\s+\d+\s+(.+)$", line
        )
        if match:
            addr, size, name = match.groups()
            result.append((int(addr, 16), int(size), name))
    return result


def check(text, variant):
    table = symbols(text)
    reports = []

    def require(label, predicate, bounds, minimum=1):
        low, high = bounds
        matches = [(addr, size, name) for addr, size, name in table if predicate(name)]
        if (not matches or not all(low <= addr and addr + max(size, 1) <= high
                                   for addr, size, _ in matches)
                or not any(size >= minimum for _, size, _ in matches)):
            raise ValueError(f"missing or misplaced {label}: {matches}")
        reports.extend(f"{label}: {addr:#010x} size={size} {name}"
                       for addr, size, name in matches)

    def app(name):
        return lambda symbol: "background_demo" in symbol and name in symbol

    require("HAL level-4 handler", lambda n: n == "__naked_level_4_interrupt", IRAM, 0)
    require("APP startup wait", app("await_region"), IRAM)
    for name in ("STATE", "SAVED"):
        require("HAL " + name, lambda n: "cache_livelock" in n and name in n, DRAM)
    require("APP stack", app("APP_STACK"), DRAM, 16384)
    for name in ("DISPLAY", "REGION", "STARTED", "PEER_VERIFIED", "READY", "FAILED"):
        # Match complete Rust path component, not e.g. CLOCK_READY.
        require(name, lambda n: "background_demo" in n and f"{len(name)}{name}" in n, DRAM)
    if variant == "embassy":
        require("APP executor", app("APP_EXECUTOR"), DRAM)
        require("scheduler pender", lambda n: n == "__pender", IRAM, 0)
    return reports


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("variant", choices=("panel-off", "powered", "embassy"))
    parser.add_argument("symbols", type=Path)
    args = parser.parse_args()
    try:
        reports = check(args.symbols.read_text(), args.variant)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Placement rejected: {error}\n")
    print("\n".join(reports))
    print("Placement screen passed; call graph and on-device evidence still required.")


if __name__ == "__main__":
    main()
