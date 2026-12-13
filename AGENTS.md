# Development rules

Read docs/architecture.md, docs/roadmap.md, and docs/provenance.md before changing the implementation.

- Apache-2.0 is a hard project constraint. Do not copy, translate, refactor or mechanically port GPL/LGPL code without documented rights or explicit licensing review. Do not use the EPDPi fork as an implementation template. Record provenance before adding third-party-derived material.
- Build a board-specific BSP for Inkplate 5 Gen 2, initially implementing only blocking full display refresh. Centralize ownership of shared board resources, preserve unrelated pins and leave unused MCU resources with the application. Do not add speculative peripheral APIs, generic panel/transport frameworks or unvalidated modes. Read docs/board-resources.md and docs/api.md before implementing hardware ownership or public APIs.
- Implement and test pure logic on the host. Preserve fault latching, bounded waits, verified off-state and exclusive peripheral ownership. Do not weaken safety checks to improve speed.
- Never claim hardware validation from host tests. No panel power until explicit operator authorization and staged validation. No VCOM calibration/EEPROM writes.
- Keep changes small and reviewable. Report exact test outcomes and hardware evidence. No optimization during initial equivalence validation.
- Do not depend on upstream HAL changes or acceptance of external contributions. Use the validated unmodified esp-hal revision and isolate I2S-specific register access; revisit upstream integration after a working BSP. Do not bypass shared HAL clock management.
- Before merging any PR, require successful CI and a completed independent Codex review on the exact final head SHA. Request review with `@codex review` after CI is green; inspect the bot summary and inline findings, address and resolve findings, and repeat CI and review after any substantive or formatting change. Merge ready PRs in dependency order; never substitute a stale review or a posted request for a completed review.
