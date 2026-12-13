# Code provenance and licensing

The project aims to distribute its original code under Apache-2.0. Compatible third-party components retain their applicable licenses and notices. This policy is a practical engineering safeguard, not a legal opinion.

## Rules

1. Do not copy or translate EPDPi source (GPL-3.0) or vendor Arduino/EPDiy source (LGPL) into Apache-licensed modules. A new repository, language, or renamed symbols do not establish new licensing rights.
2. Author-owned contributions may be reused only after authorship, rights and independence from restricted upstream material have been established. A commit author's name alone is not proof.
3. Derive implementations from public hardware specifications and independently established functional requirements. Record source URLs, revision, relevant facts and any uncertainty. Prior exposure to existing code means this is not a formal clean-room claim.
4. For compatible third-party source, record exact revision, file, license, modifications and required notices before importing. Keep copyright and attribution intact. Audit direct and transitive dependencies before release.
5. Treat waveform data as a separate provenance question. Do not import tables from the GPL/LGPL implementations solely because they describe hardware behavior. Seek a documented compatible source, permission or independently established data before including them.
6. If provenance cannot be established, leave the feature blocked. Do not silently relax the license requirement.

## Source register

| Source | Intended use | Status |
| --- | --- | --- |
| [EPDPi fork PR #5](https://github.com/marre/epdpi/pull/5) | Hardware regression baseline, observed results | No source import authorized |
| [FastEPD](https://github.com/bitbank2/FastEPD) | Candidate compatible algorithms or board support | Verify exact source revision and notices before reuse |
| [esp-hal](https://github.com/esp-rs/esp-hal) | Hardware dependency and documented interfaces | Audit version/license before adding |
| [embedded-graphics](https://github.com/embedded-graphics/embedded-graphics) | Graphics interfaces | Audit version/license before adding |
| [Soldered Inkplate Arduino library](https://github.com/SolderedElectronics/Inkplate-Arduino-library) | Hardware reference only | No code/table import authorized |
| ED052TC4, TPS65186, PCAL6416A documentation | Electrical and protocol requirements | Identify exact document revisions during implementation |

No third-party driver source, waveform table or runtime dependency is included in the initial scaffold.
