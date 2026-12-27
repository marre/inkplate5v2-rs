# SPDX-License-Identifier: Apache-2.0
import unittest

from check_probe import compare, parse


SINGLE = """Initialize: Ok(()); state=Idle
Chip revision: 3.1
Mode=Single operation=Memory IRQ=true mapping=Normal
PSRAM mode=Normal capacity=4194304 requested=40MHz
GPIO dispatcher map=1/1 GPIO34 int_ena=0
Audit: APP=false; Normal control
APP observed HAL map episodes=0
PRO internal gap 1s: max_cycles=240 over_20us=0 over_250us=0
Memory peer progress=0
PRO passes=8 elapsed_us=1000000 stats=Stats { chunks: 3968, max_cycles: 24000, histogram: [3968, 0, 0, 0, 0, 0] }
Completed: operation_ok=true; reset required; no retry
"""

DUAL = SINGLE.replace("Single operation=Memory IRQ=true mapping=Normal", "Stress operation=Memory IRQ=true mapping=Evenodd").replace(
    "PSRAM mode=Normal", "PSRAM mode=Evenodd"
).replace(
    "Audit: APP=false; Normal control",
    "Audit: APP=true WDT=true stage0=1 level=true irq_enabled=true map=24/24 intenable=0x1000000/0x1000000 split=true/true lowhigh=false/false wdtconfig0=0x1234\nTIMG1 stage0: prescale=1 hold=1600000"
).replace("episodes=0", "episodes=8").replace("Memory peer progress=0", "Memory peer progress=5").replace(
    "Completed:", "APP work=6 shared_checks=6 renders=0 render_max_cycles=0 irq_count=0 irq_max_cycles=0\n"
    "APP passes=6 chunks=3072 max_cycles=24000 histogram=[3072, 0, 0, 0, 0, 0]\nCompleted:"
)

LOGIC = """Operation peer progress=3
Logic: Ok(ExplicitLogicReport { idle_pads: 2, begin_pads: 2, vertical_pads: 10, handover_pads: 10, rows_pads: 2, second_begin_pads: 2, blocks: 30, max_refill_us: 1560, min_margin_us: 220, max_late_us: 1, max_handoff_us: 193 })
Operation elapsed_us=800000 state=Faulted
"""


class ProbeLogTests(unittest.TestCase):
    def test_control_and_dual(self):
        self.assertEqual(parse(SINGLE)["pro"]["chunks"], 3968)
        row = parse(DUAL)
        self.assertEqual(row["app_passes"], 6)
        self.assertEqual(row["handler_map_episodes"], 8)
        self.assertTrue(parse(DUAL.replace("episodes=8", "episodes=0"))["warnings"])

    def test_reject_incomplete_or_corrupt(self):
        for log in (
            SINGLE.replace("operation_ok=true", "operation_ok=false"),
            SINGLE.replace("capacity=4194304", "capacity=2097152"),
            SINGLE.replace("Chip revision: 3.1", "Chip revision: 1.1"),
            SINGLE.replace("chunks: 3968", "chunks: 3967"),
            SINGLE.replace("max_cycles: 24000", "max_cycles: 24001"),
            SINGLE + SINGLE,
            DUAL.replace("map=24/24", "map=24/16"),
            DUAL.replace("Memory peer progress=5", "Memory peer progress=0"),
            DUAL.replace("shared_checks=6", "shared_checks=5"),
        ):
            with self.subTest(log=log):
                with self.assertRaises(ValueError):
                    parse(log)

    def test_logic_and_baseline(self):
        dual = DUAL.replace("operation=Memory", "operation=Normal").replace("Completed:", LOGIC + "Completed:")
        single = SINGLE.replace("operation=Memory", "operation=Normal").replace(
            "Completed:", LOGIC.replace("progress=3", "progress=0").replace("margin_us: 220", "margin_us: 249") + "Completed:"
        )
        results = [parse(single), parse(dual)]
        compare(results)
        self.assertEqual(results[1]["margin_delta_vs_worst_single_us"], -29)
        for bad in ("min_margin_us: 0", "min_margin_us: 18446744073709551615"):
            with self.assertRaises(ValueError):
                parse(dual.replace("min_margin_us: 220", bad))

    def test_render_progress_units(self):
        render = DUAL.replace("Mode=Stress", "Mode=Render").replace(
            "APP work=6 shared_checks=6 renders=0 render_max_cycles=0",
            "APP work=432 shared_checks=6 renders=6 render_max_cycles=24000",
        )
        row = parse(render)
        self.assertEqual(row["app_work"], 432)
        for bad in (
            render.replace("APP work=432", "APP work=431"),
            render.replace("renders=6", "renders=5"),
            render.replace("render_max_cycles=24000", "render_max_cycles=0"),
        ):
            with self.subTest(log=bad):
                with self.assertRaises(ValueError):
                    parse(bad)

    def test_bounded_mode_progress_units(self):
        bounded = DUAL.replace("Mode=Stress", "Mode=Bounded").replace(
            "APP work=6 shared_checks=6 renders=0 render_max_cycles=0",
            "APP work=6 shared_checks=6 renders=6 render_max_cycles=24000",
        ).replace(
            "APP passes=6 chunks=3072 max_cycles=24000 histogram=[3072, 0, 0, 0, 0, 0]",
            "APP passes=6 chunks=0 max_cycles=0 histogram=[0, 0, 0, 0, 0, 0]",
        )
        row = parse(bounded)
        self.assertEqual(row["app_work"], 6)
        for bad in (
            bounded.replace("APP work=6", "APP work=5"),
            bounded.replace("shared_checks=6", "shared_checks=5"),
            bounded.replace("chunks=0 max_cycles=0", "chunks=1 max_cycles=24000"),
        ):
            with self.subTest(log=bad):
                with self.assertRaises(ValueError):
                    parse(bad)

    def test_fault_fixtures(self):
        deadline = DUAL.replace("operation=Memory", "operation=Deadline").replace(
            "Completed:",
            "Operation peer progress=1\nDeadline: Err(ExplicitLogicFailure(Some(Transport { primary: Explicit(CycleRefill { frame: 0, block: 0, reason: ProducerLate, link_us: 2510 }), cleanup: verified }))); verified=true\nOperation elapsed_us=600000 state=Faulted\nCompleted:"
        )
        self.assertIn("deadline_fixture", parse(deadline))
        with self.assertRaises(ValueError):
            parse(deadline.replace("verified=true", "verified=false"))
        with self.assertRaises(ValueError):
            parse(deadline.replace("ProducerLate", "Stall"))
        fixture = DUAL.replace("operation=Memory", "operation=Fixture").replace(
            "Completed:",
            "Operation peer progress=1\nFixture: Ok(PgoodFixtureReport { low_edge_to_observe_cycles: Some(2400), high_edge_to_observe_cycles: Some(4800), transport_aborted: true, transport_event_observed: true, cleanup_verified: true })\nOperation elapsed_us=700000 state=Faulted\nCompleted:"
        )
        self.assertEqual(parse(fixture)["fixture_edge_observe_us"], [10, 20])
        with self.assertRaises(ValueError):
            parse(fixture.replace("cleanup_verified: true", "cleanup_verified: false"))

    def test_paced_report_and_phase_lines(self):
        render = DUAL.replace("Mode=Stress", "Mode=Render").replace(
            "APP work=6 shared_checks=6 renders=0 render_max_cycles=0",
            "APP work=432 shared_checks=6 renders=6 render_max_cycles=24000",
        ).replace("operation=Memory", "operation=Paced")
        report = (
            "Operation peer progress=864\n"
            "Paced: Ok(ExplicitPacedReport { phases: 2, blocks: 60, windows: 12, elapsed_us: 60000000, "
            "max_refill_us: 1620, min_margin_us: 250, max_late_us: 1, max_handoff_us: 194 }); "
            "wall_us=60500000; frame_ok=true; shared_ok=true; shared_final_ok=true; "
            "window_failed=false; sample_overflow=false\n"
            "Paced APP windows=12 stored_progress=[72, 72, 72, 72, 72, 72, 72, 72, 72, 72, 72, 72] "
            "chunks_total=864 chunks_per_s=14\n"
            "PACED phase=0 blocks=30 elapsed_us=30000000 max_refill_us=1600 min_margin_us=260 "
            "max_late_us=1 max_handoff_us=190 pads=02/02/0a/0a/02\n"
            "PACED phase=1 blocks=30 elapsed_us=30000000 max_refill_us=1620 min_margin_us=250 "
            "max_late_us=1 max_handoff_us=194 pads=02/02/0a/0a/02\n"
            "Operation elapsed_us=60500000 state=Faulted\n"
        )
        log = render.replace("Completed:", report + "Completed:")
        row = parse(log)
        self.assertEqual(row["paced"]["phases"], 2)
        self.assertEqual(row["paced"]["app_chunks"], 864)
        for bad in (
            report.replace("phases: 2", "phases: 3"),
            report.replace("min_margin_us: 250", "min_margin_us: 0"),
            report.replace("pads=02/02/0a/0a/02", "pads=02/02/0a/0a/0a"),
            report.replace("chunks_total=864", "chunks_total=863"),
            report.replace("window_failed=false", "window_failed=true"),
        ):
            with self.subTest(log=bad):
                with self.assertRaises(ValueError):
                    parse(log.replace(report, bad))

    def test_paced_more_than_two_phases(self):
        render = DUAL.replace("Mode=Stress", "Mode=Render").replace(
            "APP work=6 shared_checks=6 renders=0 render_max_cycles=0",
            "APP work=432 shared_checks=6 renders=6 render_max_cycles=24000",
        ).replace("operation=Memory", "operation=Paced")
        report = (
            "Operation peer progress=864\n"
            "Paced: Ok(ExplicitPacedReport { phases: 3, blocks: 90, windows: 12, elapsed_us: 60000000, "
            "max_refill_us: 1620, min_margin_us: 250, max_late_us: 2, max_handoff_us: 194 }); "
            "wall_us=60500000; frame_ok=true; shared_ok=true; shared_final_ok=true; "
            "window_failed=false; sample_overflow=false\n"
            "Paced APP windows=12 stored_progress=[72, 72, 72, 72, 72, 72, 72, 72, 72, 72, 72, 72] "
            "chunks_total=864 chunks_per_s=14\n"
            "PACED phase=0 blocks=30 elapsed_us=20000000 max_refill_us=1600 min_margin_us=260 "
            "max_late_us=1 max_handoff_us=190 pads=02/02/0a/0a/02\n"
            "PACED phase=1 blocks=30 elapsed_us=20000000 max_refill_us=1620 min_margin_us=250 "
            "max_late_us=2 max_handoff_us=194 pads=02/02/0a/0a/02\n"
            "PACED phase=2 blocks=30 elapsed_us=20000000 max_refill_us=1610 min_margin_us=255 "
            "max_late_us=1 max_handoff_us=191 pads=02/02/0a/0a/02\n"
            "Operation elapsed_us=60500000 state=Faulted\n"
        )
        log = render.replace("Completed:", report + "Completed:")
        self.assertEqual(parse(log)["paced"]["blocks"], 90)
        with self.assertRaises(ValueError):
            parse(log.replace("blocks: 90", "blocks: 91"))

    def test_soak_requires_all_windows(self):
        lines = []
        for i in range(1, 61):
            chunks = i * 496
            lines.append(f"SOAK window={i} elapsed_us=5000000 pro_passes={i} app_delta=0 stats=Stats {{ chunks: {chunks}, max_cycles: 24000, histogram: [{chunks}, 0, 0, 0, 0, 0] }}")
        log = SINGLE.replace("operation=Memory", "operation=Soak").replace(
            "PRO passes=8 elapsed_us=1000000 stats=Stats { chunks: 3968, max_cycles: 24000, histogram: [3968, 0, 0, 0, 0, 0] }",
            "\n".join(lines) + "\nPRO passes=60 elapsed_us=300000000 stats=Stats { chunks: 29760, max_cycles: 24000, histogram: [29760, 0, 0, 0, 0, 0] }",
        )
        self.assertEqual(parse(log)["soak_windows"], 60)
        with self.assertRaises(ValueError):
            parse(log.replace(lines[-1], ""))


if __name__ == "__main__":
    unittest.main()
