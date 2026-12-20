# SPDX-License-Identifier: Apache-2.0
import unittest

from analyzer import Phase, cycle_witness, exposure, profiles, report, soldered


class AnalyzerTests(unittest.TestCase):
    def test_voltage_time_and_prefix(self):
        phases = [Phase(1, 10), Phase(1, 5), Phase(0, 2), Phase(2, 20), Phase(3, 3)]
        self.assertEqual(exposure(phases, (0, 3, -2, 1)), {
            "counts": [1, 2, 1, 1], "net_nv_s": 8, "absolute_nv_s": 88,
            "prefix_min_nv_s": 0, "prefix_max_nv_s": 45, "longest_polarity_us": 20,
        })

    def test_bad_inputs(self):
        for code, time in [(4, 1), (-1, 1), (0, 0), (0, -1), (True, 1)]:
            with self.assertRaises(ValueError):
                Phase(code, time)
        with self.assertRaises(ValueError):
            cycle_witness([[0, 1]])
        with self.assertRaises(ValueError):
            exposure([], (0, 1, -1))

    def test_cycle_theorem(self):
        self.assertIsNone(cycle_witness([[0, 3, 5], [-3, 0, 2], [-5, -2, 0]]))
        self.assertEqual(cycle_witness([[0, 3, 5], [-3, 0, 3], [-5, -3, 0]]),
                         ([0, 1, 2, 0], 1))
        self.assertEqual(cycle_witness([[0, 2], [-1, 0]]), ([0, 1, 0], 1))
        self.assertEqual(cycle_witness([[7]]), ([0, 0], 7))

    def test_actual_soldered_plan(self):
        clean, image, park = soldered()
        self.assertEqual(clean, [2] + [1]*11 + [0] + [2]*11 + [0] + [1]*11 + [0] + [2]*11)
        self.assertEqual(park, [3])
        self.assertEqual(image[0], [0, 0, 1, 1, 2, 1, 1, 1, 0])
        self.assertEqual(image[7], [0]*9)

    def test_profile_regression(self):
        r = report(1, 1, 1, (0, 1, -1, 0))
        expected = {
            "soldered-gray8": (58, [3, 1, 0, 3, 1, 1, -1, -1]),
            "fastepd-gray16-slow": (44, [8, 4, 4, 2, 2, 4, 3, 2, 4, 2, 1, 3, 0, 1, -1, -9]),
            "fastepd-gray16-fast": (28, [8, 4, 4, 2, 2, 4, 3, 2, 4, 2, 1, 3, 0, 1, -1, -9]),
            "fastepd-gray4-slow": (40, [6, 4, 1, -1]),
            "fastepd-gray4-fast": (24, [6, 4, 1, -1]),
            "fastepd-gray4-none": (8, [6, 4, -4, -6]),
        }
        for name, (frames, nets) in expected.items():
            with self.subTest(name=name):
                self.assertEqual(r[name]["frames"], frames)
                self.assertEqual([x["net_nv_s"] for x in r[name]["shades"]], nets)
                self.assertIsNotNone(r[name]["cycle_witness"])
        self.assertEqual(r["fastepd-gray16-white"]["worst_repeat_net_nv_s"], 17)
        self.assertEqual(r["fastepd-gray4-white"]["worst_repeat_net_nv_s"], 9)

    def test_different_hold_times(self):
        r = report(2, 5, 1, (0, 1, -1, 0))
        self.assertEqual(r["soldered-gray8"]["shades"][0]["net_nv_s"], 18)
        self.assertEqual(r["fastepd-gray16-fast"]["shades"][15]["net_nv_s"], -45)

    def test_all_profiles_keep_park(self):
        for name, clean, image, park in profiles():
            with self.subTest(name=name):
                self.assertEqual(park, [3] if name.startswith("soldered") else [0])
                self.assertTrue(all(len(row) == len(image[0]) for row in image))


if __name__ == "__main__":
    unittest.main()
