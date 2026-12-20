# SPDX-License-Identifier: Apache-2.0
"""Host-only exposure model. No hardware access or qualification claims."""
import argparse
from dataclasses import dataclass
import json
from pathlib import Path
import re

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
# Code 1 darkens, 2 lightens. This is a sign convention, not a measured rail.
DEFAULT_MV = (0, 15000, -15000, 0)


@dataclass(frozen=True)
class Phase:
    code: int
    duration_us: int

    def __post_init__(self):
        if type(self.code) is not int or not 0 <= self.code <= 3:
            raise ValueError("invalid drive code")
        if type(self.duration_us) is not int or self.duration_us <= 0:
            raise ValueError("duration must be a positive integer in us")


def exposure(phases, mv=DEFAULT_MV):
    """Integer mV*us (= nV*s), including each modeled hold interval."""
    if len(mv) != 4 or any(type(v) is not int for v in mv):
        raise ValueError("four integer signed voltages required")
    counts = [0] * 4
    net = absolute = low = high = 0
    run = longest = last_sign = 0
    for phase in phases:
        counts[phase.code] += 1
        v = mv[phase.code]
        impulse = v * phase.duration_us
        net += impulse
        absolute += abs(impulse)
        low, high = min(low, net), max(high, net)
        sign = (v > 0) - (v < 0)
        run = (run if sign == last_sign else 0) + phase.duration_us if sign else 0
        longest = max(longest, run)
        last_sign = sign
    return dict(counts=counts, net_nv_s=net, absolute_nv_s=absolute,
                prefix_min_nv_s=low, prefix_max_nv_s=high,
                longest_polarity_us=longest)


def cycle_witness(weights):
    """Complete directed graph, memoryless exact integer edge weights.
    Return a nonzero closed walk (vertices, weight), or None.
    A root potential proves every closed walk telescopes iff no witness.
    """
    n = len(weights)
    if not n or any(len(row) != n for row in weights):
        raise ValueError("nonempty square transition matrix required")
    if any(type(w) is not int for row in weights for w in row):
        raise ValueError("integer edge weights required")
    for a in range(n):
        if weights[a][a]:
            return ([a, a], weights[a][a])
        pair = weights[0][a] + weights[a][0]
        if pair:
            return ([0, a, 0], pair)
    for a in range(n):
        for b in range(n):
            residual = weights[0][a] + weights[a][b] + weights[b][0]
            if residual:
                return ([0, a, b, 0], residual)
    return None


def target_only_weights(nets):
    return [list(nets) for _ in nets]


def soldered(root=ROOT):
    """Read the actual Rust constants, failing on unrecognized syntax."""
    table = (root / "src/waveform/inkplate5v2.rs").read_text()
    plan = (root / "src/refresh_plan.rs").read_text()
    match = re.search(r"GRAYSCALE_WAVEFORM\s*:\s*\[\[u8;\s*8\];\s*9\]\s*=\s*(\[.*?\]);", table, re.S)
    if not match:
        raise ValueError("unrecognized Soldered waveform")
    rows = json.loads(re.sub(r",\s*\]", "]", match[1]))
    if len(rows) != 9 or any(len(row) != 8 for row in rows):
        raise ValueError("unexpected waveform dimensions")
    match = re.search(r"CLEAN_RUNS[^=]*=\s*\[(.*?)\];", plan, re.S)
    park = re.search(r"phase\s*==\s*PHASES\s*\{\s*Some\(FrameStep::Uniform\((0x[0-9a-f]+)\)\)", plan)
    if not match or not park:
        raise ValueError("unrecognized cleaning or park plan")
    runs = re.findall(r"\((0x[0-9a-f]+),\s*(\d+)\)", match[1])
    if re.sub(r"\((0x[0-9a-f]+),\s*(\d+)\)\s*,?", "", match[1]).strip():
        raise ValueError("unparsed cleaning run")
    def uniform(byte):
        code = int(byte, 16) & 3
        if int(byte, 16) != code * 0x55:
            raise ValueError("nonuniform cleaning or park byte")
        return code
    clean = [uniform(byte) for byte, count in runs for _ in range(int(count))]
    if len(clean) != 48:
        raise ValueError("unexpected cleaning length; review analyzer")
    return clean, [list(col) for col in zip(*rows)], [uniform(park[1])]


def fast_gray16():
    data = json.loads((HERE / "fastepd.json").read_text())
    rows = data["gray16"]
    if len(rows) != 16 or any(len(row) != 10 for row in rows):
        raise ValueError("unexpected FastEPD matrix dimensions")
    return rows


def fast_gray4(cleared):
    # Independently express observed per-pixel full-update semantics:
    # five primary-color passes, followed by one black/white gray adjustment.
    return [[primary if not cleared or primary == 1 else 0] * 5 + [final]
            for primary, final in [(1, 1), (1, 2), (2, 1), (2, 2)]]


def profiles(root=ROOT):
    clean, image, park = soldered(root)
    yield "soldered-gray8", clean, image, park
    for name, cleaning in [
        ("slow", [1] * 8 + [2] * 8 + [1] * 8 + [2] * 8),
        ("fast", [1] * 8 + [2] * 8),
        ("white", [2] * 8),
        ("none", []),
    ]:
        # ED052TC4 board lacks DARK flag; neutral before and after image.
        yield "fastepd-gray16-" + name, cleaning + [0], fast_gray16(), [0]
        yield "fastepd-gray4-" + name, cleaning + [0], fast_gray4(name != "none"), [0]


def report(clean_us, image_us, park_us, mv=DEFAULT_MV, root=ROOT):
    result = {}
    for name, clean, image, park in profiles(root):
        shades = []
        for sequence in image:
            phases = ([Phase(c, clean_us) for c in clean]
                      + [Phase(c, image_us) for c in sequence]
                      + [Phase(c, park_us) for c in park])
            shades.append(exposure(phases, mv))
        nets = [shade["net_nv_s"] for shade in shades]
        result[name] = dict(frames=len(clean) + len(image[0]) + len(park),
                            shades=shades, cycle_witness=cycle_witness(target_only_weights(nets)),
                            worst_repeat_net_nv_s=max(map(abs, nets)))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--clean-us", type=int, default=20000)
    parser.add_argument("--image-us", type=int, default=20000)
    parser.add_argument("--park-us", type=int, default=20000)
    parser.add_argument("--mv", nargs=4, type=int, default=DEFAULT_MV,
                        metavar=("CODE0", "CODE1", "CODE2", "CODE3"))
    args = parser.parse_args()
    if min(args.clean_us, args.image_us, args.park_us) <= 0:
        parser.error("all hold durations must be positive")
    print(json.dumps({"model": "assumed piecewise constant pixel voltage, not hardware evidence",
                      "inputs": vars(args), "profiles": report(args.clean_us, args.image_us,
                                                               args.park_us, args.mv)}, indent=2))


if __name__ == "__main__":
    main()
