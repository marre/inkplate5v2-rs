#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Check one complete #90 serial capture. No device or optical qualification implied."""

import argparse
import json
import re
from pathlib import Path

FRAME_BYTES = 460_800
HALF = 2_097_152
CAPACITY = 4_194_304
PSRAM_BASE = 0x3F800000
CYCLES_PER_US = 240
HEADER = r"Background experiment: powered_build=(true|false), embassy_app=(true|false), revision=3\.1"
LAYOUT = (
    r"PSRAM handoff passed: 4 MiB auto, layout=Layout \{ mapping: (Evenodd|LowHigh), "
    r"second: (\d+) \} first=(0x[0-9a-f]+) second=(0x[0-9a-f]+)"
)
REQUEST = r"REQUEST id=(\d+) inverted=(true|false) render=(true|false)"
RESULT = r"RESULT id=(\d+) Ready address=(0x[0-9a-f]+) unchanged=true status=Idle"
APP = r"APP scan_ticks=(\d+) render_rows=(\d+) scan_max_gap_cycles=(\d+) app_max_gap_cycles=(\d+)"
VERDICT = r"VERDICT id=(\d+) accepted=true dropped_events=0 busy_rejects=0"
FIELDS = (
    "total_us power_up_us scan_us shutdown_us cycle_elapsed_us frames blocks "
    "max_refill_us max_late_us min_margin_us max_handoff_us transactions_total "
    "transactions_power_up transactions_arm transactions_arm_us transactions_setup "
    "transactions_spv transactions_rows transactions_settle transactions_rail_after "
    "transactions_disarm transactions_disarm_us transactions_shutdown"
).split()


def require(condition, message):
    if not condition:
        raise ValueError(message)


def one(pattern, text):
    matches = list(re.finditer(pattern, text, re.MULTILINE))
    require(len(matches) == 1, f"expected one {pattern}, found {len(matches)}")
    return matches[0]


def ordered(*matches):
    require(all(a.end() <= b.start() for a, b in zip(matches, matches[1:])),
            "evidence out of order")


def summary(text):
    match = one(r"^SUMMARY RefreshSummary \{ ([^{}\n]+) \}$", text)
    pairs = re.findall(r"(\w+): (\d+)", match[1])
    require(len(pairs) == len(FIELDS) and set(k for k, _ in pairs) == set(FIELDS),
            "missing, duplicate or unexpected summary fields")
    require(", ".join(f"{key}: {value}" for key, value in pairs) == match[1],
            "malformed summary")
    values = {key: int(value) for key, value in pairs}
    v = values
    require(v["frames"] == 58 and v["blocks"] == 319, "unexpected frame/block count")
    require(v["total_us"] == v["power_up_us"] + v["scan_us"] + v["shutdown_us"],
            "phase totals inconsistent")
    require(v["power_up_us"] > 0 and v["scan_us"] >= v["cycle_elapsed_us"] > 0
            and v["shutdown_us"] >= 500_000, "invalid phase duration")
    require(0 < v["max_refill_us"] < 1911 and v["min_margin_us"] > 0
            and v["max_late_us"] <= 20 and v["max_handoff_us"] <= 250,
            "refill/margin/late/handoff qualification screen failed")
    require(v["transactions_rows"] == v["transactions_settle"] == 0,
            "unexpected in-row/settle bus transactions")
    require(v["transactions_total"] > 0 and v["transactions_shutdown"] > 0,
            "missing bus evidence")
    return match, values


def parse(text, variant, mapping, placement, load=None):
    require(variant in ("bare", "embassy", "powered"), "unknown variant")
    require(mapping in ("Evenodd", "LowHigh") and placement in ("same", "split"),
            "unknown mapping or placement")
    require((variant == "powered") == (load in ("idle", "render")),
            "powered captures require an explicit load; panel-off captures do not")
    require(not any(marker in text for marker in
                    ("FAIL:", "FAILURE ", "panicked", "Invalid command", "Invalid mapping/placement")),
            "failure or rejected command in capture")
    require(text.count("Background experiment:") == text.count("Initialize:") == 1,
            "expected one complete boot")
    boot = one(HEADER, text)
    require(boot.groups() == (str(variant == "powered").lower(),
                              str(variant == "embassy").lower()), "wrong firmware variant")
    init = one(r"^Initialize: Ok\(\(\)\); state=Idle$", text)
    layout = one(LAYOUT, text)
    ordered(boot, init, layout)
    offset = FRAME_BYTES if placement == "same" else HALF
    actual, second, first_addr, second_addr = layout.groups()
    first_addr, second_addr = int(first_addr, 16), int(second_addr, 16)
    require(actual == mapping and int(second) == offset, "wrong selected layout")
    require(first_addr == PSRAM_BASE and second_addr == first_addr + offset
            and second_addr + FRAME_BYTES <= first_addr + CAPACITY
            and first_addr % 32 == second_addr % 32 == 0, "invalid frame placement")
    result = {"variant": variant, "mapping": mapping, "placement": placement,
              "addresses": [hex(first_addr), hex(second_addr)], "warnings": []}

    if variant != "powered":
        queue = one(r"^PANEL-OFF cross-core queue/cancel passed; worker never polled$", text)
        pro = one(r"^CLOCK PRO samples=(\d+) max_cycles=(\d+) backwards=false$", text)
        app = one(r"^CLOCK APP samples=(\d+) max_gap_cycles=(\d+)$", text)
        done = one(r"^PANEL-OFF clock probe passed; no scan$", text)
        ordered(layout, queue, pro, app, done)
        samples, maximum = map(int, pro.groups())
        polls, gap = map(int, app.groups())
        require(0 < samples <= 100_001 and maximum > 0 and polls >= 2 and gap > 0,
                "invalid clock or APP progress")
        result.update(pro_samples=samples, pro_max_us=maximum / CYCLES_PER_US,
                      app_samples=polls, app_max_gap_us=gap / CYCLES_PER_US)
        if variant == "embassy":
            heartbeat = one(r"^CLOCK EMBASSY independent_heartbeats=(\d+)$", text)
            ordered(app, heartbeat, done)
            require(int(heartbeat[1]) >= 2, "independent task did not progress")
            result["heartbeats"] = int(heartbeat[1])
        else:
            require("CLOCK EMBASSY" not in text, "unexpected Embassy task evidence")
        require(not re.search(r"^(REQUEST |RESULT |SUMMARY |EVENT |VERDICT |Commands: ARM REFRESH)", text, re.M),
                "panel-off capture contains powered-operation output")
        result["warnings"].append(
            "Clock microbenchmark only; no latency bound, scan or HAL activation proven. "
            "Compare matching bare/Embassy layouts and inspect #103 evidence.")
        return result

    require("PANEL-OFF " not in text and "CLOCK EMBASSY" not in text,
            "mixed panel-off/powered evidence")
    requests = list(re.finditer(r"^" + REQUEST + "$", text, re.M))
    require(len(requests) == 3 and layout.end() <= requests[0].start(),
            "need exactly three operations after startup")
    require(len(re.findall(r"^RESULT ", text, re.M)) == 3
            and len(re.findall(r"^SUMMARY ", text, re.M)) == 3
            and len(re.findall(r"^VERDICT ", text, re.M)) == 3
            and len(re.findall(r"^EVENT ", text, re.M)) == 6
            and len(re.findall(r"^APP scan_ticks=", text, re.M)) == 3,
            "unexpected or incomplete operation evidence")
    rows = []
    previous_id = 0
    for i, request in enumerate(requests):
        end = requests[i + 1].start() if i + 1 < len(requests) else len(text)
        block = text[request.end():end]
        operation_id, inverted, render = request.groups()
        operation_id = int(operation_id)
        require(operation_id > previous_id and inverted == ("true" if i == 1 else "false")
                and render == str(load == "render").lower(), "wrong operation sequence/load")
        previous_id = operation_id
        completion = one(RESULT, block)
        require(int(completion[1]) == operation_id and
                int(completion[2], 16) == [first_addr, second_addr][i % 2],
                "completion identity or alternating frame address mismatch")
        app = one(APP, block)
        ticks, render_rows, scan_gap, app_gap = map(int, app.groups())
        require(ticks >= 2 and 0 < scan_gap <= app_gap
                and render_rows == (4 * ticks if load == "render" else 0),
                "APP scan/render progress mismatch")
        report, values = summary(block)
        scan = one(r"^EVENT ScanComplete \{ id: OperationId\(" + str(operation_id) + r"\) \}$", block)
        ready = one(r"^EVENT Ready \{ id: OperationId\(" + str(operation_id) + r"\) \}$", block)
        verdict = one(VERDICT, block)
        require(int(verdict[1]) == operation_id, "verdict identity mismatch")
        ordered(completion, app, report, scan, ready, verdict)
        rows.append({"id": operation_id, "inverted": inverted == "true",
                     "render": render == "true", "scan_ticks": ticks, "render_rows": render_rows,
                     "scan_max_gap_us": scan_gap / CYCLES_PER_US,
                     "app_max_gap_us": app_gap / CYCLES_PER_US, "summary": values})
    result.update(load=load, operations=rows)
    result["warnings"].append(
        "Digital screen only; exact-build #103 qualification, operator authorization, "
        "same-build controls, stack evidence and visual acceptance remain separate.")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    parser.add_argument("--variant", choices=("bare", "embassy", "powered"), required=True)
    parser.add_argument("--mapping", choices=("Evenodd", "LowHigh"), required=True)
    parser.add_argument("--placement", choices=("same", "split"), required=True)
    parser.add_argument("--load", choices=("idle", "render"))
    args = parser.parse_args()
    try:
        # Normalize monitor CRLF, but keep the original file for evidence.
        report = parse(args.log.read_text(), args.variant, args.mapping, args.placement, args.load)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Evidence rejected: {error}\n")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
