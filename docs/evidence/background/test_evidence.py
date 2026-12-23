# SPDX-License-Identifier: Apache-2.0
"""Synthetic captures, never device evidence."""

import unittest
from check_background import FIELDS, parse
from check_elf import check


def startup(variant="bare", mapping="Evenodd", placement="same"):
    offset = 460800 if placement == "same" else 2097152
    return (
        f"Background experiment: powered_build={str(variant == 'powered').lower()}, "
        f"embassy_app={str(variant == 'embassy').lower()}, revision=3.1\n"
        "Initialize: Ok(()); state=Idle\n"
        f"PSRAM handoff passed: 4 MiB auto, layout=Layout {{ mapping: {mapping}, "
        f"second: {offset} }} first=0x3f800000 second={0x3f800000 + offset:#x}\n"
    )


def panel_off(variant="bare", mapping="Evenodd", placement="same"):
    return startup(variant, mapping, placement) + (
        "PANEL-OFF cross-core queue/cancel passed; worker never polled\n"
        "CLOCK PRO samples=99000 max_cycles=2400 backwards=false\n"
        "CLOCK APP samples=998 max_gap_cycles=250000\n"
        + ("CLOCK EMBASSY independent_heartbeats=950\n" if variant == "embassy" else "")
        + "PANEL-OFF clock probe passed; no scan\n"
    )


def powered(load="render"):
    text = startup("powered", "LowHigh", "split")
    values = dict.fromkeys(FIELDS, 0)
    values.update(total_us=2296800, power_up_us=94500, scan_us=1493300,
                  shutdown_us=709000, cycle_elapsed_us=1493293, frames=58, blocks=319,
                  max_refill_us=1592, max_late_us=1, min_margin_us=250,
                  max_handoff_us=171, transactions_total=1071, transactions_shutdown=395)
    report = ", ".join(f"{key}: {value}" for key, value in values.items())
    for i in range(3):
        operation_id = i + 1
        address = 0x3F800000 + (2097152 if i == 1 else 0)
        text += (
            f"REQUEST id={operation_id} inverted={str(i == 1).lower()} render={str(load == 'render').lower()}\n"
            f"RESULT id={operation_id} Ready address={address:#x} unchanged=true status=Idle\n"
            f"APP scan_ticks=1000 render_rows={4000 if load == 'render' else 0} "
            "scan_max_gap_cycles=300000 app_max_gap_cycles=400000\n"
            f"SUMMARY RefreshSummary {{ {report} }}\n"
            f"EVENT ScanComplete {{ id: OperationId({operation_id}) }}\n"
            f"EVENT Ready {{ id: OperationId({operation_id}) }}\n"
            f"VERDICT id={operation_id} accepted=true dropped_events=0 busy_rejects=0\n"
        )
    return text


class SerialTests(unittest.TestCase):
    def test_panel_off_matrix(self):
        for variant in ("bare", "embassy"):
            for mapping in ("Evenodd", "LowHigh"):
                for placement in ("same", "split"):
                    with self.subTest(variant=variant, mapping=mapping, placement=placement):
                        result = parse(panel_off(variant, mapping, placement), variant, mapping, placement)
                        self.assertEqual(result["pro_max_us"], 10)

    def test_reject_panel_off(self):
        good = panel_off("embassy", "LowHigh", "split")
        for bad in (
            good + good,
            good.replace("backwards=false", "backwards=true"),
            good.replace("heartbeats=950", "heartbeats=0"),
            good.replace("0x3fa00000", "0x3f800020"),
            good.replace("worker never polled", "worker polled"),
            good.replace("state=Idle", "state=Faulted"),
            good.replace("revision=3.1", "revision=3.0"),
            good.replace("embassy_app=true", "embassy_app=false"),
            good.replace("PANEL-OFF clock probe passed; no scan", ""),
            good + "RESULT id=1 Ready\n",
            good + "FAIL: later fault\n",
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                parse(bad, "embassy", "LowHigh", "split")

    def test_powered_both_loads(self):
        for load in ("idle", "render"):
            self.assertEqual(len(parse(powered(load), "powered", "LowHigh", "split", load)["operations"]), 3)

    def test_reject_powered(self):
        good = powered()
        for bad in (
            good.replace("max_refill_us: 1592", "max_refill_us: 1911"),
            good.replace("min_margin_us: 250", "min_margin_us: 0"),
            good.replace("max_late_us: 1", "max_late_us: 21"),
            good.replace("max_handoff_us: 171", "max_handoff_us: 251"),
            good.replace("frames: 58", "frames: 57"),
            good.replace("transactions_rows: 0", "transactions_rows: 1"),
            good.replace("render_rows=4000", "render_rows=0"),
            good.replace("unchanged=true", "unchanged=false"),
            good.replace("dropped_events=0", "dropped_events=1"),
            good.replace("address=0x3fa00000", "address=0x3f800000"),
            good.replace("id=2 inverted=true", "id=2 inverted=false"),
            good.replace("EVENT Ready { id: OperationId(2) }", ""),
            good.replace("VERDICT id=3 accepted=true", "VERDICT id=3 accepted=false"),
            good.rsplit("REQUEST id=3", 1)[0],
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                parse(bad, "powered", "LowHigh", "split", "render")


class ElfTests(unittest.TestCase):
    def fixture(self):
        entries = [
            (0x40081000, 0, "__naked_level_4_interrupt"),
            (0x40081100, 32, "_ZN15background_demo12await_region17h123E"),
            (0x3FFB0000, 52, "_ZN14cache_livelock5STATE17h123E"),
            (0x3FFB0040, 64, "_ZN14cache_livelock5SAVED17h123E"),
            (0x3FFB1000, 16384, "_ZN15background_demo9APP_STACK17h123E"),
            (0x3FFB6000, 2300, "_ZN15background_demo7DISPLAY17h123E"),
        ]
        for i, name in enumerate(("REGION", "STARTED", "PEER_VERIFIED", "READY", "FAILED")):
            entries.append((0x3FFB7000 + i * 4, 4, f"_ZN15background_demo{len(name)}{name}17h123E"))
        entries += [(0x3FFB7100, 32, "_ZN15background_demo12APP_EXECUTOR17h123E"),
                    (0x40081200, 16, "__pender")]
        return "\n".join(f"{i}: {addr:08x} {size} OBJECT LOCAL DEFAULT 4 {name}"
                         for i, (addr, size, name) in enumerate(entries))

    def test_placement(self):
        for variant in ("panel-off", "powered", "embassy"):
            self.assertTrue(check(self.fixture(), variant))

    def test_reject_placement(self):
        good = self.fixture()
        for bad in (good.replace("40081100", "400d1100"),
                    good.replace("3ffb1000 16384", "3ffb1000 8000"),
                    good.replace("3ffb6000", "3f800000"),
                    good.replace("40081200", "400d1200"),
                    good.replace("5READY", "5OTHER")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                check(bad, "embassy")


if __name__ == "__main__":
    unittest.main()
