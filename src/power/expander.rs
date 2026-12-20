// SPDX-License-Identifier: Apache-2.0

//! Exclusive PCAL6416A owner and register-state tracker.
//!
//! The controller owns one `Expander`, serializing every board-bus operation
//! through it. Beyond transport, the owner distinguishes:
//!
//! - `desired`: the last full-byte value requested by a write, not yet
//!   confirmed by readback;
//! - `confirmed`: a readback value matching the desired byte, or a fresh
//!   observation when no desired byte is pending;
//! - `observed`: the latest byte actually read from the device.
//!
//! Any failed transaction invalidates confirmed/observed state because a
//! failed write may already have taken effect. Reset or fault invalidation
//! clears all state. Masked updates always read fresh bytes, write, and read
//! back; no code assumes read-modify-write is atomic or writes from a cache.

use super::{
    CLOCK_GATE, DISPLAY0, EXPANDER_ADDRESS, LatchError, PGOOD, bias, read_pair, read_register,
};
use embedded_hal::i2c::{ErrorType, I2c, Operation};

const TRACKED: usize = 18;

fn index(register: u8) -> Option<usize> {
    match register {
        0x00..=0x07 => Some(usize::from(register)),
        0x44..=0x4d => Some(8 + usize::from(register - 0x44)),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct RegisterState {
    pub(crate) desired: Option<u8>,
    pub(crate) confirmed: Option<u8>,
    pub(crate) observed: Option<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RegisterTracker {
    registers: [RegisterState; TRACKED],
    uncertain: bool,
}

impl Default for RegisterTracker {
    fn default() -> Self {
        Self {
            registers: [RegisterState::default(); TRACKED],
            uncertain: true,
        }
    }
}

impl RegisterTracker {
    pub(crate) fn state(&self, register: u8) -> Option<RegisterState> {
        index(register).map(|i| self.registers[i])
    }

    pub(crate) fn desired(&self, register: u8) -> Option<u8> {
        self.state(register).and_then(|s| s.desired)
    }

    pub(crate) fn confirmed(&self, register: u8) -> Option<u8> {
        self.state(register).and_then(|s| s.confirmed)
    }

    pub(crate) fn observed(&self, register: u8) -> Option<u8> {
        self.state(register).and_then(|s| s.observed)
    }

    pub(crate) fn uncertain(&self) -> bool {
        self.uncertain
    }

    fn read_success(&mut self, register: u8, value: u8) {
        let Some(i) = index(register) else {
            return;
        };
        let state = &mut self.registers[i];
        state.observed = Some(value);
        state.confirmed = Some(value);
        if state.desired.is_some_and(|desired| desired != value) {
            self.uncertain = true;
        }
    }

    fn write_success(&mut self, register: u8, value: u8) {
        let Some(i) = index(register) else {
            return;
        };
        self.registers[i].desired = Some(value);
        self.registers[i].confirmed = None;
    }

    fn invalidate(&mut self) {
        for state in &mut self.registers {
            state.confirmed = None;
            state.observed = None;
        }
        self.uncertain = true;
    }

    fn reset(&mut self) {
        self.registers = [RegisterState::default(); TRACKED];
        self.uncertain = true;
    }

    fn mark_verified(&mut self) {
        self.uncertain = false;
    }
}

impl RegisterTracker {
    fn transaction_succeeded(&mut self, operations: &[Operation<'_>]) {
        match operations {
            [Operation::Write(pointer), Operation::Read(data)] => {
                let Some(&first) = pointer.first() else {
                    self.invalidate();
                    return;
                };
                let mut register = first;
                for value in data.iter() {
                    self.read_success(register, *value);
                    register = register.wrapping_add(1);
                }
            }
            [Operation::Write(data)] => {
                let Some((&register, values)) = data.split_first() else {
                    self.invalidate();
                    return;
                };
                let mut register = register;
                for &value in values {
                    self.write_success(register, value);
                    register = register.wrapping_add(1);
                }
            }
            _ => self.invalidate(),
        }
    }
}

/// Owns the shared bus for one controller and tracks PCAL6416A register state.
pub(crate) struct Expander<I> {
    bus: I,
    tracker: RegisterTracker,
    transactions: u32,
}

impl<I> Expander<I> {
    pub(crate) fn new(bus: I) -> Self {
        Self {
            bus,
            tracker: RegisterTracker::default(),
            transactions: 0,
        }
    }

    pub(crate) fn transactions(&self) -> u32 {
        self.transactions
    }

    pub(crate) fn tracker(&self) -> &RegisterTracker {
        &self.tracker
    }

    /// Clear all desired/confirmed/observed state on fault or cleanup.
    pub(crate) fn invalidate(&mut self) {
        self.tracker.reset();
    }

    /// Clear confirmed/observed state after an uncertain write or mismatch.
    pub(crate) fn mark_uncertain(&mut self) {
        self.tracker.invalidate();
    }

    /// Called only after a complete live verification observed every owned
    /// register and input; the next uncertain operation invalidates again.
    pub(crate) fn mark_verified(&mut self) {
        self.tracker.mark_verified();
    }
}

#[cfg(test)]
impl<I> core::ops::Deref for Expander<I> {
    type Target = I;

    fn deref(&self) -> &Self::Target {
        &self.bus
    }
}

#[cfg(test)]
impl<I> core::ops::DerefMut for Expander<I> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.bus
    }
}

impl<I: I2c> ErrorType for Expander<I> {
    type Error = I::Error;
}

impl<I: I2c> I2c for Expander<I> {
    fn transaction(
        &mut self,
        address: u8,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Self::Error> {
        self.transactions = self.transactions.saturating_add(1);
        let result = self.bus.transaction(address, operations);
        if address == EXPANDER_ADDRESS {
            match result {
                Ok(()) => self.tracker.transaction_succeeded(operations),
                Err(error) => {
                    self.tracker.invalidate();
                    return Err(error);
                }
            }
        }
        result
    }
}

/// Masked read-modify-write with full-byte readback, preserving unrelated
/// bits from a fresh read. Never writes from cached state.
pub(crate) fn masked_update<I: I2c>(
    bus: &mut I,
    register: u8,
    owned_mask: u8,
    bits: u8,
) -> Result<(), LatchError<I::Error>> {
    let before = read_register(bus, register).map_err(LatchError::InitialRead)?;
    let expected = (before & !owned_mask) | (bits & owned_mask);
    if expected != before {
        bus.write(EXPANDER_ADDRESS, &[register, expected])
            .map_err(LatchError::Write)?;
    }
    let actual = read_register(bus, register).map_err(LatchError::VerifyRead)?;
    if actual != expected {
        return Err(LatchError::Mismatch { expected, actual });
    }
    Ok(())
}

/// Precomputed full-byte SPV output values from a verified scan session.
/// Construction requires a verified, non-uncertain owner with confirmed
/// output-port readbacks matching the controlled full-output display state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SpvPlan {
    high: u8,
    low: u8,
}

impl SpvPlan {
    pub(crate) fn from_verified<I>(owner: &Expander<I>) -> Option<Self> {
        if owner.tracker.uncertain() {
            return None;
        }
        let output0 = owner.tracker.confirmed(0x02)?;
        let output1 = owner.tracker.confirmed(0x03)?;
        if output0 & DISPLAY0 != bias::READY_DISPLAY || output1 & CLOCK_GATE != CLOCK_GATE {
            return None;
        }
        let high = (output0 & !DISPLAY0) | bias::READY_DISPLAY;
        let low = high & !bias::SPV_BIT;
        Some(Self { high, low })
    }

    pub(crate) fn value(&self, high: bool) -> u8 {
        if high { self.high } else { self.low }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum CachedSpvError<E> {
    Bus(E),
    ControlMismatch,
}

fn read<I: I2c>(bus: &mut I, register: u8) -> Result<[u8; 2], CachedSpvError<I::Error>> {
    read_pair(bus, register).map_err(CachedSpvError::Bus)
}

/// Conservative cached candidate: one precomputed write, output readback and
/// input readback (3 transactions). No pre-write state read means an
/// intervening configuration change or concurrent output change can be
/// overwritten by the cached full byte.
pub(crate) fn spv_cached_write<I: I2c>(
    bus: &mut I,
    plan: &SpvPlan,
    high: bool,
) -> Result<(), CachedSpvError<I::Error>> {
    let value = plan.value(high);
    bus.write(EXPANDER_ADDRESS, &[2, value])
        .map_err(CachedSpvError::Bus)?;
    let [output0, output1] = read(bus, 0x02)?;
    if output0 != value || output1 & CLOCK_GATE != CLOCK_GATE {
        return Err(CachedSpvError::ControlMismatch);
    }
    let [input0, input1] = read(bus, 0x00)?;
    if input0 & DISPLAY0 != value & DISPLAY0
        || input0 & PGOOD == 0
        || input1 & CLOCK_GATE != CLOCK_GATE
    {
        return Err(CachedSpvError::ControlMismatch);
    }
    Ok(())
}

/// More conservative cached candidate: verify the pre-write output matches
/// the plan's previous full byte, direction and input, write the precomputed
/// byte, then read back output (5 transactions; no post-write input read).
/// A concurrent output change before the write is detected here; a change
/// between the final pre-write read and the write can still be overwritten.
pub(crate) fn spv_cached_guarded<I: I2c>(
    bus: &mut I,
    plan: &SpvPlan,
    high: bool,
) -> Result<(), CachedSpvError<I::Error>> {
    let from = plan.value(!high);
    let to = plan.value(high);
    let [output0, output1] = read(bus, 0x02)?;
    if output0 != from || output1 & CLOCK_GATE != CLOCK_GATE {
        return Err(CachedSpvError::ControlMismatch);
    }
    let [direction0, direction1] = read(bus, 0x06)?;
    if direction0 & (DISPLAY0 | PGOOD) != PGOOD || direction1 & CLOCK_GATE != 0 {
        return Err(CachedSpvError::ControlMismatch);
    }
    let [input0, input1] = read(bus, 0x00)?;
    if input0 & DISPLAY0 != from & DISPLAY0
        || input0 & PGOOD == 0
        || input1 & CLOCK_GATE != CLOCK_GATE
    {
        return Err(CachedSpvError::ControlMismatch);
    }
    bus.write(EXPANDER_ADDRESS, &[2, to])
        .map_err(CachedSpvError::Bus)?;
    let [output0, output1] = read(bus, 0x02)?;
    if output0 != to || output1 & CLOCK_GATE != CLOCK_GATE {
        return Err(CachedSpvError::ControlMismatch);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

    struct Bus {
        registers: [u8; 18],
        fail_read: bool,
        fail_write: bool,
        ignore_write: bool,
        transactions: usize,
    }

    impl Bus {
        fn new() -> Self {
            Self {
                registers: [0; 18],
                fail_read: false,
                fail_write: false,
                ignore_write: false,
                transactions: 0,
            }
        }

        fn slot(register: u8) -> Option<usize> {
            index(register)
        }
    }

    impl ErrorType for Bus {
        type Error = ErrorKind;
    }

    impl I2c for Bus {
        fn transaction(
            &mut self,
            address: u8,
            operations: &mut [Operation<'_>],
        ) -> Result<(), Self::Error> {
            assert_eq!(address, EXPANDER_ADDRESS);
            self.transactions += 1;
            match operations {
                [Operation::Write(pointer), Operation::Read(data)] => {
                    if self.fail_read {
                        return Err(ErrorKind::Other);
                    }
                    let mut register = pointer[0];
                    for value in data.iter_mut() {
                        *value = Self::slot(register).map(|i| self.registers[i]).unwrap_or(0);
                        register = register.wrapping_add(1);
                    }
                    Ok(())
                }
                [Operation::Write(data)] => {
                    let register = data[0];
                    if self.fail_write {
                        return Err(ErrorKind::Other);
                    }
                    if !self.ignore_write
                        && let Some(i) = Self::slot(register)
                    {
                        self.registers[i] = data[1];
                    }
                    Ok(())
                }
                _ => panic!("unexpected transaction"),
            }
        }
    }

    #[test]
    fn tracks_desired_observed_and_confirmed_without_assuming_rmw() {
        let mut owner = Expander::new(Bus::new());
        assert!(owner.tracker().uncertain());
        assert_eq!(owner.tracker().desired(0x44), None);

        masked_update(&mut owner, 0x44, 0x80, 0x80).unwrap();
        let state = owner.tracker().state(0x44).unwrap();
        assert_eq!(state.desired, Some(0x80));
        assert_eq!(state.confirmed, Some(0x80));
        assert_eq!(state.observed, Some(0x80));
        assert_eq!(owner.tracker().observed(0x45), None);
        assert!(owner.tracker().uncertain());

        owner.mark_verified();
        assert!(!owner.tracker().uncertain());
    }

    #[test]
    fn preserves_unrelated_bits_and_never_writes_from_cache() {
        let mut owner = Expander::new(Bus::new());
        owner.bus.registers[index(0x44).unwrap()] = 0x35;
        masked_update(&mut owner, 0x44, 0x80, 0x80).unwrap();
        assert_eq!(owner.bus.registers[index(0x44).unwrap()], 0xb5);
        assert_eq!(owner.tracker().confirmed(0x44), Some(0xb5));

        // An intervening external change must be preserved by a fresh read.
        owner.bus.registers[index(0x44).unwrap()] = 0x6a;
        masked_update(&mut owner, 0x44, 0x80, 0x00).unwrap();
        assert_eq!(owner.bus.registers[index(0x44).unwrap()], 0x6a);
        assert_eq!(owner.tracker().state(0x44).unwrap().observed, Some(0x6a));
        assert_eq!(owner.tracker().state(0x44).unwrap().confirmed, Some(0x6a));
    }

    #[test]
    fn ignored_write_is_caught_by_readback_mismatch() {
        let mut owner = Expander::new(Bus::new());
        owner.bus.ignore_write = true;
        owner.bus.registers[index(0x4a).unwrap()] = 0x80;
        assert_eq!(
            masked_update(&mut owner, 0x4a, 0x80, 0x00),
            Err(LatchError::Mismatch {
                expected: 0x00,
                actual: 0x80
            })
        );
        assert!(owner.tracker().uncertain());
        assert_eq!(owner.tracker().confirmed(0x4a), Some(0x80));
        assert_eq!(owner.tracker().desired(0x4a), Some(0x00));
    }

    #[test]
    fn failed_transaction_invalidates_confirmed_and_observed_state() {
        for fail_write in [false, true] {
            let mut owner = Expander::new(Bus::new());
            masked_update(&mut owner, 0x44, 0x80, 0x80).unwrap();
            if fail_write {
                owner.bus.fail_write = true;
                assert_eq!(
                    masked_update(&mut owner, 0x44, 0x80, 0x00),
                    Err(LatchError::Write(ErrorKind::Other))
                );
            } else {
                owner.bus.fail_read = true;
                assert_eq!(
                    masked_update(&mut owner, 0x44, 0x80, 0x00),
                    Err(LatchError::InitialRead(ErrorKind::Other))
                );
            }
            let state = owner.tracker().state(0x44).unwrap();
            assert_eq!(state.confirmed, None);
            assert_eq!(state.observed, None);
            assert!(owner.tracker().uncertain());
            owner.invalidate();
            assert_eq!(owner.tracker().desired(0x44), None);
        }
    }

    #[test]
    fn mismatch_on_read_invalidates_confirmed_and_sets_uncertain() {
        let mut owner = Expander::new(Bus::new());
        owner.bus.registers[index(2).unwrap()] = 0xc0;
        let mut expected = [0; 2];
        owner
            .write_read(EXPANDER_ADDRESS, &[2], &mut expected)
            .unwrap();
        assert_eq!(expected, [0xc0, 0x00]);
        assert_eq!(owner.tracker().state(2).unwrap().desired, None);
        assert_eq!(owner.tracker().confirmed(2), Some(0xc0));

        owner.write(EXPANDER_ADDRESS, &[2, 0xc1]).unwrap();
        owner.bus.registers[index(2).unwrap()] = 0xc2;
        owner
            .write_read(EXPANDER_ADDRESS, &[2], &mut expected)
            .unwrap();
        assert_eq!(expected[0], 0xc2);
        assert_eq!(owner.tracker().desired(2), Some(0xc1));
        assert_eq!(owner.tracker().observed(2), Some(0xc2));
        assert_eq!(owner.tracker().confirmed(2), Some(0xc2));
        assert!(owner.tracker().uncertain());
    }
}
