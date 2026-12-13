# Development rules

Read docs/architecture.md, docs/roadmap.md, and docs/provenance.md before changing the implementation.

- Apache-2.0 is a hard project constraint. Do not copy, translate, refactor or mechanically port GPL/LGPL code without documented rights or explicit licensing review. Do not use the EPDPi fork as an implementation template. Record provenance before adding third-party-derived material.
- Keep scope to Inkplate 5 Gen 2 and a blocking full-refresh API. Do not add generic panel/transport frameworks or unvalidated modes.
- Implement and test pure logic on the host. Preserve fault latching, bounded waits, verified off-state and exclusive peripheral ownership. Do not weaken safety checks to improve speed.
- Never claim hardware validation from host tests. No panel power until explicit operator authorization and staged validation. No VCOM calibration/EEPROM writes.
- Keep changes small and reviewable. Report exact test outcomes and hardware evidence. No optimization during initial equivalence validation.
