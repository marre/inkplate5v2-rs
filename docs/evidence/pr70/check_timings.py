# SPDX-License-Identifier: Apache-2.0
"""Check PR #70 CSV measurements against the adjacent UART logs."""

import csv
from pathlib import Path
import re


def fields(record):
    return dict(item.split(": ", 1) for item in record.split(", "))


def check(directory, metadata_keys):
    with (directory / "timings.csv").open(newline="") as file:
        rows = list(csv.DictReader(file))
    logs = sorted(directory.glob("*.log"))
    if not logs or {r["run"] for r in rows} != {log.stem for log in logs}:
        raise ValueError(f"{directory}: run names differ")
    for log in logs:
        serial = log.read_text()
        # Scope the metadata to StreamReport. EncoderTrial.two_stage_us is
        # unrelated to the one-time input copy in StreamReport.stage_us.
        header = serial.split("StreamReport { ", 1)[1].split(", trials: [", 1)[0]
        meta = fields(header)
        metadata = {k: meta[k] for k in metadata_keys if k in meta}
        trials = re.findall(r"StreamTrial \{ ([^}]+) \}", serial)
        expected = [dict(run=log.stem, **metadata, **fields(t)) for t in trials]
        actual = [r for r in rows if r["run"] == log.stem]
        if len({(r["kind"], r["rows_per_block"]) for r in expected}) != 21 or actual != expected:
            raise ValueError(f"{log}: missing trials or mismatched CSV")
    print(f"{directory.name}: {len(rows)} trials verified")


if __name__ == "__main__":
    root = Path(__file__).resolve().parent
    check(root, ("stage_us", "compact_prepare_us"))
    check(root / "compact", ("stage_us", "compact_prepare_us"))
    check(root / "word", ("input", "stage_us", "compact_prepare_us"))
    check(root / "encoder-closeout", ("input", "stage_us", "compact_prepare_us"))
