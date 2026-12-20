# ED052TC4 host waveform analyzer

Research prototype for #96, not a panel driver or safety certificate. No
hardware access, dependencies beyond Python 3 standard library, or embedded
code changes. No powered experiments are authorized.

## Reproduce

From repository root:

```sh
python3 -m unittest discover -s tools/waveform-analyzer -p 'test_*.py'
python3 tools/waveform-analyzer/analyzer.py
python3 tools/waveform-analyzer/analyzer.py --clean-us 22148 --image-us 71298 --park-us 22148
python3 tools/waveform-analyzer/analyzer.py --mv 0 14500 -15500 0
```

The second scenario uses rounded aggregate means from
[performance.md](../../docs/performance.md), a7e70e3: uniform 49 frames
1,085,243 us total and image nine frames 641,686 us total (sum of group
components). They are **not measured per-pixel hold times**. The first
scenario assumes 20 ms per frame and nominal symmetric +/-15 V, not a
measured voltage or claimed panel specification. All reported impulses
use integer mV*us (1e-9 V*s). Positive means darken by convention.
Code 00 and 11 are retained separately; their default modeled voltage
is zero but can be varied independently. Actual neutral/skip behavior,
VCOM offset, leakage, phase boundary timing and power-off decay are unknown.
A phase is modeled as a constant voltage from its write until the next
modeled boundary. The last interval is hypothetical. No RC/optical model,
temperature dependence or transient rail modeling yet.

## Source and license

* Soldered production data is read from existing Rust constants, not copied.
  See [provenance](../../docs/provenance.md), upstream MIT waveform notice
  in LICENSES, and baseline e6f958651aafd618b0cdadfaadbce3f4f41cba1f.
  The parser intentionally expects the current constant formats; update
  together with reviewed source changes. The test checks the cleaning
  order, endpoints and independent expected per-shade net counts.
* FastEPD at [4eb83bb90c9a8a04c6fd2b73f64cfe76aba1547f](https://github.com/bitbank2/FastEPD/tree/4eb83bb90c9a8a04c6fd2b73f64cfe76aba1547f),
  [FastEPD.inl](https://github.com/bitbank2/FastEPD/blob/4eb83bb90c9a8a04c6fd2b73f64cfe76aba1547f/src/FastEPD.inl):
  u8Ink5V2Matrix (16 shade rows x 10 phases), panel definition and
  bbepFullUpdate / bbepClear. Numeric matrix transcribed without changing
  values into fastepd.json; Apache-2.0, Copyright (C) 2024–2026 BitBank
  Software, Inc., written by Larry Bank. Upstream license retained in
  LICENSE-FastEPD.txt. Gray4 and cleaning sequences are independently
  expressed from observed full-panel code semantics, not an import of
  upstream driver code. No upstream NOTICE file in the pinned tree.
* FastEPD ED052TC4 definition uses 13.333333 MHz, not the BSP's nominal
  16 MHz. CLEAR_WHITE uses eight lightening passes on this board (no
  DARK flag); slow/fast are 8+8+8+8 and 8+8 dark/light passes.
  One neutral before and after image. Gray4 masks primary white pushes
  after cleaning, but not with CLEAR_NONE. No claims of compatibility
  with arbitrary initial state or mixing these profiles.

## Mathematical basis

[E Ink US7528822B2](https://patents.google.com/patent/US7528822B2/en)
motivates bounded cumulative voltage-time impulse, not zero net impulse
for every transition. For a finite complete directed memoryless graph
with exact edge weights, all closed walks sum to zero iff there exists
a potential p such that w(a,b)=p(b)-p(a). Choose p(a)=w(0,a);
check self-loops, root-return pairs and root triangles. A nonzero
witness can be repeated to produce unbounded modeled impulse; conversely
the potential telescopes and bounds endpoint differences. Prefix
extrema are reported separately for single updates. This is not a
proof for a hidden-state, temperature-dependent or history-aware
physical panel. Target-only profiles use w(a,b)=net(b), so a nonzero
self-loop is sufficient to disprove strict model balance. No numeric
tolerance or acceptable physical DC threshold has been established.

Related work: [prior-state compensation](https://doi.org/10.1109/SIPROCESS.2016.7888356)
and [dynamic programming waveform design](https://doi.org/10.1002/jsid.2113).
Use as directions for later research, not validated ED052TC4 parameters.

## Initial results (equal hold, symmetric drive, normalized frame units)

| Profile | Full frames | Net range | Worst repeat absolute |
| --- | ---: | ---: | ---: |
| Soldered Gray8 | 58 | -1..3 | 3 |
| FastEPD Gray16 Slow | 44 | -9..8 | 9 |
| FastEPD Gray16 Fast | 28 | -9..8 | 9 |
| FastEPD Gray16 White | 20 | -17..0 | 17 |
| FastEPD Gray4 Slow | 40 | -1..6 | 6 |
| FastEPD Gray4 Fast | 24 | -1..6 | 6 |
| FastEPD Gray4 None | 8 | -6..6 | 6 |

Slow/Fast cleaning alone balances under symmetric equal holds; Soldered
cleaning has 22 dark vs 23 light active frames. None of the complete
target-only profiles above satisfies strict cycle balance in this model.
Fewer active pulses do not prove lower electrical stress or energy.
All outputs are model results, not measured charge or damage predictions.

## Next stages

Validate actual row revisit timing, rail and VCOM assumptions with bounds,
account for neutral and park semantics, EPDiy transition-table provenance,
RC sensitivity and history-aware graph/optimization. Use independent
optical data before claiming shade separability or recommending generated
waveforms. Coordinate #85, #93, #94 and #92; keep production unchanged.

## Row-resolved hold-time scenario (M1)

```sh
python3 tools/waveform-analyzer/analyzer.py --bsp-hold
python3 tools/waveform-analyzer/analyzer.py --bsp-hold --mv 0 14500 -15500 0
```

A frame total is not the hold of every row at a frame-type transition.
For row r in frame k, model its write timestamp as frame start + setup
+ end-of-row offset. Its previous drive code persists until the next
modeled write. Hold = next write minus current write. The row-stream
geometry uses a uniform linear scan and the nominal image 24-row blocks
(79.625 us rows, 2120 us slots, 209 us seam) scaled to measured mean
stream durations. This is a timestamp proxy; no physical gate sampling,
voltage retention or exact block timing is established.

| Mean component (us) | Uniform | Image |
| --- | ---: | ---: |
| Setup | 1999 | 4638 |
| Row stream | 17393 | 63605 |
| Settle + post-frame verification | 2707 | 3055 |
| Total | 22099 | 71298 |

Source: a7e70e3 profile groups in [performance.md](../../docs/performance.md).
The first 2407 us pre-check is counted once in scan duration but precedes
all first writes; rounded means approximate 1.7278 s baseline scan.
Evaluate all 720 rows and every target shade; report min/max exposure and
witness row/shade, hold range by frame transition, and a nonzero self-loop
if present. Same-type holds are constant in this mean model, mixed-type
holds vary by row. The terminal park interval ends at modeled scan end
plus optional `--tail-us` (default zero); actual power-off decay and
pre-first-write voltage remain unmodeled. The default assumes zero
voltage for both neutral/skip codes; changing them is sensitivity analysis
only. FastEPD options use BSP timing as hypothetical ports, not measured
FastEPD timing. A hybrid Soldered image + FastEPD fast clean + neutral
pre-image + Soldered park is explicitly hypothetical; initial state,
optical equivalence and electrical compatibility are not established.
No physical qualification or powered experiment is authorized.
