# Step 4: routed logic-only native16 qualification

Source `ca9d77b932cafc8545290c37b727bc77e5f7fc16`, ELF
`a30b5b38…15e88f2`, 16 MHz native clock. Raw logs:
[identity](../logs/final/identity.txt),
[1-row normal](../logs/final/final-logic-1-NORMAL.log),
[2-row normal](../logs/final/final-logic-2-NORMAL.log),
[32-row normal](../logs/final/final-logic-32-NORMAL.log),
[720-row normal](../logs/final/final-logic-720-NORMAL.log),
[6480-row normal](../logs/final/final-logic-6480-NORMAL.log),
[720-row repeat](../logs/final/final-logic-720-NORMAL-r2.log),
[6480-row repeat](../logs/final/final-logic-6480-NORMAL-r2.log),
[1-row invert](../logs/final/final-logic-1-INVERT.log),
[2-row invert](../logs/final/final-logic-2-INVERT.log),
[32-row invert](../logs/final/final-logic-32-INVERT.log),
[720-row invert](../logs/final/final-logic-720-INVERT.log),
[6480-row invert](../logs/final/final-logic-6480-INVERT.log).

## Lifecycle and gates

The run reuses the existing diagnostic logic lifecycle: enable only the 3.3 V
logic supply and clock gate, verify inactive controls before and after routing,
configure the native16 local profile while pads are detached, claim the
two-slot storage, then attach the five PCNT gates and start counting while
pads are still parked. Routing selects `I2S1O_BCK` to GPIO0/CL, `DATA_8..15`
to D0..D7, `DATA_16` to SPH, with CKV/LE direct GPIO. Counters must read zero
immediately after selector handover (this catches extra handover clocks).
Every row begins a fresh capture before precheck/reset, stops/reads counters
at latch, validates the exact row counts, and validates the slot contents
against an independent `GrayPhase` reference. The final release keeps the CL
latch low across the GPIO0 selector switch, pauses PCNT before tri-stating to
avoid counting the board pull-up, checks the released-high level, and requires
unchanged counts; cleanup verifies logic supply off and recovery/pad
restoration, ending terminal `Faulted`. No bias, OE, GMODE, VCOM, vertical
start or SPV request is made.

Per row the required PCNT values are `CL=336`, `SPH-low=320`, `LE=1`, and
`D0/D1-high` equal to the independent logical-row bit totals. Any mismatch
returns `LogicCounts` with actual/expected, and any selector-handover count
returns `LogicHandover`. Host failure-injection tests cover every transport
transition, stale EOF, late producer, stop/DMA failure, and PGOOD/cleanup
failures; the shared row loop and slot ownership are the same production
logic as the detached transport.

Stages and input alternation:

| Stage | Rows | Phases | Source rows / phase | Purpose |
| --- | ---: | --- | --- | --- |
| `One` | 1 | 1 (phase 4) | chart row 144 | single measured row |
| `TwoAsymmetric` | 2 | 1 (phase 4) | chart rows 144, 21 | asymmetric rows |
| `ThirtyTwo` | 32 | 1 (phase 4) | alternating rows 144/21 | alternating asymmetric rows |
| `SevenTwenty` | 720 | 1 (phase 4) | chart rows 0..719 | full single image frame |
| `Image` | 6,480 | 9 (phases 0..8) | 9×720 changing chart rows | full image-equivalent run |

Each stage was run on a fresh cold boot in normal and inverted chart modes;
720-row normal and 6480-row normal were repeated on second fresh boots.

## Results (all `Ok`, `validated=true`, terminal `Faulted`)

| Mode | Rows | Timing report µs | Max D0 / D1 high | First-row CL/SPH/LE/D0/D1 | Release check |
| --- | ---: | ---: | --- | --- | --- |
| Normal 1 | 1 | 978 | 144 / 110 | 336/320/1/144/110 | pass |
| Normal 2 | 2 | 1,382 | 144 / 110 | 336/320/1/144/110 | pass |
| Normal 32 | 32 | 10,922 | 144 / 110 | 336/320/1/144/110 | pass |
| Normal 720 | 720 | 270,737 | 144 / 314 | 336/320/1/0/0 | pass |
| Normal 6480 | 6,480 | 2,436,935 | 314 / 314 | 336/320/1/0/0 | pass |
| Invert 1 | 1 | 977 | 144 / 138 | 336/320/1/144/138 | pass |
| Invert 2 | 2 | 1,384 | 144 / 318 | 336/320/1/144/138 | pass |
| Invert 32 | 32 | 10,920 | 144 / 318 | 336/320/1/144/138 | pass |
| Invert 720 | 720 | 271,093 | 144 / 320 | 336/320/1/0/320 | pass |
| Invert 6480 | 6,480 | 2,444,941 | 320 / 320 | 336/320/1/0/0 | pass |
| Normal 720 repeat | 720 | 270,734 | 144 / 314 | 336/320/1/0/0 | pass |
| Normal 6480 repeat | 6,480 | 2,436,987 | 314 / 314 | 336/320/1/0/0 | pass |

Every row (not only first/last) was compared with independent expected D0/D1
counts; the first/last rows of the 720/6480 phases can legitimately have zero
D0/D1 when the chart row at that phase is white/zero, while later rows show
nonzero gated counts (max 144..320) and all still matched their references.
For every stage and every boot the release report showed
`driven_high=false`, `handover_high=false`, `released_high=true`, and
`cl_before/after_disconnect/before/after_release=336`.

## Decision and limits

- Digital routed logic passes all required row counts and selector-handover
  checks on the final ELF, including 6480 changing rows, normal/invert and
  repeated cold boots. This is digital logic evidence only: no scope/logic
  analyzer is available; setup/hold, duty cycle, edge placement, analog rail
  levels, CKV pulse width, XSTL 240-vs-320 period conflict and optical
  exposure are not qualified. PCNT directly gates CL/SPH/LE/D0/D1; CKV timing
  is preserved by the tested guard sequence but not counted by PCNT.
- Diagnostic instrumentation overhead is large and must not be used as a
  production cadence: routed `Image` timing report is 2,436,935 µs vs detached
  overlapped-changing 9×720 elapsed 712,541 µs (16 MHz), +1,724,394 µs
  (~2.42×), from per-row PCNT setup/read, independent expected-count
  calculation and slot validation. The detached transport decision therefore
  remains negative/marginal-stop as documented in
  [detached transport](../detached-transport/README.md).
