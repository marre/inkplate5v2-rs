// SPDX-License-Identifier: Apache-2.0

use core::fmt::Write as _;
use embedded_storage::nor_flash::{ErrorType, NorFlash, NorFlashErrorKind, ReadNorFlash};
use heapless::String;
use inkplate_config_storage::{Error, Settings, Store, WifiSecurity, layout};

const CAPACITY: usize = layout::SETTINGS_BYTES as usize;
const GUARD_BYTES: usize = 128;
const SENTINEL: u8 = 0xa5;

fn settings(generation: u32) -> Settings {
    let mut ssid = String::new();
    let mut password = String::new();
    let mut origin = String::new();
    let mut device_id = String::new();
    write!(&mut ssid, "ssid-{generation}").unwrap();
    write!(&mut password, "password-{generation}").unwrap();
    write!(&mut origin, "origin-{generation}").unwrap();
    write!(&mut device_id, "device-{generation}").unwrap();
    Settings {
        ssid,
        password,
        security: match generation % 3 {
            0 => WifiSecurity::Auto,
            1 => WifiSecurity::Wpa2,
            _ => WifiSecurity::Wpa3,
        },
        origin,
        device_id,
        enabled: true,
        periodic: generation % 2 == 1,
        minute_plus_one: generation % 1440 + 1,
        interval_minutes: 60,
        wake_times: "05:05,06:05,07:05,08:05,09:05,10:05,15:05,16:05,17:05,18:05,19:05,20:05"
            .try_into()
            .unwrap(),
    }
}

#[derive(Clone, Copy, Debug)]
enum Partial {
    Before,
    During,
}

#[derive(Clone, Copy, Debug)]
enum Fault {
    Read { call: u32 },
    Write { call: u32, mode: Partial },
    Erase { call: u32, mode: Partial },
    CorruptReadAfterWrites(u32),
}

#[derive(Clone)]
struct Flash {
    bytes: Vec<u8>,
    read_calls: u32,
    write_calls: u32,
    erase_calls: u32,
    capacity: usize,
    fault: Option<Fault>,
}

impl Default for Flash {
    fn default() -> Self {
        let mut bytes = vec![SENTINEL; GUARD_BYTES + CAPACITY + GUARD_BYTES];
        bytes[GUARD_BYTES..GUARD_BYTES + CAPACITY].fill(0xff);
        Self {
            bytes,
            read_calls: 0,
            write_calls: 0,
            erase_calls: 0,
            capacity: CAPACITY,
            fault: None,
        }
    }
}

impl Flash {
    fn from_partition(partition: &[u8]) -> Self {
        assert_eq!(partition.len(), CAPACITY);
        let mut flash = Self {
            bytes: vec![SENTINEL; GUARD_BYTES + CAPACITY + GUARD_BYTES],
            read_calls: 0,
            write_calls: 0,
            erase_calls: 0,
            capacity: CAPACITY,
            fault: None,
        };
        flash.bytes[GUARD_BYTES..GUARD_BYTES + CAPACITY].copy_from_slice(partition);
        flash
    }

    fn partition(&self) -> Vec<u8> {
        self.bytes[GUARD_BYTES..GUARD_BYTES + CAPACITY].to_vec()
    }

    fn assert_guards(&self) {
        assert!(
            self.bytes[..GUARD_BYTES]
                .iter()
                .all(|&byte| byte == SENTINEL)
        );
        assert!(
            self.bytes[GUARD_BYTES + CAPACITY..]
                .iter()
                .all(|&byte| byte == SENTINEL)
        );
    }

    fn reset_fault(&mut self) {
        self.fault = None;
    }
}

impl ErrorType for Flash {
    type Error = NorFlashErrorKind;
}

impl ReadNorFlash for Flash {
    const READ_SIZE: usize = 1;

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Self::Error> {
        self.read_calls = self.read_calls.saturating_add(1);
        let start = offset as usize;
        let end = start
            .checked_add(bytes.len())
            .ok_or(NorFlashErrorKind::OutOfBounds)?;
        if end > self.capacity {
            return Err(NorFlashErrorKind::OutOfBounds);
        }
        if matches!(self.fault, Some(Fault::Read { call }) if call == self.read_calls) {
            return Err(NorFlashErrorKind::Other);
        }
        bytes.copy_from_slice(&self.bytes[GUARD_BYTES + start..GUARD_BYTES + end]);
        if matches!(
            self.fault,
            Some(Fault::CorruptReadAfterWrites(after)) if self.write_calls >= after
        ) && !bytes.is_empty()
        {
            bytes[0] ^= 0x01;
        }
        self.assert_guards();
        Ok(())
    }

    fn capacity(&self) -> usize {
        self.capacity
    }
}

impl NorFlash for Flash {
    const WRITE_SIZE: usize = 4;
    const ERASE_SIZE: usize = layout::SECTOR as usize;

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        embedded_storage::nor_flash::check_write(self, offset, bytes.len())?;
        self.write_calls = self.write_calls.saturating_add(1);
        let start = offset as usize;
        let end = start + bytes.len();
        if let Some(Fault::Write { call, mode }) = self.fault
            && call == self.write_calls
        {
            let cut = match mode {
                Partial::Before => 0,
                Partial::During => (bytes.len() / 2).max(1),
            };
            for (old, &new) in self.bytes[GUARD_BYTES + start..GUARD_BYTES + start + cut]
                .iter_mut()
                .zip(&bytes[..cut])
            {
                *old &= new;
            }
            self.assert_guards();
            return Err(NorFlashErrorKind::Other);
        }
        for (old, &new) in self.bytes[GUARD_BYTES + start..GUARD_BYTES + end]
            .iter_mut()
            .zip(bytes)
        {
            *old &= new;
        }
        self.assert_guards();
        Ok(())
    }

    fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
        embedded_storage::nor_flash::check_erase(self, from, to)?;
        self.erase_calls = self.erase_calls.saturating_add(1);
        let start = from as usize;
        let end = to as usize;
        if let Some(Fault::Erase { call, mode }) = self.fault
            && call == self.erase_calls
        {
            if matches!(mode, Partial::During) {
                let cut = (end - start) / 2;
                self.bytes[GUARD_BYTES + start..GUARD_BYTES + start + cut].fill(0xff);
            }
            self.assert_guards();
            return Err(NorFlashErrorKind::Other);
        }
        self.bytes[GUARD_BYTES + start..GUARD_BYTES + end].fill(0xff);
        self.assert_guards();
        Ok(())
    }
}

fn prepared(generations: u32) -> Vec<u8> {
    let mut flash = Flash::default();
    for generation in 0..generations {
        let mut store = Store::new(flash).unwrap();
        store.save(&settings(generation)).unwrap();
        flash = store.into_inner();
    }
    flash.assert_guards();
    flash.partition()
}

fn save_outcome(base: &[u8], new: &Settings, fault: Option<Fault>) -> (Result<(), Error>, Flash) {
    let mut flash = Flash::from_partition(base);
    flash.fault = fault;
    let mut store = Store::new(flash).unwrap();
    let result = store.save(new);
    (result, store.into_inner())
}

fn recover(mut flash: Flash) -> Result<Option<Settings>, Error> {
    flash.reset_fault();
    flash.assert_guards();
    let mut store = Store::new(flash).unwrap();
    let result = store.load();
    let flash = store.into_inner();
    flash.assert_guards();
    result
}

fn fault_sweep(base: &[u8], old: Option<&Settings>, new: &Settings) {
    let baseline = Flash::from_partition(base);
    let mut store = Store::new(baseline).unwrap();
    store.save(new).unwrap();
    let baseline = store.into_inner();
    baseline.assert_guards();

    for call in 1..=baseline.write_calls {
        for mode in [Partial::Before, Partial::During] {
            let (result, flash) = save_outcome(base, new, Some(Fault::Write { call, mode }));
            assert!(result.is_err(), "write fault {call}/{mode:?} was ignored");
            let loaded = recover(flash).expect("interrupted save must remain loadable");
            assert!(
                loaded == old.cloned() || loaded.as_ref() == Some(new),
                "write fault {call}/{mode:?} produced partial state: {:?}",
                loaded.map(|settings| settings.device_id)
            );
        }
    }
    for call in 1..=baseline.erase_calls {
        for mode in [Partial::Before, Partial::During] {
            let (result, flash) = save_outcome(base, new, Some(Fault::Erase { call, mode }));
            assert!(result.is_err(), "erase fault {call}/{mode:?} was ignored");
            let loaded = recover(flash).expect("interrupted save must remain loadable");
            assert!(
                loaded == old.cloned() || loaded.as_ref() == Some(new),
                "erase fault {call}/{mode:?} produced partial state: {:?}",
                loaded.map(|settings| settings.device_id)
            );
        }
    }
}

#[test]
fn valid_load_reads_without_writing_and_repeated_saves_preserve_guards() {
    let mut flash = Flash::default();
    let mut store = Store::new(flash).unwrap();
    assert!(store.load().unwrap().is_none());
    let first = settings(1);
    store.save(&first).unwrap();
    let second = settings(2);
    store.save(&second).unwrap();
    flash = store.into_inner();
    flash.assert_guards();
    let writes = flash.write_calls;
    let erases = flash.erase_calls;
    let reads = flash.read_calls;

    let mut store = Store::new(flash).unwrap();
    assert!(store.load().unwrap().as_ref() == Some(&second));
    let flash = store.into_inner();
    assert_eq!(flash.write_calls, writes);
    assert_eq!(flash.erase_calls, erases);
    assert!(flash.read_calls > reads);
    flash.assert_guards();
}

#[test]
fn repeated_saves_compact_and_reopen() {
    let mut flash = Flash::default();
    let mut last = None;
    let mut erases = 0;
    for generation in 0..250 {
        let value = settings(generation);
        let before_erase = flash.erase_calls;
        let mut store = Store::new(flash).unwrap();
        store.save(&value).unwrap();
        flash = store.into_inner();
        flash.assert_guards();
        if flash.erase_calls > before_erase {
            erases += 1;
        }
        assert!(store_load(&mut flash).as_ref() == Some(&value));
        last = Some(value);
    }
    assert!(last == store_load(&mut flash));
    assert!(
        erases > 0,
        "repeated saves never triggered compaction/erase"
    );
    let mut store = Store::new(flash).unwrap();
    store.reset().unwrap();
    assert!(store.load().unwrap().is_none());
    let flash = store.into_inner();
    flash.assert_guards();
    assert!(flash.partition().iter().all(|&byte| byte == 0xff));
}

fn store_load(slot: &mut Flash) -> Option<Settings> {
    let flash = core::mem::take(slot);
    let mut store = Store::new(flash).unwrap();
    let loaded = store.load().unwrap();
    *slot = store.into_inner();
    loaded
}

#[test]
fn first_save_interruptions_recover_without_partial_commit() {
    let base = Flash::default().partition();
    let value = settings(7);
    fault_sweep(&base, None, &value);
}

#[test]
fn save_over_existing_interruptions_recover_old_or_new() {
    let base = prepared(1);
    let old = settings(0);
    let new = settings(1);
    fault_sweep(&base, Some(&old), &new);
}

#[test]
fn compaction_erase_interruptions_recover_old_or_new() {
    let mut flash = Flash::default();
    let mut compacted = false;
    for generation in 0..250u32 {
        let value = settings(generation);
        let base = flash.partition();
        let before_erase = flash.erase_calls;
        let mut store = Store::new(flash).unwrap();
        store.save(&value).unwrap();
        flash = store.into_inner();
        if flash.erase_calls > before_erase {
            let old = settings(generation - 1);
            fault_sweep(&base, Some(&old), &value);
            compacted = true;
            break;
        }
    }
    assert!(compacted, "test did not reach a compaction erase");
}

#[test]
fn reset_interruption_requires_retry_before_claiming_erasure() {
    let base = prepared(2);
    let mut flash = Flash::from_partition(&base);
    flash.fault = Some(Fault::Erase {
        call: 1,
        mode: Partial::Before,
    });
    let mut store = Store::new(flash).unwrap();
    assert!(store.reset().is_err());
    let mut flash = store.into_inner();
    flash.assert_guards();
    flash.reset_fault();

    flash.fault = Some(Fault::Erase {
        call: 2,
        mode: Partial::During,
    });
    let mut store = Store::new(flash).unwrap();
    assert!(store.reset().is_err());
    let mut flash = store.into_inner();
    flash.assert_guards();
    flash.reset_fault();

    let mut store = Store::new(flash).unwrap();
    store.reset().unwrap();
    assert!(store.load().unwrap().is_none());
    let flash = store.into_inner();
    flash.assert_guards();
    assert!(flash.partition().iter().all(|&byte| byte == 0xff));
}

#[test]
fn read_failures_and_corrupt_readback_are_not_acknowledged() {
    let base = prepared(1);
    let old = settings(0);
    let new = settings(1);

    let mut flash = Flash::from_partition(&base);
    flash.fault = Some(Fault::Read { call: 1 });
    let mut store = Store::new(flash).unwrap();
    assert!(store.load().is_err());
    let flash = store.into_inner();
    flash.assert_guards();

    let mut baseline = Flash::from_partition(&base);
    let mut store = Store::new(baseline.clone()).unwrap();
    store.save(&new).unwrap();
    baseline = store.into_inner();
    let writes = baseline.write_calls;
    baseline.assert_guards();

    for after in 0..=writes {
        let mut flash = Flash::from_partition(&base);
        flash.fault = Some(Fault::CorruptReadAfterWrites(after));
        let mut store = Store::new(flash).unwrap();
        let result = store.save(&new);
        let flash = store.into_inner();
        flash.assert_guards();
        assert!(
            result.is_err(),
            "corrupt readback was acknowledged after {after} writes"
        );
    }

    let mut flash = Flash::from_partition(&base);
    flash.fault = Some(Fault::Read { call: 1 });
    let mut store = Store::new(flash).unwrap();
    assert!(store.save(&new).is_err());
    let flash = store.into_inner();
    flash.assert_guards();
    let loaded = recover(flash).unwrap();
    assert!(loaded == Some(old) || loaded == Some(new));
}

#[test]
fn wrong_geometry_and_reset_verify() {
    let too_small = Flash {
        capacity: CAPACITY / 2,
        ..Flash::default()
    };
    assert_eq!(Store::new(too_small).err(), Some(Error::InvalidGeometry));
    let mut store = Store::new(Flash::default()).unwrap();
    store.save(&settings(3)).unwrap();
    store.reset().unwrap();
    assert!(store.load().unwrap().is_none());
}

#[test]
fn repeated_clean_wake_loads_after_compaction_do_not_mutate_flash() {
    let image = prepared(250);
    for _ in 0..10 {
        let mut flash = Flash::from_partition(&image);
        assert!(store_load(&mut flash) == Some(settings(249)));
        assert_eq!((flash.write_calls, flash.erase_calls), (0, 0));
        assert_eq!(flash.partition(), image);
        flash.assert_guards();
    }
}
