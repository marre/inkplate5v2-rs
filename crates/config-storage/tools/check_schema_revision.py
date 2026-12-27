#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Guard the private config-storage schema against unversioned changes."""

import argparse
import re
import subprocess
import sys
from pathlib import Path

FIELD_RE = re.compile(
    r"^(?:(optional|repeated)\s+)?([A-Za-z_][\w.]*)\s+([A-Za-z_]\w*)\s*=\s*(\d+)\s*;$"
)
RESERVED_RE = re.compile(r"^reserved\s+(.+?);$")
BLOCK_RE = re.compile(r"^(message|enum)\s+([A-Za-z_]\w*)\s*\{$")
REVISION_RE = re.compile(r"const\s+REVISION:\s*u8\s*=\s*(\d+)\s*;")
MAX_BYTES_RE = re.compile(r"max_bytes\(\s*(\d+)\s*\)")
MAX_STRING_RE = re.compile(r"const\s+MAX_STRING_BYTES:\s*usize\s*=\s*(\d+)\s*;")


def parse_reserved(items):
    numbers = set()
    for part in items.split(","):
        part = part.strip()
        if " to " in part:
            low, high = (int(value) for value in part.split(" to ", 1))
            if low > high:
                raise ValueError(f"invalid reserved range: {part}")
            numbers.update(range(low, high + 1))
        elif part:
            numbers.add(int(part))
    return numbers


def parse_schema(text):
    fields = {}
    reserved = {}
    block = None
    depth = 0
    for raw in text.splitlines():
        line = raw.split("//", 1)[0].strip()
        if not line:
            continue
        for statement in line.split(";"):
            statement = statement.strip()
            if not statement:
                continue
            if statement.endswith("{"):
                match = BLOCK_RE.fullmatch(statement)
                if not match:
                    raise ValueError(f"unsupported block: {statement}")
                kind, block = match.groups()
                depth = 1
                reserved.setdefault(block, set())
                continue
            if statement == "}":
                block = None
                depth = 0
                continue
            if block is None:
                continue
            statement += ";"
            match = FIELD_RE.fullmatch(statement)
            if match:
                cardinality, field_type, name, number = match.groups()
                field_type = f"{cardinality} {field_type}" if cardinality else field_type
                number = int(number)
                if number <= 0:
                    raise ValueError(f"invalid field number {number}")
                key = (block, number)
                if key in fields:
                    raise ValueError(f"duplicate field number {block}.{number}")
                fields[key] = (field_type, name)
                continue
            match = RESERVED_RE.fullmatch(statement)
            if match:
                reserved[block].update(parse_reserved(match.group(1)))
                continue
            raise ValueError(f"unsupported statement in {block}: {statement}")
    if depth != 0:
        raise ValueError("unbalanced schema blocks")
    return fields, reserved


def extract_value(pattern, text, label):
    match = pattern.search(text)
    if not match:
        raise ValueError(f"missing {label}")
    return int(match.group(1))


def check_schema(old_schema, new_schema, old_lib, new_lib, old_build=None, new_build=None):
    old_fields, old_reserved = parse_schema(old_schema)
    new_fields, new_reserved = parse_schema(new_schema)
    changes = []
    for key, old_value in old_fields.items():
        new_value = new_fields.get(key)
        if new_value is None:
            if key[1] not in new_reserved.get(key[0], set()):
                raise ValueError(
                    f"removed field {key[0]}.{key[1]} ({old_value[1]}) must be reserved"
                )
            changes.append(f"reserved {key[0]}.{key[1]} ({old_value[1]})")
        elif new_value != old_value:
            raise ValueError(
                f"field {key[0]}.{key[1]} changed from {old_value} to {new_value}; "
                "use a new field/reserved tag instead"
            )
    for key, (field_type, name) in new_fields.items():
        if key in old_fields:
            continue
        if key[1] in new_reserved.get(key[0], set()):
            raise ValueError(f"field {key[0]}.{key[1]} uses a reserved tag")
        if key[1] in old_reserved.get(key[0], set()):
            raise ValueError(f"field {key[0]}.{key[1]} reuses a retired tag")
        changes.append(f"added {key[0]}.{key[1]} {field_type} {name}")
    for block, numbers in new_reserved.items():
        used = {number for (owner, number) in new_fields if owner == block}
        if numbers & used:
            raise ValueError(f"reserved tag also used as field in {block}")
    for block, numbers in old_reserved.items():
        for number in numbers:
            if (block, number) in new_fields:
                raise ValueError(f"field {block}.{number} reuses a retired tag")
        missing = sorted(numbers - new_reserved.get(block, set()))
        if missing:
            raise ValueError(
                f"retired reserved tags removed from {block}: {missing}"
            )

    old_revision = extract_value(REVISION_RE, old_lib, "old REVISION")
    new_revision = extract_value(REVISION_RE, new_lib, "new REVISION")
    if new_revision < old_revision:
        raise ValueError("REVISION decreased")
    capacity_changed = False
    if old_build is not None and new_build is not None:
        old_max = extract_value(MAX_BYTES_RE, old_build, "old max_bytes")
        new_max = extract_value(MAX_BYTES_RE, new_build, "new max_bytes")
        if old_max != new_max:
            capacity_changed = True
            changes.append(f"max_bytes {old_max} -> {new_max}")
    old_string = extract_value(MAX_STRING_RE, old_lib, "old MAX_STRING_BYTES")
    new_string = extract_value(MAX_STRING_RE, new_lib, "new MAX_STRING_BYTES")
    if old_string != new_string:
        capacity_changed = True
        changes.append(f"MAX_STRING_BYTES {old_string} -> {new_string}")
    if new_build is not None and new_string != extract_value(
        MAX_BYTES_RE, new_build, "current max_bytes"
    ):
        raise ValueError("MAX_STRING_BYTES differs from micropb max_bytes")
    semantic_change = bool(changes)
    if (semantic_change or capacity_changed) and new_revision <= old_revision:
        raise ValueError(
            f"schema/capacity changed ({'; '.join(changes)}) without increasing REVISION "
            f"({old_revision} -> {new_revision})"
        )
    return {"old_revision": old_revision, "new_revision": new_revision, "changes": changes}


def git_show(repo, revision, path):
    return subprocess.check_output(
        ["git", "-C", str(repo), "show", f"{revision}:{path}"], text=True
    )


def git_show_optional(repo, revision, path):
    try:
        return git_show(repo, revision, path)
    except subprocess.CalledProcessError:
        return None


def find_base_schema(repo, revision, app):
    schema = git_show_optional(repo, revision, f"{app}/proto/settings.proto")
    # Compare against the original location when reviewing the relocation.
    # Do not silently treat an existing schema as a brand-new one.
    if schema is None and app == "crates/config-storage":
        legacy = "apps/config-storage"
        schema = git_show_optional(repo, revision, f"{legacy}/proto/settings.proto")
        if schema is not None:
            return legacy, schema
    return app, schema


def check_new_schema(schema, lib, build):
    fields, reserved = parse_schema(schema)
    if not fields:
        raise ValueError("new schema has no fields")
    revision = extract_value(REVISION_RE, lib, "REVISION")
    if revision == 0:
        raise ValueError("REVISION must be positive")
    max_bytes = extract_value(MAX_BYTES_RE, build, "max_bytes")
    max_string = extract_value(MAX_STRING_RE, lib, "MAX_STRING_BYTES")
    if max_bytes != max_string:
        raise ValueError("MAX_STRING_BYTES differs from micropb max_bytes")
    changes = [f"new schema block {block} with {sum(1 for b, _ in fields if b == block)} fields" for block in sorted(reserved)]
    return {"old_revision": None, "new_revision": revision, "changes": changes}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=Path("."))
    parser.add_argument("--base", required=True)
    parser.add_argument("--head", default="HEAD")
    parser.add_argument("--app", default="crates/config-storage")
    args = parser.parse_args()
    app = args.app.rstrip("/")
    try:
        base_app, old_schema = find_base_schema(args.repo, args.base, app)
        head_schema = git_show(args.repo, args.head, f"{app}/proto/settings.proto")
        if old_schema is None:
            report = check_new_schema(
                head_schema,
                git_show(args.repo, args.head, f"{app}/src/lib.rs"),
                git_show(args.repo, args.head, f"{app}/build.rs"),
            )
        else:
            report = check_schema(
                old_schema,
                head_schema,
                git_show(args.repo, args.base, f"{base_app}/src/lib.rs"),
                git_show(args.repo, args.head, f"{app}/src/lib.rs"),
                git_show(args.repo, args.base, f"{base_app}/build.rs"),
                git_show(args.repo, args.head, f"{app}/build.rs"),
            )
    except (subprocess.CalledProcessError, ValueError) as error:
        print(f"schema revision guard rejected: {error}", file=sys.stderr)
        return 1
    if report["old_revision"] is None:
        print(
            f"schema revision guard passed: new schema REVISION {report['new_revision']}; "
            f"changes={report['changes']}"
        )
    else:
        print(
            f"schema revision guard passed: REVISION {report['old_revision']} -> "
            f"{report['new_revision']}; changes={report['changes']}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
