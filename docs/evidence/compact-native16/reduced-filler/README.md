# Step 5: explicit reduced-filler control

Source `7dace114e471c096f70f54a02d86a36e2cfe897b`, ELF
`fc52f35d…546c5`, explicit 32 MHz/16-bit profile, logic-only lifecycle with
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
| Baseline | 1,911 | 2,120 | 1 | 571,045 | 63,446 / 63,461 | 1,501 | 335 | 1 | 188 | pass |
| Baseline | 1,911 | 2,120 | 2 | 571,045 | 63,446 / 63,461 | 1,501 | 335 | 1 | 188 | pass |
| 77 µs | 1,848 | 2,057 | 1 | 554,031 | 61,556 / 61,571 | 1,501 | 272 | 1 | 188 | pass |
| 77 µs | 1,848 | 2,057 | 2 | 554,031 | 61,556 / 61,572 | 1,501 | 272 | 1 | 191 | pass |
| 75 µs | 1,800 | 2,009 | 1 | 541,070 | 60,116 / 60,130 | 1,501 | 224 | 1 | 190 | pass |
| 75 µs | 1,800 | 2,009 | 2 | 541,071 | 60,116 / 60,130 | 1,501 | 224 | 1 | 189 | pass |
| 72 µs | 1,728 | 1,937 | 1 | 521,631 | 57,956 / 57,971 | 1,501 | 152 | 1 | 189 | pass |
| 72 µs | 1,728 | 1,937 | 2 | 521,631 | 57,956 / 57,971 | 1,501 | 152 | 1 | 189 | pass |

All runs ended `Faulted` with verified cleanup. The same-build baseline
reproduces prior evidence: 571,045 µs wall for 9 image phases, max refill
1,501 µs, min margin 335 µs, max late 1 µs, max handoff 188 µs, ~571.0 ms
(earlier #124 ~572 ms; effective cadence 571,045/6480 = 88.12 µs/row and
521,631/6480 = 80.50 µs/row at 72 µs including the 209 µs slot gap, while
the in-block row target is 79.625/72 µs). Working minimum margins stay
positive at every target; 72 µs saves 49,414 µs (~8.65%) over the nine image
row groups, with min margin reduced from 335 → 152 µs but still >150 µs.
Repeated boots match within 0–1 µs and 0–2 µs of elapsed/phase edge values,
showing deterministic single-core repeatability.

## Decision and limits

- **Positive lower-risk candidate** at all tested targets, strongest at 72 µs
  (producer budget 1728 µs, measured worst refill 1501 µs, sustained min
  margin 152 µs, no late/guard/pad failures; slot gap schedule shortened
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
  projection using the measured current baseline ~2,513 ms plus the 49.4 ms
  nine-image-row saving (~2.51 s -> ~2.46 s, ~1.97%) is derived and unverified;
  it assumes all 49 uniform/clean/park frames and setup/shutdown are unchanged
  and is not claimed as a measured full-refresh duration.
