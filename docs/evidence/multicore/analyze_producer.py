#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Analyze panel-off producer profile logs; no hardware qualification implied."""

import argparse
import json
import math
import re
from pathlib import Path

CPU_MHZ = 240
BLOCK_US = 1911
SAMPLE = re.compile(
    r"^PRODUCER detail=(\d) repeat=(\d+) block=(\d+) "
    r"psram_read=(\d+) psram_warm=(\d+) encode=(\d+) sram_write=(\d+) "
    r"descriptor=(\d+) handoff=(\d+) fill_total=(\d+) producer_total=(\d+) "
    r"dma_wait=(\d+) stall=(\d+) cache_stall=(\d+)$",
    re.MULTILINE,
)
FIELDS = (
    "psram_read", "psram_warm", "cache_stall", "encode", "sram_write",
    "descriptor", "handoff", "descriptor_handoff", "fill_total",
    "producer_total", "dma_wait", "stall",
)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def one(pattern, text):
    matches = re.findall(pattern, text, re.MULTILINE)
    require(len(matches) == 1, f"expected one match for {pattern}, got {len(matches)}")
    return matches[0]


def percentile(values, pct):
    require(values, "empty sample set")
    ordered = sorted(values)
    rank = max(1, math.ceil(pct / 100 * len(ordered)))
    return ordered[rank - 1]


def cycles_to_us(cycles):
    return cycles / CPU_MHZ


def summarize(values):
    return {
        "count": len(values),
        "mean_us": round(cycles_to_us(sum(values) / len(values)), 2),
        "max_us": round(cycles_to_us(max(values)), 2),
        "p50_us": round(cycles_to_us(percentile(values, 50)), 2),
        "p90_us": round(cycles_to_us(percentile(values, 90)), 2),
        "p95_us": round(cycles_to_us(percentile(values, 95)), 2),
        "p99_us": round(cycles_to_us(percentile(values, 99)), 2),
    }


def slow_sequences(samples, metric, threshold_us):
    threshold = threshold_us * CPU_MHZ
    per_repeat = {}
    for sample in samples:
        per_repeat.setdefault(sample["repeat"], []).append(sample)
    sequences = []
    for repeat, rows in sorted(per_repeat.items()):
        rows.sort(key=lambda row: row["block"])
        run = []
        for row in rows:
            if row[metric] > threshold:
                run.append(row["block"])
            elif run:
                sequences.append({"repeat": repeat, "start_block": run[0], "length": len(run)})
                run = []
        if run:
            sequences.append({"repeat": repeat, "start_block": run[0], "length": len(run)})
    return {
        "metric": metric,
        "threshold_us": threshold_us,
        "count": len(sequences),
        "longest_blocks": max((item["length"] for item in sequences), default=0),
        "sequences": sequences,
    }


def parse(text, threshold_us=BLOCK_US):
    require("FAIL:" not in text, "firmware reported FAIL")
    one(r"^Completed: operation_ok=true; reset required; no retry$", text)
    reported = int(one(r"^Producer profile: Ok\((\d+)\)$", text))
    require(text.count("Initialize:") == 1, "expected exactly one boot")
    one(r"^Initialize: Ok\(\(\)\); state=Idle$", text)
    mode, irq, mapping = one(
        r"^Mode=(Single|Idle|Stress|Render|Cpu|Irq) operation=Producer IRQ=(true|false) mapping=(Normal|Evenodd|LowHigh)$",
        text,
    )
    require((mode == "Single") == (mapping == "Normal"), "invalid mode/mapping combination")
    samples = []
    for match in SAMPLE.finditer(text):
        values = [int(value) for value in match.groups()]
        detail, repeat, block, *cycles = values
        (
            psram_read, psram_warm, encode, sram_write, descriptor, handoff,
            fill_total, producer_total, dma_wait, stall, cache_stall,
        ) = cycles
        require(producer_total == fill_total + descriptor + handoff, "producer total mismatch")
        if detail:
            require(
                fill_total >= psram_read + psram_warm + encode + sram_write,
                "fill phase total exceeds fill wall time",
            )
            require(cache_stall == max(0, psram_read - psram_warm), "cache stall mismatch")
            accounted = (
                psram_read + psram_warm + encode + sram_write + descriptor + handoff
            )
            require(stall == max(0, producer_total - accounted), "stall mismatch")
        else:
            require(
                psram_read == psram_warm == encode == sram_write == stall == cache_stall == 0,
                "raw control contains detailed phase fields",
            )
        samples.append({
            "detail": bool(detail),
            "repeat": repeat,
            "block": block,
            "psram_read": psram_read,
            "psram_warm": psram_warm,
            "cache_stall": cache_stall,
            "encode": encode,
            "sram_write": sram_write,
            "descriptor": descriptor,
            "handoff": handoff,
            "descriptor_handoff": descriptor + handoff,
            "fill_total": fill_total,
            "producer_total": producer_total,
            "dma_wait": dma_wait,
            "stall": stall,
        })
    require(
        len(samples) == reported,
        f"parsed {len(samples)} samples but firmware reported {reported}",
    )
    require(reported % 30 == 0, f"reported sample count {reported} is not whole blocks")
    repeat_count = reported // 30
    require(
        repeat_count == 12,
        f"expected six detailed/raw pairs (12 repeats), got {repeat_count}",
    )
    expected_repeats = list(range(repeat_count))
    detailed = [sample for sample in samples if sample["detail"]]
    raw = [sample for sample in samples if not sample["detail"]]
    require(detailed and raw, "missing detailed or raw samples")
    require(
        sorted({sample["repeat"] for sample in samples}) == expected_repeats,
        "missing or unexpected repetitions",
    )
    for repeat in expected_repeats:
        blocks = sorted(
            sample["block"] for sample in samples if sample["repeat"] == repeat
        )
        require(blocks == list(range(30)), f"incomplete repeat {repeat}")
    for pair in range(repeat_count // 2):
        first, second = 2 * pair, 2 * pair + 1
        flags = [
            {sample["detail"] for sample in samples if sample["repeat"] == repeat}
            for repeat in (first, second)
        ]
        require(all(len(flag) == 1 for flag in flags), f"mixed repeat pair {pair}")
        require(flags[0] != flags[1], f"unpaired repetitions {first}/{second}")
    require(
        len(detailed) * 2 == reported and len(raw) * 2 == reported,
        "detailed/raw sample counts are unbalanced",
    )

    report = {
        "mode": mode,
        "irq": irq == "true",
        "mapping": mapping,
        "samples": {"detail": len(detailed), "raw": len(raw)},
        "detail": {field: summarize([row[field] for row in detailed]) for field in FIELDS},
        "raw": {
            field: summarize([row[field] for row in raw])
            for field in ("fill_total", "producer_total", "dma_wait")
        },
        "slow_sequences": {
            "raw_producer_total": slow_sequences(raw, "producer_total", threshold_us),
            "raw_fill_total": slow_sequences(raw, "fill_total", threshold_us),
            "detail_producer_total": slow_sequences(detailed, "producer_total", threshold_us),
            "detail_fill_total": slow_sequences(detailed, "fill_total", threshold_us),
        },
    }
    detail_total = report["detail"]["producer_total"]["mean_us"]
    raw_total = report["raw"]["producer_total"]["mean_us"]
    detail_fill = report["detail"]["fill_total"]["mean_us"]
    raw_fill = report["raw"]["fill_total"]["mean_us"]
    report["instrumentation_overhead_us"] = {
        "producer_total": round(detail_total - raw_total, 2),
        "producer_total_percent": round((detail_total - raw_total) / raw_total * 100, 2),
        "fill_total": round(detail_fill - raw_fill, 2),
        "fill_total_percent": round((detail_fill - raw_fill) / raw_fill * 100, 2),
        "warm_control": report["detail"]["psram_warm"]["mean_us"],
        "residual_stall": report["detail"]["stall"]["mean_us"],
    }
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("logs", nargs="+", type=Path)
    parser.add_argument("--threshold-us", type=float, default=BLOCK_US)
    args = parser.parse_args()
    results = []
    errors = []
    for path in args.logs:
        try:
            row = parse(path.read_text(encoding="utf-8", errors="replace"), args.threshold_us)
            row["file"] = str(path)
            results.append(row)
        except (OSError, ValueError) as error:
            errors.append({"file": str(path), "error": str(error)})
    print(json.dumps({"scope": "diagnostic producer timing only, not hardware qualification",
                      "results": results, "errors": errors}, indent=2))
    return bool(errors)


if __name__ == "__main__":
    raise SystemExit(main())
