# SPDX-License-Identifier: Apache-2.0
import unittest

from analyze_producer import parse

HEADER = """Initialize: Ok(()); state=Idle
Mode=Single operation=Producer IRQ=true mapping=Normal
Completed: operation_ok=true; reset required; no retry
Producer profile: Ok(60)
"""


def sample(detail, repeat, block, slow=False):
    if detail:
        if slow:
            psram, warm, enc, wr = 400000, 10000, 80000, 10000
        else:
            psram, warm, enc, wr = 200000, 10000, 80000, 10000
        fill = psram + warm + enc + wr
        desc, handoff = 50, 50
        total = fill + desc + handoff
        stall = 0
        cache = psram - warm
    else:
        psram = warm = enc = wr = stall = cache = 0
        fill = 190000
        desc, handoff = 50, 50
        total = fill + desc + handoff
    return (
        f"PRODUCER detail={int(detail)} repeat={repeat} block={block} "
        f"psram_read={psram} psram_warm={warm} encode={enc} sram_write={wr} "
        f"descriptor={desc} handoff={handoff} fill_total={fill} "
        f"producer_total={total} dma_wait=460000 stall={stall} cache_stall={cache}"
    )


def log():
    lines = []
    for block in range(30):
        lines.append(sample(True, 0, block, slow=5 <= block <= 7))
        lines.append(sample(False, 1, block))
    return HEADER + "\n".join(lines) + "\n"


class ProducerAnalysisTests(unittest.TestCase):
    def test_parse_stats_sequences_and_overhead(self):
        row = parse(log())
        self.assertEqual(row["samples"], {"detail": 30, "raw": 30})
        self.assertEqual(row["detail"]["psram_read"]["count"], 30)
        self.assertEqual(row["detail"]["encode"]["mean_us"], round(80000 / 240, 2))
        sequences = row["slow_sequences"]["detail_producer_total"]
        self.assertEqual(sequences["count"], 1)
        self.assertEqual(sequences["longest_blocks"], 3)
        self.assertEqual(sequences["sequences"][0]["start_block"], 5)
        self.assertEqual(row["slow_sequences"]["raw_producer_total"]["count"], 0)
        self.assertGreater(row["instrumentation_overhead_us"]["producer_total"], 0)

    def test_reject_incomplete_or_inconsistent(self):
        good = log()
        for bad in (
            good.replace("operation_ok=true", "operation_ok=false"),
            good.replace("PRODUCER detail=1 repeat=0 block=29", "PRODUCER detail=1 repeat=0 block=28"),
            good.replace("psram_read=200000", "psram_read=200001", 1),
            good.replace("cache_stall=190000", "cache_stall=1", 1),
            good.replace("Mode=Single", "Mode=Stress"),
            "\n".join(line for line in good.splitlines() if "detail=0" not in line),
            good.replace("repeat=1", "repeat=2"),
        ):
            with self.subTest(log=bad[:80]):
                with self.assertRaises(ValueError):
                    parse(bad)


if __name__ == "__main__":
    unittest.main()
