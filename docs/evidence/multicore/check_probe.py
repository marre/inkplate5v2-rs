#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Validate one completed boot per log; report digital measurements only."""

import argparse
import json
import re
from pathlib import Path

ACTIVE = {"Stress", "Render", "Bounded", "Cpu", "Irq"}
RENDER_CHUNKS = 72
BOUNDED_CHUNKS = 720
BOUNDS = (24000, 60000, 120000, 240000, 480000)
STATS = r"chunks: (\d+), max_cycles: (\d+), histogram: \[([0-9, ]+)\]"
PRO = r"PRO passes=(\d+) elapsed_us=(\d+) stats=Stats \{ " + STATS + r" \}"
APP = r"APP passes=(\d+) chunks=(\d+) max_cycles=(\d+) histogram=\[([0-9, ]+)\]"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def one(pattern, text):
    matches = re.findall(pattern, text, re.MULTILINE)
    require(len(matches) == 1, f"expected one match for {pattern}, got {len(matches)}")
    return matches[0]


def stats(chunks, cycles, histogram, expected):
    chunks, cycles = int(chunks), int(cycles)
    histogram = [int(value) for value in histogram.split(",")]
    require(len(histogram) == 6 and sum(histogram) == chunks == expected, "histogram mismatch")
    require(chunks > 0 and cycles > 0, "missing measured work")
    last_bin = max(i for i, count in enumerate(histogram) if count)
    actual_bin = next((i for i, limit in enumerate(BOUNDS) if cycles <= limit), 5)
    require(last_bin == actual_bin, "maximum and histogram disagree")
    return {"chunks": chunks, "max_us": cycles / 240, "histogram": histogram}


def field(report, key):
    return int(one(r"\b" + key + r": (\d+)\b", report))


def parse(text):
    require("FAIL:" not in text, "firmware reported FAIL")
    require(text.count("Initialize:") == 1, "expected exactly one boot")
    one(r"Initialize: Ok\(\(\)\); state=Idle", text)
    one(r"Chip revision: 3\.1\b", text)
    one(r"Completed: operation_ok=true; reset required; no retry", text)
    mode, operation, irq, mapping = one(
        r"Mode=(Single|Idle|Stress|Render|Bounded|Cpu|Irq) operation=(Memory|Soak|Normal|Invert|Fixture|Deadline|Paced|PacedInvert) IRQ=(true|false) mapping=(Normal|Evenodd|LowHigh)", text
    )
    require((mode == "Single") == (mapping == "Normal"), "invalid core/mapping combination")
    one(r"PSRAM mode=" + mapping + r" capacity=4194304 requested=40MHz", text)
    one(r"GPIO dispatcher map=\d+/\d+ GPIO34 int_ena=0", text)
    episodes = int(one(r"APP observed HAL map episodes=(\d+)", text))
    gap, over20, over250 = map(int, one(
        r"PRO internal gap 1s: max_cycles=(\d+) over_20us=(\d+) over_250us=(\d+)", text
    ))
    require(over250 <= over20, "gap count mismatch")
    if mode == "Single":
        one(r"Audit: APP=false; Normal control", text)
        require(episodes == 0, "unexpected APP map evidence in control")
    else:
        split = "true/true" if mapping == "Evenodd" else "false/false"
        lowhigh = "true/true" if mapping == "LowHigh" else "false/false"
        masks = one(
            r"Audit: APP=true WDT=true stage0=1 level=true irq_enabled=true map=24/24 intenable=(0x[0-9a-f]+)/(0x[0-9a-f]+) split="
            + split + r" lowhigh=" + lowhigh + r" wdtconfig0=0x[0-9a-f]+", text
        )
        require(all(int(mask, 16) & (1 << 24) for mask in masks), "CPU int24 not enabled")
        one(r"TIMG1 stage0: prescale=1 hold=1600000", text)

    pro_passes, elapsed, chunks, max_cycles, hist = one(PRO, text)
    pro_passes, elapsed = int(pro_passes), int(elapsed)
    result = {
        "mode": mode, "operation": operation, "irq": irq == "true", "mapping": mapping,
        "pro_passes": pro_passes, "memory_elapsed_us": elapsed,
        "pro": stats(chunks, max_cycles, hist, pro_passes * 496),
        "gap_max_us": gap / 240, "gaps_over_20us": over20, "gaps_over_250us": over250,
        "handler_map_episodes": episodes, "warnings": [],
    }
    if mode != "Single" and episodes == 0:
        result["warnings"].append("Handler-service observation inconclusive: no complete sampled map episode")

    memory_progress = int(one(r"Memory peer progress=(\d+)", text))
    require((memory_progress > 0) == (mode in ACTIVE), "unexpected memory peer progress")
    if mode != "Single":
        app_passes, app_chunks, app_cycles, app_hist = one(APP, text)
        app_passes, app_chunks, app_cycles = map(int, (app_passes, app_chunks, app_cycles))
        work, shared, renders, render_cycles, irq_count, irq_cycles = map(int, one(
            r"APP work=(\d+) shared_checks=(\d+) renders=(\d+) render_max_cycles=(\d+) irq_count=(\d+) irq_max_cycles=(\d+)", text
        ))
        require(shared == app_passes > 0, "APP shared checks/pass mismatch")
        if mode in {"Idle", "Cpu", "Irq"}:
            require(app_passes == 1, "unexpected APP PSRAM passes")
        if mode == "Render":
            require(work == app_passes * RENDER_CHUNKS, "APP render progress/pass mismatch")
        elif mode == "Bounded":
            require(work == app_passes, "APP bounded chunk progress mismatch")
        elif mode in {"Idle", "Stress"}:
            require(work == app_passes, "APP progress/pass mismatch")
        else:
            require(work > app_passes, "no APP workload progress")
        require(
            renders == (app_passes if mode in {"Render", "Bounded"} else 0),
            "render count mismatch",
        )
        require(
            (render_cycles > 0) == (mode in {"Render", "Bounded"}),
            "render timing mismatch",
        )
        require(irq_count == (work - app_passes if mode == "Irq" else 0), "IRQ acknowledgement mismatch")
        require((0 < irq_cycles < 240000) if mode == "Irq" else irq_cycles == 0, "IRQ timing mismatch")
        if mode == "Bounded":
            require(app_chunks == 0 and app_cycles == 0, "unexpected bounded sweep stats")
            require(all(int(value) == 0 for value in app_hist.split(",")), "bounded sweep histogram")
        else:
            result["app"] = stats(app_chunks, app_cycles, app_hist, app_passes * 512)
        result.update(app_passes=app_passes, app_work=work, render_max_us=render_cycles / 240,
                      irq_count=irq_count, irq_max_us=irq_cycles / 240)

    windows = re.findall(
        r"SOAK window=(\d+) elapsed_us=(\d+) pro_passes=(\d+) app_delta=(\d+) stats=Stats \{ " + STATS + r" \}", text
    )
    if operation == "Soak":
        require(len(windows) == 60, "incomplete soak")
        last = 0
        previous_hist = [0] * 6
        previous_max = 0
        for expected, (number, duration, passes, delta, count, maximum, histogram) in enumerate(windows, 1):
            number, duration, passes, delta = map(int, (number, duration, passes, delta))
            require(number == expected and 5_000_000 <= duration < 30_000_000 and passes > last, "invalid soak window")
            require((delta > 0) == (mode in ACTIVE), "unexpected soak peer progress")
            report = stats(count, maximum, histogram, passes * 496)
            require(all(a >= b for a, b in zip(report["histogram"], previous_hist)), "nonmonotonic histogram")
            require(report["max_us"] >= previous_max, "nonmonotonic maximum")
            previous_hist, previous_max, last = report["histogram"], report["max_us"], passes
        require(last == pro_passes and report == result["pro"], "final soak totals mismatch")
        result["soak_windows"] = 60
    else:
        require(not windows and pro_passes == 8, "unexpected memory pass count")

    if operation in {"Paced", "PacedInvert"}:
        require(mode in {"Render", "Bounded"}, "paced operation requires render workload")
        progress = int(one(r"Operation peer progress=(\d+)", text))
        require(progress > 0, "unexpected operation peer progress")
        result["operation_elapsed_us"] = int(one(r"Operation elapsed_us=(\d+) state=Faulted", text))
        result["operation_peer_progress"] = progress
        paced = one(
            r"Paced: Ok\(ExplicitPacedReport \{ phases: (\d+), blocks: (\d+), windows: (\d+), "
            r"elapsed_us: (\d+), max_refill_us: (\d+), min_margin_us: (\d+), max_late_us: (\d+), "
            r"max_handoff_us: (\d+) \}\); wall_us=(\d+); frame_ok=true; shared_ok=true; "
            r"shared_final_ok=true; window_failed=false; sample_overflow=false",
            text,
        )
        phases, blocks, windows, active_us, max_refill, min_margin, max_late, max_handoff, wall_us = map(int, paced)
        require(phases > 0 and blocks == phases * 30 and windows > 0, "invalid paced report totals")
        require(active_us >= 60_000_000 and wall_us >= active_us, "paced duration below bound")
        require(0 < min_margin <= 1911 and max_refill <= 1911, "paced producer margin failed")
        require(max_late <= 20 and max_handoff <= 250, "paced launch/handoff guard failed")
        phase_lines = re.findall(
            r"PACED phase=(\d+) blocks=(\d+) elapsed_us=(\d+) max_refill_us=(\d+) min_margin_us=(\d+) "
            r"max_late_us=(\d+) max_handoff_us=(\d+) pads=([0-9a-f]{2})/([0-9a-f]{2})/([0-9a-f]{2})/([0-9a-f]{2})/([0-9a-f]{2})",
            text,
        )
        require(len(phase_lines) == phases, "paced phase sample count mismatch")
        phase_max_refill = phase_min_margin = phase_max_late = phase_max_handoff = 0
        phase_blocks = 0
        phase_total_us = 0
        for expected, line in enumerate(phase_lines):
            number, sample_blocks, phase_us, refill, margin, late, handoff = map(int, line[:7])
            pads = tuple(int(value, 16) for value in line[7:])
            require(number == expected and sample_blocks == 30 and phase_us > 0, "invalid paced phase")
            require(pads == (2, 2, 10, 10, 2), "paced pads mismatch")
            require(0 < margin <= 1911 and refill <= 1911, "paced phase producer margin failed")
            require(late <= 20 and handoff <= 250, "paced phase launch/handoff guard failed")
            phase_blocks += sample_blocks
            phase_total_us += phase_us
            phase_max_refill = max(phase_max_refill, refill)
            phase_min_margin = phase_min_margin or margin
            phase_min_margin = min(phase_min_margin, margin)
            phase_max_late = max(phase_max_late, late)
            phase_max_handoff = max(phase_max_handoff, handoff)
        require(phase_blocks == blocks, "paced block totals mismatch")
        require(phase_total_us <= active_us, "paced phase time exceeds active time")
        require(
            (phase_max_refill, phase_min_margin, phase_max_late, phase_max_handoff)
            == (max_refill, min_margin, max_late, max_handoff),
            "paced phase aggregates disagree with report",
        )
        app_windows = one(
            r"Paced APP windows=(\d+) stored_progress=\[([0-9, ]*)\] chunks_total=(\d+) chunks_per_s=(\d+)",
            text,
        )
        stored_windows, stored_progress, chunks_total = int(app_windows[0]), app_windows[1], int(app_windows[2])
        require(stored_windows == windows, "paced APP window count mismatch")
        deltas = [int(value) for value in stored_progress.split(",") if value.strip()]
        require(len(deltas) == min(windows, 16), "paced APP progress list mismatch")
        require(all(delta > 0 for delta in deltas), "APP made no progress in a paced window")
        require(sum(deltas) == chunks_total and chunks_total > 0, "paced APP chunks mismatch")
        require(progress >= chunks_total, "operation peer progress below window total")
        result["paced"] = {
            "phases": phases, "blocks": blocks, "windows": windows, "active_us": active_us,
            "max_refill_us": max_refill, "min_margin_us": min_margin,
            "max_late_us": max_late, "max_handoff_us": max_handoff,
            "app_chunks": chunks_total,
        }
    elif operation in {"Normal", "Invert", "Fixture", "Deadline"}:
        progress = int(one(r"Operation peer progress=(\d+)", text))
        require((progress > 0) == (mode in ACTIVE), "unexpected operation peer progress")
        result["operation_elapsed_us"] = int(one(r"Operation elapsed_us=(\d+) state=Faulted", text))
        result["operation_peer_progress"] = progress
        if operation in {"Normal", "Invert"}:
            report = one(r"Logic: Ok\((ExplicitLogicReport \{[^\n]+\})\)", text)
            for key, expected in (("idle_pads", 2), ("begin_pads", 2), ("vertical_pads", 10),
                                  ("handover_pads", 10), ("rows_pads", 2), ("second_begin_pads", 2), ("blocks", 30)):
                require(field(report, key) == expected, f"logic {key} mismatch")
            metrics = {key: field(report, key) for key in ("min_margin_us", "max_refill_us", "max_late_us", "max_handoff_us")}
            require(0 < metrics["min_margin_us"] <= 1911, "producer margin failed")
            require(metrics["max_late_us"] <= 20 and metrics["max_handoff_us"] <= 250, "launch/handoff guard failed")
            result["logic"] = metrics
        elif operation == "Fixture":
            require(irq == "true", "fixture without IRQ resources")
            report = one(r"Fixture: Ok\((PgoodFixtureReport \{[^\n]+\})\)", text)
            for key in ("transport_aborted", "transport_event_observed", "cleanup_verified"):
                one(r"\b" + key + r": true\b", report)
            result["fixture_edge_observe_us"] = [
                int(one(r"\b" + key + r"_edge_to_observe_cycles: Some\((\d+)\)", report)) / 240
                for key in ("low", "high")
            ]
        else:
            one(r"Deadline: Err\([^\n]*CycleRefill \{ frame: 0, block: 0, reason: ProducerLate,[^\n]*; verified=true", text)
            result["deadline_fixture"] = "expected producer rejection and verified digital cleanup"
    return result


def compare(results):
    for row in results:
        if row["mode"] == "Single" or "logic" not in row:
            continue
        baseline = [
            other["logic"]["min_margin_us"] for other in results
            if other["mode"] == "Single" and other["operation"] == row["operation"]
            and other["irq"] == row["irq"] and "logic" in other
        ]
        if baseline:
            row["margin_delta_vs_worst_single_us"] = row["logic"]["min_margin_us"] - min(baseline)
        else:
            row["warnings"].append("No matching single-core logic-only control supplied")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("logs", nargs="+", type=Path)
    args = parser.parse_args()
    results, errors = [], []
    for path in args.logs:
        try:
            row = parse(path.read_text(encoding="utf-8", errors="replace"))
            row["file"] = str(path)
            results.append(row)
        except (OSError, ValueError) as error:
            errors.append({"file": str(path), "error": str(error)})
    compare(results)
    print(json.dumps({"scope": "digital diagnostic logs only, not hardware qualification",
                      "results": results, "errors": errors}, indent=2))
    return bool(errors)


if __name__ == "__main__":
    raise SystemExit(main())
