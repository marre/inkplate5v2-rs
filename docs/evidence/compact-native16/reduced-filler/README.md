# Step 5: explicit reduced-filler control

Source `ca9d77b932cafc8545290c37b727bc77e5f7fc16`, ELF
`a30b5b38…15e88f2`, explicit 32 MHz/16-bit profile, logic-only lifecycle with
9 image phases (270 paced 24-row blocks, 6,480 rows). Raw logs:
[baseline boot1](../logs/final/final-filler-79-boot1.log),
[baseline boot2](../logs/final/final-filler-79-boot2.log),
[77 boot1](../logs/final/final-filler-77-boot1.log),
[77 boot2](../logs/final/final-filler-77-boot2.log),
[75 boot1](../logs/final/final-filler-75-boot1.log),
[75 boot2](../logs/final/final-filler-75-boot2.log),
[72 boot1](../logs/final/final-filler-72-boot1.log),
[72 boot2](../logs/final/final-filler-72-boot2.log).

## Parameterization and guard preservation

The experiment uses the existing two 24-row slots and explicit 16-bit engine.
The experimental path selects an `ImageCadence` filler size and derives the
block completion budget from `24 × row time`, with the slot schedule shortened
by the same amount so the documented nominal 209 µs gap is unchanged. Product
defaults remain baseline (`PROVISIONAL_IMAGE_EXTRA_PAIRS=890`, `BLOCK_US=1911`,
`SLOT_US=2120`); the feature resets cadence fields on session start/end.

| Target row | Extra pairs | Row ns | Block (24 rows) µs | Slot µs | Gap µs |
| ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline 79.625 µs | 890 | 79,625 | 1,911 | 2,120 | 209 |
| 77 µs | 848 | 77,000 | 1,848 | 2,057 | 209 |
| 75 µs | 816 | 75,000 | 1,800 | 2,009 | 209 |
| 72 µs | 768 | 72,000 | 1,728 | 1,937 | 209 |

All guards/deadlines are unchanged: `LAUNCH_LATE_US=20`, `SPIN_LATE_US=10`,
`launch_offsets` gap bound ≤250 µs, completion window `expected-1..expected+250`,
`PROGRESS_STALL_US=500`, producer budget `us >= block_us`, all pulse guards,
FRAME_START/SETTLE steps and per-phase pad checks. The implementation stops on
producer lateness/guard failures and does not widen any bound.

## Final results (fresh boot, single core, 240 MHz, 40 MHz Normal PSRAM)

| Target | Block µs | Slot µs | Boot | 9-phase rows wall µs | Min phase / max phase µs | Max refill µs | Min margin µs | Max late µs | Max handoff µs | Pads |
| ---: | ---: | ---: | --- | ---: | --- | ---: | ---: | ---: | ---: | --- |
| Baseline | 1,911 | 2,120 | 1 | 570,743 | 63,405 / 63,429 | 1,515 | 336 | 1 | 186 | pass |
| Baseline | 1,911 | 2,120 | 2 | 570,743 | 63,405 / 63,429 | 1,516 | 336 | 1 | 187 | pass |
| 77 µs | 1,848 | 2,057 | 1 | 553,739 | 61,517 / 61,539 | 1,516 | 272 | 1 | 186 | pass |
| 77 µs | 1,848 | 2,057 | 2 | 553,741 | 61,517 / 61,539 | 1,516 | 272 | 1 | 186 | pass |
| 75 µs | 1,800 | 2,009 | 1 | 540,773 | 60,077 / 60,097 | 1,516 | 225 | 1 | 185 | pass |
| 75 µs | 1,800 | 2,009 | 2 | 540,773 | 60,077 / 60,097 | 1,516 | 224 | 1 | 186 | pass |
| 72 µs | 1,728 | 1,937 | 1 | 521,340 | 57,917 / 57,939 | 1,516 | 153 | 1 | 186 | pass |
| 72 µs | 1,728 | 1,937 | 2 | 521,340 | 57,917 / 57,939 | 1,515 | 153 | 1 | 186 | pass |

All runs ended `Faulted` with verified cleanup. The same-build baseline
reproduces prior evidence: 570,743–570,744 µs wall for 9 image phases, max
refill 1,515–1,516 µs, min margin 336 µs, max late 1 µs, max handoff 186–187 µs,
~570.7 ms (earlier #124 ~572 ms). Working minimum margins stay positive at
every target; 72 µs saves 49,403 µs (~8.66%) over the nine image row groups,
with min margin reduced from 336 → 153 µs but still >150 µs. Repeated boots
match within 0–2 µs and 1 µs margin, showing deterministic single-core
repeatability.

## Decision and limits

- **Positive lower-risk candidate** at all tested targets, strongest at 72 µs
  (producer budget 1728 µs, measured worst refill 1516 µs, sustained min
  margin 153 µs, no late/guard/pad failures; slot gap schedule shortened
  consistently by 183 µs while keeping the 209 µs nominal gap). This is the
  preferred follow-on candidate over native16 (which remains
  negative/marginal-stop and much slower in realistic overlap).
- No optical waveform/exposure authorization is claimed: 79.625 µs was a
  provisional target requiring waveform/panel review; 72 µs must pass the same
  separate optical qualification before any production change. No bias/OE/
  GMODE/SPV was requested; terminal state was Faulted.
- Only logic-only single-core normal-chart runs on the final ELF are claimed;
  the full 58-frame refresh (uniform/clean/park frames) still uses the proven
  explicit engine and is not altered by this experiment. A rough full-refresh
  row-only saving is the measured 49.4 ms across the nine image phases; any
  projection of total refresh time must include all unchanged phases and is
  not claimed as measured full-refresh duration.
