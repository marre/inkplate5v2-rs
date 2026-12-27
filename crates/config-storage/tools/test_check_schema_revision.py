# SPDX-License-Identifier: Apache-2.0
import unittest
from unittest.mock import patch

from check_schema_revision import check_new_schema, check_schema, find_base_schema

PROTO = """syntax = "proto3";
message StoredSettings {
    string ssid = 1;
    uint32 security = 3;
}
"""
LIB = """const MAX_STRING_BYTES: usize = 160;
const REVISION: u8 = 1;
"""
BUILD = """generator.configure(".", micropb_gen::Config::new().max_bytes(160));"""


class SchemaRevisionTests(unittest.TestCase):
    def check(self, proto=PROTO, lib=LIB, build=BUILD):
        return check_schema(PROTO, proto, LIB, lib, BUILD, build)

    def test_unchanged_and_comment_only(self):
        self.assertEqual(self.check()["changes"], [])
        commented = "// a comment\n" + PROTO
        self.assertEqual(self.check(proto=commented)["changes"], [])

    def test_additive_requires_revision_bump(self):
        added = PROTO.replace(
            "    uint32 security = 3;", "    uint32 security = 3;\n    string origin = 4;"
        )
        with self.assertRaises(ValueError):
            self.check(proto=added)
        report = self.check(proto=added, lib=LIB.replace("= 1;", "= 2;"))
        self.assertEqual(report["new_revision"], 2)
        self.assertEqual(report["changes"], ["added StoredSettings.4 string origin"])

    def test_removed_field_must_be_reserved(self):
        removed = PROTO.replace("    uint32 security = 3;\n", "")
        with self.assertRaises(ValueError):
            self.check(proto=removed, lib=LIB.replace("= 1;", "= 2;"))
        reserved = removed.replace("{\n", "{\n    reserved 3;\n", 1)
        report = self.check(proto=reserved, lib=LIB.replace("= 1;", "= 2;"))
        self.assertIn("reserved StoredSettings.3 (security)", report["changes"])
        with self.assertRaises(ValueError):
            self.check(proto=reserved)

    def test_retired_tag_cannot_be_reused(self):
        retired = PROTO.replace("    uint32 security = 3;", "    reserved 3;\n    uint32 security = 3;")
        with self.assertRaises(ValueError):
            self.check(proto=retired, lib=LIB.replace("= 1;", "= 2;"))
        old_retired = PROTO.replace("    uint32 security = 3;", "    reserved 3;")
        new_reused = old_retired.replace("{\n", "{\n    string other = 3;\n", 1)
        with self.assertRaises(ValueError):
            check_schema(
                old_retired, new_reused,
                LIB.replace("= 1;", "= 2;"), LIB.replace("= 1;", "= 3;"),
                BUILD, BUILD,
            )

    def test_type_or_name_change_rejected(self):
        for changed in (
            PROTO.replace("uint32 security", "int64 security"),
            PROTO.replace("security = 3", "different = 3"),
        ):
            with self.assertRaises(ValueError):
                self.check(proto=changed, lib=LIB.replace("= 1;", "= 2;"))

    def test_duplicate_or_nonpositive_field_rejected(self):
        duplicate = PROTO.replace(
            "    uint32 security = 3;",
            "    uint32 security = 3;\n    uint32 security = 3;",
        )
        with self.assertRaises(ValueError):
            self.check(proto=duplicate)
        with self.assertRaises(ValueError):
            self.check(proto=PROTO.replace("= 3;", "= 0;"))

    def test_cardinality_change_rejected(self):
        for changed in (
            PROTO.replace("string ssid", "optional string ssid"),
            PROTO.replace("string ssid", "repeated string ssid"),
        ):
            with self.assertRaises(ValueError):
                self.check(proto=changed)
            with self.assertRaises(ValueError):
                self.check(proto=changed, lib=LIB.replace("= 1;", "= 2;"))
        optional = PROTO.replace("string ssid", "optional string ssid")
        repeated = PROTO.replace("string ssid", "repeated string ssid")
        with self.assertRaises(ValueError):
            check_schema(optional, repeated, LIB, LIB.replace("= 1;", "= 2;"), BUILD, BUILD)

    def test_retired_reservation_cannot_be_removed(self):
        old_retired = PROTO.replace("    uint32 security = 3;", "    reserved 3;")
        new_removed = PROTO.replace("    uint32 security = 3;\n", "")
        with self.assertRaises(ValueError):
            check_schema(old_retired, new_removed, LIB, LIB, BUILD, BUILD)
        with self.assertRaises(ValueError):
            check_schema(
                old_retired,
                new_removed,
                LIB,
                LIB.replace("= 1;", "= 2;"),
                BUILD,
                BUILD,
            )

    def test_capacity_change_requires_bump(self):
        bigger = BUILD.replace("160", "192")
        with self.assertRaises(ValueError):
            self.check(build=bigger)
        with self.assertRaises(ValueError):
            self.check(build=bigger, lib=LIB.replace("= 1;", "= 2;"))
        lib = LIB.replace("160", "192")
        with self.assertRaises(ValueError):
            check_schema(PROTO, PROTO, LIB, lib, BUILD, bigger)
        with self.assertRaises(ValueError):
            self.check(lib=LIB.replace("160", "192"))

    def test_revision_drop_rejected(self):
        with self.assertRaises(ValueError):
            self.check(lib=LIB.replace("= 1;", "= 0;"))

    def test_relocated_schema_uses_legacy_base(self):
        with patch("check_schema_revision.git_show_optional", side_effect=[None, PROTO]) as show:
            self.assertEqual(find_base_schema(".", "base", "crates/config-storage"), ("apps/config-storage", PROTO))
            self.assertEqual(show.call_count, 2)
        with patch("check_schema_revision.git_show_optional", return_value=PROTO) as show:
            self.assertEqual(find_base_schema(".", "base", "crates/config-storage"), ("crates/config-storage", PROTO))
            self.assertEqual(show.call_count, 1)

    def test_new_schema(self):
        report = check_new_schema(PROTO, LIB, BUILD)
        self.assertIsNone(report["old_revision"])
        self.assertEqual(report["new_revision"], 1)
        with self.assertRaises(ValueError):
            check_new_schema(PROTO, LIB.replace("= 1;", "= 0;"), BUILD)
        with self.assertRaises(ValueError):
            check_new_schema(PROTO, LIB.replace("160", "192"), BUILD)
        with self.assertRaises(ValueError):
            check_new_schema("syntax = \"proto3\";", LIB, BUILD)


if __name__ == "__main__":
    unittest.main()
