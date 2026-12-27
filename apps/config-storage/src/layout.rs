// SPDX-License-Identifier: Apache-2.0
//! Validate metadata before handing any flash region to storage.
pub const SECTOR: u32 = 4096;
pub const SETTINGS_BYTES: u32 = 2 * SECTOR;
pub const SETTINGS_TYPE: u8 = 0x40;
pub const SETTINGS_SUBTYPE: u8 = 0;
pub const SETTINGS_LABEL: &[u8] = b"ink_cfg";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    pub kind: u8,
    pub subtype: u8,
    pub label: &'a [u8],
    pub offset: u32,
    pub size: u32,
    pub flags: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutError {
    UnsupportedCapacity,
    InvalidRange,
    Overlap,
    MissingSettings,
    AmbiguousSettings,
    WrongSettings,
}

fn label(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .position(|&b| b == 0 || b == 0xff)
        .unwrap_or(bytes.len());
    &bytes[..end]
}

/// Initial reference layout is for the logged 4 MiB board only. Addresses
/// come from the validated live table, not a hard-coded storage offset.
/// Reserved prefix includes the stock bootloader and partition table.
pub fn settings_index(entries: &[Entry<'_>], capacity: u32) -> Result<usize, LayoutError> {
    if capacity != 4 * 1024 * 1024 {
        return Err(LayoutError::UnsupportedCapacity);
    }
    let mut selected = None;
    for (i, entry) in entries.iter().enumerate() {
        let end = entry
            .offset
            .checked_add(entry.size)
            .ok_or(LayoutError::InvalidRange)?;
        if entry.offset < 0x9000
            || entry.size == 0
            || entry.offset % SECTOR != 0
            || entry.size % SECTOR != 0
            || end > capacity
            || (entry.kind == 0 && entry.offset % 0x10000 != 0)
        {
            return Err(LayoutError::InvalidRange);
        }
        for previous in &entries[..i] {
            // Previous entries have already passed checked arithmetic.
            if entry.offset < previous.offset + previous.size && previous.offset < end {
                return Err(LayoutError::Overlap);
            }
        }
        let named = label(entry.label) == SETTINGS_LABEL;
        let typed = entry.kind == SETTINGS_TYPE && entry.subtype == SETTINGS_SUBTYPE;
        if named || typed {
            if !named || !typed || entry.size != SETTINGS_BYTES || entry.flags != 0 {
                return Err(LayoutError::WrongSettings);
            }
            if selected.replace(i).is_some() {
                return Err(LayoutError::AmbiguousSettings);
            }
        }
    }
    selected.ok_or(LayoutError::MissingSettings)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAP: u32 = 0x400000;
    const CFG: Entry<'static> = Entry {
        kind: SETTINGS_TYPE,
        subtype: SETTINGS_SUBTYPE,
        label: b"ink_cfg\0\0",
        offset: 0x3fe000,
        size: SETTINGS_BYTES,
        flags: 0,
    };
    const APP: Entry<'static> = Entry {
        kind: 0,
        subtype: 0,
        label: b"factory",
        offset: 0x10000,
        size: 0x3ee000,
        flags: 0,
    };

    #[test]
    fn valid_and_existing_stock_layout() {
        assert_eq!(settings_index(&[APP, CFG], CAP), Ok(1));
        assert_eq!(
            settings_index(
                &[Entry {
                    size: 0x3f0000,
                    ..APP
                }],
                CAP
            ),
            Err(LayoutError::MissingSettings)
        );
        assert_eq!(
            settings_index(&[APP, CFG], CAP * 2),
            Err(LayoutError::UnsupportedCapacity)
        );
    }

    #[test]
    fn malformed_or_unsafe_regions_are_rejected() {
        for entry in [
            Entry {
                offset: 0x8000,
                ..CFG
            },
            Entry {
                offset: 0xfffff000,
                ..CFG
            },
            Entry {
                offset: 0x3ff000,
                ..CFG
            },
            Entry {
                offset: CFG.offset + 1,
                ..CFG
            },
            Entry { size: 0, ..CFG },
        ] {
            assert_eq!(
                settings_index(&[entry], CAP),
                Err(LayoutError::InvalidRange)
            );
        }
        assert_eq!(
            settings_index(
                &[
                    Entry {
                        size: 0x3f0000,
                        ..APP
                    },
                    CFG
                ],
                CAP
            ),
            Err(LayoutError::Overlap)
        );
        for entry in [
            Entry { flags: 1, ..CFG },
            Entry { flags: 2, ..CFG },
            Entry { kind: 1, ..CFG },
            Entry {
                label: b"other",
                ..CFG
            },
            Entry {
                size: SECTOR,
                ..CFG
            },
        ] {
            assert_eq!(
                settings_index(&[entry], CAP),
                Err(LayoutError::WrongSettings)
            );
        }
        assert_eq!(
            settings_index(
                &[
                    CFG,
                    Entry {
                        offset: 0x9000,
                        ..CFG
                    }
                ],
                CAP
            ),
            Err(LayoutError::AmbiguousSettings)
        );
    }
}
