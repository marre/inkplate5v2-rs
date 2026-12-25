// SPDX-License-Identifier: Apache-2.0
#![no_std]

pub mod layout;

use embassy_embedded_hal::adapter::BlockingAsync;
use embedded_storage::nor_flash::NorFlash;
use heapless::{String, Vec};
use micropb::{MessageDecode, MessageEncode, PbEncoder};
use sequential_storage::{
    cache::Cache,
    map::{MapConfig, MapStorage},
};

mod generated {
    #![allow(nonstandard_style, unused, irrefutable_let_patterns)]
    #![allow(clippy::all)]
    include!(concat!(env!("OUT_DIR"), "/settings.rs"));
}

const MAGIC: &[u8; 4] = b"INKC";
const REVISION: u8 = 1;
const HEADER: usize = MAGIC.len() + 1;
const VALUE_BYTES: usize = 768;
const SCRATCH_BYTES: usize = 1024;
const KEY: u8 = 1;
pub const MAX_STRING_BYTES: usize = 160;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum WifiSecurity {
    #[default]
    Auto,
    Wpa2,
    Wpa3,
}

/// Application-owned settings, not the USB wire format. No derived Debug:
/// avoid accidentally printing credentials in logs or test failures.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Settings {
    pub ssid: String<MAX_STRING_BYTES>,
    pub password: String<MAX_STRING_BYTES>,
    pub security: WifiSecurity,
    pub origin: String<MAX_STRING_BYTES>,
    pub device_id: String<MAX_STRING_BYTES>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidGeometry,
    InvalidRecord,
    NewerRevision,
    Flash,
    Verify,
}

fn revision(bytes: &[u8]) -> Result<u8, Error> {
    if bytes.len() < HEADER
        || bytes.len() > VALUE_BYTES
        || &bytes[..MAGIC.len()] != MAGIC
        || bytes[MAGIC.len()] == 0
    {
        return Err(Error::InvalidRecord);
    }
    Ok(bytes[MAGIC.len()])
}

fn encode(settings: &Settings) -> Result<Vec<u8, VALUE_BYTES>, Error> {
    let value = generated::StoredSettings {
        ssid: settings.ssid.clone(),
        password: settings.password.clone(),
        security: match settings.security {
            WifiSecurity::Auto => 0,
            WifiSecurity::Wpa2 => 1,
            WifiSecurity::Wpa3 => 2,
        },
        origin: settings.origin.clone(),
        device_id: settings.device_id.clone(),
        ..Default::default()
    };
    let mut bytes = Vec::new();
    bytes.extend_from_slice(MAGIC).map_err(|_| Error::InvalidRecord)?;
    bytes.push(REVISION).map_err(|_| Error::InvalidRecord)?;
    value
        .encode(&mut PbEncoder::new(&mut bytes))
        .map_err(|_| Error::InvalidRecord)?;
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Result<Settings, Error> {
    revision(bytes)?;
    let mut value = generated::StoredSettings::default();
    value
        .decode_from_bytes(&bytes[HEADER..])
        .map_err(|_| Error::InvalidRecord)?;
    Ok(Settings {
        ssid: value.ssid,
        password: value.password,
        security: match value.security {
            0 => WifiSecurity::Auto,
            1 => WifiSecurity::Wpa2,
            2 => WifiSecurity::Wpa3,
            _ => return Err(Error::InvalidRecord),
        },
        origin: value.origin,
        device_id: value.device_id,
    })
}

/// Owns a dedicated partition, not a raw flash device. All reads and writes
/// (including library recovery on reads) require an application-safe phase.
/// No concurrent use, no cancellation, and no display/PSRAM assumptions.
pub struct Store<F> {
    flash: F,
}

impl<F: NorFlash> Store<F> {
    pub fn new(flash: F) -> Result<Self, Error> {
        if flash.capacity() != layout::SETTINGS_BYTES as usize
            || F::ERASE_SIZE != layout::SECTOR as usize
            || F::WRITE_SIZE != 4
        {
            return Err(Error::InvalidGeometry);
        }
        Ok(Self { flash })
    }

    pub fn into_inner(self) -> F {
        self.flash
    }

    pub fn load(&mut self) -> Result<Option<Settings>, Error> {
        let config = MapConfig::try_new(0..layout::SETTINGS_BYTES)
            .map_err(|_| Error::InvalidGeometry)?;
        let mut map =
            MapStorage::<u8, _, _>::new(BlockingAsync::new(&mut self.flash), config, Cache::new_uncached());
        let mut scratch = [0; SCRATCH_BYTES];
        embassy_futures::block_on(map.fetch_item::<&[u8]>(&mut scratch, &KEY))
            .map_err(|_| Error::Flash)?
            .map(decode)
            .transpose()
    }

    pub fn save(&mut self, settings: &Settings) -> Result<(), Error> {
        let bytes = encode(settings)?;
        let mut scratch = [0; SCRATCH_BYTES];
        {
            let config = MapConfig::try_new(0..layout::SETTINGS_BYTES)
                .map_err(|_| Error::InvalidGeometry)?;
            let mut map = MapStorage::<u8, _, _>::new(
                BlockingAsync::new(&mut self.flash),
                config,
                Cache::new_uncached(),
            );
            if let Some(previous) =
                embassy_futures::block_on(map.fetch_item::<&[u8]>(&mut scratch, &KEY))
                    .map_err(|_| Error::Flash)?
            {
                if revision(previous)? > REVISION {
                    return Err(Error::NewerRevision);
                }
                decode(previous)?;
            }
            embassy_futures::block_on(map.store_item(&mut scratch, &KEY, &bytes.as_slice()))
                .map_err(|_| Error::Flash)?;
        }
        if self.load()?.as_ref() != Some(settings) {
            return Err(Error::Verify);
        }
        Ok(())
    }

    /// Explicit destructive action. A successful reset leaves no record
    /// and verifies every byte; an interrupted reset must be retried.
    pub fn reset(&mut self) -> Result<(), Error> {
        self.flash
            .erase(0, layout::SETTINGS_BYTES)
            .map_err(|_| Error::Flash)?;
        let mut chunk = [0; 256];
        for offset in (0..layout::SETTINGS_BYTES).step_by(chunk.len()) {
            self.flash.read(offset, &mut chunk).map_err(|_| Error::Flash)?;
            if chunk.iter().any(|&b| b != 0xff) {
                return Err(Error::Verify);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_storage::nor_flash::{ErrorType, NorFlashErrorKind, ReadNorFlash};

    struct Flash([u8; layout::SETTINGS_BYTES as usize]);

    impl Default for Flash {
        fn default() -> Self {
            Self([0xff; layout::SETTINGS_BYTES as usize])
        }
    }
    impl ErrorType for Flash {
        type Error = NorFlashErrorKind;
    }
    impl ReadNorFlash for Flash {
        const READ_SIZE: usize = 1;
        fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Self::Error> {
            let start = offset as usize;
            let source = self.0.get(start..start + bytes.len())
                .ok_or(NorFlashErrorKind::OutOfBounds)?;
            bytes.copy_from_slice(source);
            Ok(())
        }
        fn capacity(&self) -> usize {
            self.0.len()
        }
    }
    impl NorFlash for Flash {
        const WRITE_SIZE: usize = 4;
        const ERASE_SIZE: usize = 4096;
        fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
            embedded_storage::nor_flash::check_erase(self, from, to)?;
            self.0[from as usize..to as usize].fill(0xff);
            Ok(())
        }
        fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
            embedded_storage::nor_flash::check_write(self, offset, bytes.len())?;
            for (old, &new) in self.0[offset as usize..offset as usize + bytes.len()]
                .iter_mut()
                .zip(bytes)
            {
                *old &= new;
            }
            Ok(())
        }
    }

    fn settings() -> Settings {
        Settings {
            ssid: String::try_from("n").unwrap(),
            password: String::try_from("p").unwrap(),
            security: WifiSecurity::Wpa2,
            origin: String::try_from("o").unwrap(),
            device_id: String::try_from("d").unwrap(),
        }
    }

    #[test]
    fn golden_and_future_schema() {
        const GOLDEN: &[u8] = b"INKC\x01\x0a\x01n\x12\x01p\x18\x01\x22\x01o\x2a\x01d";
        let value = settings();
        assert_eq!(encode(&value).unwrap().as_slice(), GOLDEN);
        assert!(decode(GOLDEN).unwrap() == value);
        assert!(decode(&GOLDEN[..GOLDEN.len() - 1]).is_err());
        let mut future = encode(&value).unwrap();
        future[4] = 2;
        future.extend_from_slice(&[0x30, 42]).unwrap();
        assert!(decode(&future).unwrap() == value);
        let mut flash = Flash::default();
        let config = MapConfig::try_new(0..layout::SETTINGS_BYTES).unwrap();
        let mut map = MapStorage::<u8, _, _>::new(
            BlockingAsync::new(&mut flash),
            config,
            Cache::new_uncached(),
        );
        embassy_futures::block_on(map.store_item(&mut [0; SCRATCH_BYTES], &KEY, &future.as_slice()))
            .unwrap();
        drop(map);
        let mut store = Store::new(flash).unwrap();
        assert!(store.load().unwrap() == Some(value.clone()));
        assert_eq!(store.save(&value), Err(Error::NewerRevision));
    }

    #[test]
    fn compaction_reopen_and_reset() {
        let mut store = Store::new(Flash::default()).unwrap();
        assert!(store.load().unwrap().is_none());
        let mut value = settings();
        for n in 0..250 {
            value.device_id.clear();
            for _ in 0..n % MAX_STRING_BYTES {
                value.device_id.push('x').unwrap();
            }
            store.save(&value).unwrap();
            store = Store::new(store.into_inner()).unwrap();
            assert!(store.load().unwrap() == Some(value.clone()));
        }
        store.reset().unwrap();
        assert!(store.load().unwrap().is_none());
    }
}
