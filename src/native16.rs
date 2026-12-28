// SPDX-License-Identifier: Apache-2.0

//! Pure planning, ownership and failure-state logic for native16 BCK rows.
//! No hardware access; target code uses these transitions directly.

use crate::{HEIGHT, compact_frame::NATIVE16_ROW_BYTES, waveform::PHASES};

pub(crate) const NATIVE_SLOT_BYTES: usize = NATIVE16_ROW_BYTES;
pub(crate) const NATIVE_SLOT_COUNT: usize = 2;
pub(crate) const NATIVE_ARENA_BYTES: usize = NATIVE_SLOT_BYTES * NATIVE_SLOT_COUNT;

pub(crate) const CLOCK_FIELDS_MASK: u32 = 0x002f_ffff;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum NativeClock {
    Mhz8,
    Mhz13_33,
    Mhz16,
}

impl NativeClock {
    pub(crate) const fn request_hz(self) -> u32 {
        match self {
            Self::Mhz8 => 8_000_000,
            Self::Mhz13_33 => 13_333_333,
            Self::Mhz16 => 16_000_000,
        }
    }

    pub(crate) const fn expected_clock_masked(self) -> u32 {
        match self {
            Self::Mhz8 => 0x0000_400a,
            Self::Mhz13_33 => 0x0000_4006,
            Self::Mhz16 => 0x0000_4005,
        }
    }

    pub(crate) const fn matches(self, value: u32) -> bool {
        value & CLOCK_FIELDS_MASK == self.expected_clock_masked()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SlotState {
    CpuOwned,
    DmaActive,
    Quarantined,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NativeFlowError {
    InvalidSlot,
    InvalidRows,
    Faulted,
    SlotBusy,
    SlotQuarantined,
    SlotNotActive,
    DmaAlreadyActive,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct NativeSlots {
    slots: [SlotState; NATIVE_SLOT_COUNT],
    faulted: bool,
}

impl NativeSlots {
    pub(crate) const fn new() -> Self {
        Self {
            slots: [SlotState::CpuOwned; NATIVE_SLOT_COUNT],
            faulted: false,
        }
    }

    pub(crate) const fn faulted(&self) -> bool {
        self.faulted
    }

    pub(crate) const fn state(&self, slot: usize) -> Option<SlotState> {
        if slot < NATIVE_SLOT_COUNT {
            Some(self.slots[slot])
        } else {
            None
        }
    }

    pub(crate) fn take_for_fill(&mut self, slot: usize) -> Result<(), NativeFlowError> {
        if self.faulted {
            return Err(NativeFlowError::Faulted);
        }
        match self.state(slot).ok_or(NativeFlowError::InvalidSlot)? {
            SlotState::CpuOwned => Ok(()),
            SlotState::DmaActive => Err(NativeFlowError::SlotBusy),
            SlotState::Quarantined => Err(NativeFlowError::SlotQuarantined),
        }
    }

    pub(crate) fn begin_dma(&mut self, slot: usize) -> Result<(), NativeFlowError> {
        if self.faulted {
            return Err(NativeFlowError::Faulted);
        }
        match self.state(slot).ok_or(NativeFlowError::InvalidSlot)? {
            SlotState::CpuOwned => {}
            SlotState::DmaActive => return Err(NativeFlowError::SlotBusy),
            SlotState::Quarantined => return Err(NativeFlowError::SlotQuarantined),
        }
        if self
            .slots
            .iter()
            .enumerate()
            .any(|(index, state)| index != slot && *state == SlotState::DmaActive)
        {
            return Err(NativeFlowError::DmaAlreadyActive);
        }
        self.slots[slot] = SlotState::DmaActive;
        Ok(())
    }

    pub(crate) fn stop_verified(&mut self, slot: usize) -> Result<(), NativeFlowError> {
        if self.faulted {
            return Err(NativeFlowError::Faulted);
        }
        match self.state(slot).ok_or(NativeFlowError::InvalidSlot)? {
            SlotState::DmaActive => {
                self.slots[slot] = SlotState::CpuOwned;
                Ok(())
            }
            SlotState::CpuOwned => Err(NativeFlowError::SlotNotActive),
            SlotState::Quarantined => Err(NativeFlowError::SlotQuarantined),
        }
    }

    pub(crate) fn abort(&mut self) {
        self.faulted = true;
        self.slots = [SlotState::Quarantined; NATIVE_SLOT_COUNT];
    }
}

impl Default for NativeSlots {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum NativeRowMode {
    SequentialPrefilled,
    SequentialChanging,
    OverlappedPrefilled,
    OverlappedChanging,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct NativeTimingStat {
    pub sum_cycles: u64,
    pub min_cycles: u32,
    pub max_cycles: u32,
    pub samples: u32,
}

impl NativeTimingStat {
    pub const EMPTY: Self = Self {
        sum_cycles: 0,
        min_cycles: u32::MAX,
        max_cycles: 0,
        samples: 0,
    };

    pub(crate) fn record(&mut self, cycles: u32) {
        self.sum_cycles = self.sum_cycles.saturating_add(u64::from(cycles));
        self.min_cycles = self.min_cycles.min(cycles);
        self.max_cycles = self.max_cycles.max(cycles);
        self.samples = self.samples.saturating_add(1);
    }

    pub fn minimum_cycles(&self) -> u32 {
        if self.samples == 0 {
            0
        } else {
            self.min_cycles
        }
    }

    pub fn mean_cycles(&self) -> u32 {
        if self.samples == 0 {
            0
        } else {
            (self.sum_cycles / u64::from(self.samples)).min(u64::from(u32::MAX)) as u32
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct NativeRowCaseReport {
    pub mode: NativeRowMode,
    pub phases: u8,
    pub rows: u32,
    pub elapsed_cycles: u64,
    pub elapsed_us: u64,
    pub precheck: NativeTimingStat,
    pub reset: NativeTimingStat,
    pub descriptor: NativeTimingStat,
    pub start: NativeTimingStat,
    pub eof_wait: NativeTimingStat,
    pub drain_wait: NativeTimingStat,
    pub eof_to_idle: NativeTimingStat,
    pub stop: NativeTimingStat,
    pub latch: NativeTimingStat,
    pub producer: NativeTimingStat,
    pub handoff: NativeTimingStat,
    pub row_period: NativeTimingStat,
    pub row_period_p50_cycles: u32,
    pub row_period_p95_cycles: u32,
    pub row_period_p99_cycles: u32,
    pub row_period_samples: u32,
    pub producer_budget_us: u64,
    pub max_producer_us: u64,
    pub missed_deadlines: u32,
    pub lut_setup: NativeTimingStat,
    pub validated: bool,
    pub cpu_hz: u32,
    pub row_bytes: u32,
    pub slot_storage_bytes: u32,
    pub clkm_conf: u32,
    pub sample_rate_conf: u32,
    pub fifo_conf: u32,
    pub conf1: u32,
}

impl NativeRowCaseReport {
    pub const NO_PRODUCER_BUDGET: u64 = u64::MAX;
    pub(crate) const EMPTY: Self = Self {
        mode: NativeRowMode::SequentialPrefilled,
        phases: 0,
        rows: 0,
        elapsed_cycles: 0,
        elapsed_us: 0,
        precheck: NativeTimingStat::EMPTY,
        reset: NativeTimingStat::EMPTY,
        descriptor: NativeTimingStat::EMPTY,
        start: NativeTimingStat::EMPTY,
        eof_wait: NativeTimingStat::EMPTY,
        drain_wait: NativeTimingStat::EMPTY,
        eof_to_idle: NativeTimingStat::EMPTY,
        stop: NativeTimingStat::EMPTY,
        latch: NativeTimingStat::EMPTY,
        producer: NativeTimingStat::EMPTY,
        handoff: NativeTimingStat::EMPTY,
        row_period: NativeTimingStat::EMPTY,
        row_period_p50_cycles: 0,
        row_period_p95_cycles: 0,
        row_period_p99_cycles: 0,
        row_period_samples: 0,
        producer_budget_us: Self::NO_PRODUCER_BUDGET,
        max_producer_us: 0,
        missed_deadlines: 0,
        lut_setup: NativeTimingStat::EMPTY,
        validated: false,
        cpu_hz: 0,
        row_bytes: NATIVE16_ROW_BYTES as u32,
        slot_storage_bytes: NATIVE_ARENA_BYTES as u32,
        clkm_conf: 0,
        sample_rate_conf: 0,
        fifo_conf: 0,
        conf1: 0,
    };
}

impl NativeRowMode {
    pub(crate) const fn overlapped(self) -> bool {
        matches!(self, Self::OverlappedPrefilled | Self::OverlappedChanging)
    }

    pub(crate) const fn changing(self) -> bool {
        matches!(self, Self::SequentialChanging | Self::OverlappedChanging)
    }
}

pub(crate) const EXPECTED_NATIVE_CL: i16 = 336;
pub(crate) const EXPECTED_NATIVE_SPH_LOW: i16 = 320;
pub(crate) const EXPECTED_NATIVE_LE: i16 = 1;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct PadCountValues {
    pub cl: i16,
    pub sph_low: i16,
    pub le: i16,
    pub d0_high: i16,
    pub d1_high: i16,
}

impl PadCountValues {
    pub const ZERO: Self = Self {
        cl: 0,
        sph_low: 0,
        le: 0,
        d0_high: 0,
        d1_high: 0,
    };
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct NativeReleaseReport {
    pub driven_high: bool,
    pub handover_high: bool,
    pub released_high: bool,
    pub cl_before_disconnect: i16,
    pub cl_after_disconnect: i16,
    pub cl_before_release: i16,
    pub cl_after_release: i16,
}

impl NativeReleaseReport {
    pub fn matches(&self, expected_cl: i16) -> bool {
        !self.driven_high
            && !self.handover_high
            && self.released_high
            && self.cl_before_disconnect == expected_cl
            && self.cl_after_disconnect == expected_cl
            && self.cl_before_release == expected_cl
            && self.cl_after_release == expected_cl
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum NativeLogicStage {
    One,
    TwoAsymmetric,
    ThirtyTwo,
    SevenTwenty,
    Image,
}

impl NativeLogicStage {
    pub const fn rows(self) -> u32 {
        match self {
            Self::One => 1,
            Self::TwoAsymmetric => 2,
            Self::ThirtyTwo => 32,
            Self::SevenTwenty => 720,
            Self::Image => (HEIGHT * PHASES) as u32,
        }
    }

    pub const fn phases(self) -> u8 {
        match self {
            Self::Image => PHASES as u8,
            _ => 1,
        }
    }

    pub const fn rows_per_phase(self) -> usize {
        match self {
            Self::Image => HEIGHT,
            Self::One => 1,
            Self::TwoAsymmetric => 2,
            Self::ThirtyTwo => 32,
            Self::SevenTwenty => HEIGHT,
        }
    }

    pub(crate) const fn source_row(self, row: usize) -> usize {
        match self {
            Self::One => 144,
            Self::TwoAsymmetric => {
                if row == 0 {
                    144
                } else {
                    21
                }
            }
            Self::ThirtyTwo => {
                if row.is_multiple_of(2) {
                    144
                } else {
                    21
                }
            }
            Self::SevenTwenty | Self::Image => row,
        }
    }

    pub(crate) const fn phase_index(self, ordinal: u8) -> usize {
        match self {
            Self::Image => ordinal as usize,
            _ => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct NativeLogicReport {
    pub stage: NativeLogicStage,
    pub rows: u32,
    pub phases: u8,
    pub first: PadCountValues,
    pub last: PadCountValues,
    pub max_d0_high: i16,
    pub max_d1_high: i16,
    pub release: NativeReleaseReport,
    pub timing: NativeRowCaseReport,
    pub validated: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct NativeRunConfig {
    pub(crate) rows: usize,
    pub(crate) mode: NativeRowMode,
    pub(crate) producer_budget_us: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NativeRunError<E> {
    Flow(NativeFlowError),
    Io(E),
    ProducerLate { elapsed_us: u64, budget_us: u64 },
}

pub(crate) trait NativeRowIo {
    type Error;
    type Mark: Copy;

    fn precheck(&mut self, row: usize) -> Result<(), Self::Error>;
    fn reset(&mut self, row: usize) -> Result<(), Self::Error>;
    fn prepare(&mut self, slot: usize, row: usize) -> Result<(), Self::Error>;
    fn start(&mut self, slot: usize, row: usize) -> Result<Self::Mark, Self::Error>;
    fn fill(&mut self, slot: usize, row: usize) -> Result<u64, Self::Error>;
    fn finish(&mut self, slot: usize, mark: Self::Mark, row: usize) -> Result<(), Self::Error>;
    fn latch(&mut self, slot: usize, row: usize) -> Result<(), Self::Error>;
}

pub(crate) fn producer_late(elapsed_us: u64, budget_us: Option<u64>) -> Option<(u64, u64)> {
    match budget_us {
        Some(budget_us) if elapsed_us >= budget_us => Some((elapsed_us, budget_us)),
        _ => None,
    }
}

pub(crate) fn start_status_clean(total_eof: bool, dscr_err: bool) -> bool {
    !total_eof && !dscr_err
}

pub(crate) fn eof_observed(total_eof: bool, dscr_err: bool) -> Result<bool, bool> {
    if dscr_err { Err(true) } else { Ok(total_eof) }
}

pub(crate) fn drain_idle(tx_idle: bool, dscr_err: bool) -> Result<bool, bool> {
    if dscr_err { Err(true) } else { Ok(tx_idle) }
}

pub(crate) fn stopped_after_stop(
    tx_start: bool,
    tx_idle: bool,
    dscr_err: bool,
) -> Result<bool, bool> {
    if dscr_err {
        Err(true)
    } else {
        Ok(!tx_start && tx_idle)
    }
}

pub(crate) fn eof_descriptor_matches(expected: u32, observed: u32) -> bool {
    expected == observed
}

pub(crate) fn run_native_rows<Io: NativeRowIo>(
    io: &mut Io,
    slots: &mut NativeSlots,
    config: NativeRunConfig,
) -> Result<(), NativeRunError<Io::Error>> {
    if config.rows == 0 {
        slots.abort();
        return Err(NativeRunError::Flow(NativeFlowError::InvalidRows));
    }
    if slots.faulted() {
        return Err(NativeRunError::Flow(NativeFlowError::Faulted));
    }
    let result = run_rows_inner(io, slots, config);
    if result.is_err() {
        slots.abort();
    }
    result
}

fn run_rows_inner<Io: NativeRowIo>(
    io: &mut Io,
    slots: &mut NativeSlots,
    config: NativeRunConfig,
) -> Result<(), NativeRunError<Io::Error>> {
    let changing = config.mode.changing();
    let overlapped = config.mode.overlapped();
    let mut active = 0usize;
    if changing {
        slots.take_for_fill(active).map_err(NativeRunError::Flow)?;
        let elapsed_us = io.fill(active, 0).map_err(NativeRunError::Io)?;
        if let Some((elapsed_us, budget_us)) = producer_late(elapsed_us, config.producer_budget_us)
        {
            return Err(NativeRunError::ProducerLate {
                elapsed_us,
                budget_us,
            });
        }
    }
    for row in 0..config.rows {
        io.precheck(row).map_err(NativeRunError::Io)?;
        slots.begin_dma(active).map_err(NativeRunError::Flow)?;
        io.reset(row).map_err(NativeRunError::Io)?;
        io.prepare(active, row).map_err(NativeRunError::Io)?;
        let mark = io.start(active, row).map_err(NativeRunError::Io)?;
        let next = 1 - active;
        if overlapped && changing && row + 1 < config.rows {
            slots.take_for_fill(next).map_err(NativeRunError::Flow)?;
            let elapsed_us = io.fill(next, row + 1).map_err(NativeRunError::Io)?;
            if let Some((elapsed_us, budget_us)) =
                producer_late(elapsed_us, config.producer_budget_us)
            {
                return Err(NativeRunError::ProducerLate {
                    elapsed_us,
                    budget_us,
                });
            }
        }
        io.finish(active, mark, row).map_err(NativeRunError::Io)?;
        slots.stop_verified(active).map_err(NativeRunError::Flow)?;
        io.latch(active, row).map_err(NativeRunError::Io)?;
        if !overlapped && changing && row + 1 < config.rows {
            slots.take_for_fill(next).map_err(NativeRunError::Flow)?;
            let elapsed_us = io.fill(next, row + 1).map_err(NativeRunError::Io)?;
            if let Some((elapsed_us, budget_us)) =
                producer_late(elapsed_us, config.producer_budget_us)
            {
                return Err(NativeRunError::ProducerLate {
                    elapsed_us,
                    budget_us,
                });
            }
        }
        active = next;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use std::vec::Vec;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Call {
        Precheck,
        Reset,
        Prepare(usize),
        Start(usize),
        Fill(usize, usize),
        Finish(usize),
        Latch(usize),
    }

    #[derive(Debug, Eq, PartialEq)]
    enum FakeError {
        Injected,
    }

    struct FakeIo {
        calls: Vec<Call>,
        fail_at: Option<usize>,
        fill_elapsed: u64,
        next_call: usize,
        active_dma: Option<usize>,
    }

    impl FakeIo {
        fn new() -> Self {
            Self {
                calls: Vec::new(),
                fail_at: None,
                fill_elapsed: 10,
                next_call: 0,
                active_dma: None,
            }
        }

        fn fail_at(mut self, index: usize) -> Self {
            self.fail_at = Some(index);
            self
        }

        fn call(&mut self, call: Call) -> Result<(), FakeError> {
            let index = self.next_call;
            self.next_call += 1;
            if self.fail_at == Some(index) {
                Err(FakeError::Injected)
            } else {
                self.calls.push(call);
                Ok(())
            }
        }
    }

    impl NativeRowIo for FakeIo {
        type Error = FakeError;
        type Mark = usize;

        fn precheck(&mut self, _row: usize) -> Result<(), Self::Error> {
            self.call(Call::Precheck)
        }

        fn reset(&mut self, _row: usize) -> Result<(), Self::Error> {
            self.call(Call::Reset)
        }

        fn prepare(&mut self, slot: usize, _row: usize) -> Result<(), Self::Error> {
            self.call(Call::Prepare(slot))
        }

        fn start(&mut self, slot: usize, _row: usize) -> Result<Self::Mark, Self::Error> {
            self.call(Call::Start(slot))?;
            assert!(self.active_dma.is_none());
            self.active_dma = Some(slot);
            Ok(self.next_call)
        }

        fn fill(&mut self, slot: usize, row: usize) -> Result<u64, Self::Error> {
            self.call(Call::Fill(slot, row))?;
            if let Some(active) = self.active_dma {
                assert_ne!(active, slot);
            }
            Ok(self.fill_elapsed)
        }

        fn finish(
            &mut self,
            slot: usize,
            _mark: Self::Mark,
            _row: usize,
        ) -> Result<(), Self::Error> {
            self.call(Call::Finish(slot))?;
            assert_eq!(self.active_dma, Some(slot));
            self.active_dma = None;
            Ok(())
        }

        fn latch(&mut self, slot: usize, _row: usize) -> Result<(), Self::Error> {
            self.call(Call::Latch(slot))?;
            assert!(self.active_dma.is_none());
            Ok(())
        }
    }

    fn config(rows: usize, mode: NativeRowMode) -> NativeRunConfig {
        NativeRunConfig {
            rows,
            mode,
            producer_budget_us: Some(100),
        }
    }

    #[test]
    fn native_clock_readback_matches_hal_halved_mclk_dividers() {
        let mut values = [0u32; 3];
        for (clock, request_hz, divider) in [
            (NativeClock::Mhz16, 16_000_000, 5u32),
            (NativeClock::Mhz13_33, 13_333_333, 6),
            (NativeClock::Mhz8, 8_000_000, 10),
        ] {
            assert_eq!(clock.request_hz(), request_hz);
            let expected = divider | (1 << 14);
            assert_eq!(clock.expected_clock_masked(), expected);
            assert!(clock.matches(0x0010_0000 | expected));
            assert!(!clock.matches(0x0030_0000 | expected));
            assert!(!clock.matches(0x0010_0000 | expected ^ 1));
            assert!(!clock.matches(0x0010_0000 | expected ^ (1 << 21)));
            values[divider as usize % 3] = expected;
        }
        assert_ne!(values[0], values[1]);
        assert_ne!(values[1], values[2]);
        assert!(!NativeClock::Mhz16.matches(0x0010_8102));
        assert!(!NativeClock::Mhz8.matches(0x0010_8102));
    }

    #[test]
    fn slot_ownership_rejects_active_quarantined_and_double_dma() {
        let mut slots = NativeSlots::new();
        assert_eq!(slots.state(0), Some(SlotState::CpuOwned));
        assert_eq!(slots.state(1), Some(SlotState::CpuOwned));
        assert_eq!(slots.state(2), None);
        assert_eq!(slots.take_for_fill(2), Err(NativeFlowError::InvalidSlot));
        assert_eq!(slots.begin_dma(0), Ok(()));
        assert_eq!(slots.state(0), Some(SlotState::DmaActive));
        assert_eq!(slots.take_for_fill(0), Err(NativeFlowError::SlotBusy));
        assert_eq!(slots.begin_dma(0), Err(NativeFlowError::SlotBusy));
        assert_eq!(slots.begin_dma(1), Err(NativeFlowError::DmaAlreadyActive));
        assert_eq!(slots.take_for_fill(1), Ok(()));
        assert_eq!(slots.stop_verified(1), Err(NativeFlowError::SlotNotActive));
        assert_eq!(slots.stop_verified(0), Ok(()));
        assert_eq!(slots.state(0), Some(SlotState::CpuOwned));
        slots.abort();
        assert!(slots.faulted());
        assert_eq!(slots.state(0), Some(SlotState::Quarantined));
        assert_eq!(slots.state(1), Some(SlotState::Quarantined));
        assert_eq!(slots.begin_dma(0), Err(NativeFlowError::Faulted));
        assert_eq!(slots.take_for_fill(1), Err(NativeFlowError::Faulted));
        assert_eq!(slots.stop_verified(0), Err(NativeFlowError::Faulted));
    }

    #[test]
    fn healthy_modes_fill_only_inactive_slot_and_stop_before_latch() {
        let row0 = [
            Call::Precheck,
            Call::Reset,
            Call::Prepare(0),
            Call::Start(0),
            Call::Finish(0),
            Call::Latch(0),
        ];
        let row1 = [
            Call::Precheck,
            Call::Reset,
            Call::Prepare(1),
            Call::Start(1),
            Call::Finish(1),
            Call::Latch(1),
        ];
        let sequential_overlapped_expected = std::vec![
            Call::Precheck,
            Call::Reset,
            Call::Prepare(0),
            Call::Start(0),
            Call::Finish(0),
            Call::Latch(0),
            Call::Precheck,
            Call::Reset,
            Call::Prepare(1),
            Call::Start(1),
            Call::Finish(1),
            Call::Latch(1),
        ];
        let sequential_changing_expected = std::vec![
            Call::Fill(0, 0),
            row0[0],
            row0[1],
            row0[2],
            row0[3],
            row0[4],
            row0[5],
            Call::Fill(1, 1),
            row1[0],
            row1[1],
            row1[2],
            row1[3],
            row1[4],
            row1[5],
        ];
        let overlapped_changing_expected = std::vec![
            Call::Fill(0, 0),
            row0[0],
            row0[1],
            row0[2],
            row0[3],
            Call::Fill(1, 1),
            row0[4],
            row0[5],
            row1[0],
            row1[1],
            row1[2],
            row1[3],
            row1[4],
            row1[5],
        ];
        for (mode, expected) in [
            (
                NativeRowMode::SequentialPrefilled,
                sequential_overlapped_expected.clone(),
            ),
            (
                NativeRowMode::OverlappedPrefilled,
                sequential_overlapped_expected.clone(),
            ),
            (
                NativeRowMode::SequentialChanging,
                sequential_changing_expected,
            ),
            (
                NativeRowMode::OverlappedChanging,
                overlapped_changing_expected,
            ),
        ] {
            let mut io = FakeIo::new();
            let mut slots = NativeSlots::new();
            run_native_rows(&mut io, &mut slots, config(2, mode)).unwrap();
            assert_eq!(io.calls, expected, "mode {mode:?}");
            assert!(!slots.faulted());
            assert_eq!(slots.state(0), Some(SlotState::CpuOwned));
            assert_eq!(slots.state(1), Some(SlotState::CpuOwned));
        }
    }

    #[test]
    fn every_injected_transition_failure_quarantines_and_stops_further_work() {
        for mode in [
            NativeRowMode::SequentialPrefilled,
            NativeRowMode::SequentialChanging,
            NativeRowMode::OverlappedPrefilled,
            NativeRowMode::OverlappedChanging,
        ] {
            let mut healthy = FakeIo::new();
            let mut healthy_slots = NativeSlots::new();
            run_native_rows(&mut healthy, &mut healthy_slots, config(3, mode)).unwrap();
            let total_calls = healthy.calls.len();
            for fail_at in 0..total_calls {
                let mut io = FakeIo::new().fail_at(fail_at);
                let mut slots = NativeSlots::new();
                assert_eq!(
                    run_native_rows(&mut io, &mut slots, config(3, mode)),
                    Err(NativeRunError::Io(FakeError::Injected)),
                    "mode {mode:?} fail_at {fail_at}"
                );
                assert!(slots.faulted());
                assert_eq!(slots.state(0), Some(SlotState::Quarantined));
                assert_eq!(slots.state(1), Some(SlotState::Quarantined));
                assert_eq!(io.calls.len(), fail_at);
                assert_eq!(slots.take_for_fill(0), Err(NativeFlowError::Faulted));
                let after_calls = io.calls.len();
                let mut retry_io = FakeIo::new();
                assert_eq!(
                    run_native_rows(&mut retry_io, &mut slots, config(1, mode)),
                    Err(NativeRunError::Flow(NativeFlowError::Faulted))
                );
                assert_eq!(retry_io.calls.len(), 0);
                assert_eq!(io.calls.len(), after_calls);
            }
        }
    }

    #[test]
    fn producer_late_latches_at_budget_and_rejects_zero_rows() {
        for mode in [
            NativeRowMode::SequentialChanging,
            NativeRowMode::OverlappedChanging,
        ] {
            let mut io = FakeIo::new();
            io.fill_elapsed = 100;
            let mut slots = NativeSlots::new();
            assert_eq!(
                run_native_rows(&mut io, &mut slots, config(2, mode)),
                Err(NativeRunError::ProducerLate {
                    elapsed_us: 100,
                    budget_us: 100
                })
            );
            assert!(slots.faulted());
            assert_eq!(slots.state(0), Some(SlotState::Quarantined));
            assert_eq!(io.calls, std::vec![Call::Fill(0, 0)]);
            let mut io = FakeIo::new();
            io.fill_elapsed = 99;
            let mut slots = NativeSlots::new();
            assert_eq!(
                run_native_rows(&mut io, &mut slots, config(2, mode)),
                Ok(())
            );
            assert!(!slots.faulted());
        }
        let mut io = FakeIo::new();
        let mut slots = NativeSlots::new();
        assert_eq!(
            run_native_rows(
                &mut io,
                &mut slots,
                config(0, NativeRowMode::OverlappedPrefilled)
            ),
            Err(NativeRunError::Flow(NativeFlowError::InvalidRows))
        );
        assert!(slots.faulted());
        assert!(io.calls.is_empty());
    }

    #[test]
    fn status_predicates_distinguish_stale_eof_descriptor_error_and_stop() {
        assert!(start_status_clean(false, false));
        assert!(!start_status_clean(true, false));
        assert!(!start_status_clean(false, true));
        assert!(!start_status_clean(true, true));
        assert_eq!(eof_observed(false, false), Ok(false));
        assert_eq!(eof_observed(true, false), Ok(true));
        assert_eq!(eof_observed(false, true), Err(true));
        assert_eq!(eof_observed(true, true), Err(true));
        assert_eq!(drain_idle(false, false), Ok(false));
        assert_eq!(drain_idle(true, false), Ok(true));
        assert_eq!(drain_idle(true, true), Err(true));
        assert_eq!(stopped_after_stop(false, true, false), Ok(true));
        assert_eq!(stopped_after_stop(true, true, false), Ok(false));
        assert_eq!(stopped_after_stop(false, false, false), Ok(false));
        assert_eq!(stopped_after_stop(false, true, true), Err(true));
        assert!(eof_descriptor_matches(0x3ffb_8000, 0x3ffb_8000));
        assert!(!eof_descriptor_matches(0x3ffb_8000, 0x3ffb_800c));
    }

    #[test]
    fn logic_stages_and_release_gate_match_expected_sequences() {
        assert_eq!(NativeLogicStage::One.rows(), 1);
        assert_eq!(NativeLogicStage::TwoAsymmetric.rows(), 2);
        assert_eq!(NativeLogicStage::ThirtyTwo.rows(), 32);
        assert_eq!(NativeLogicStage::SevenTwenty.rows(), 720);
        assert_eq!(NativeLogicStage::Image.rows(), 6480);
        assert_eq!(NativeLogicStage::Image.phases(), PHASES as u8);
        assert_eq!(NativeLogicStage::Image.rows_per_phase(), HEIGHT);
        assert_eq!(NativeLogicStage::ThirtyTwo.source_row(30), 144);
        assert_eq!(NativeLogicStage::ThirtyTwo.source_row(31), 21);
        assert_eq!(NativeLogicStage::One.source_row(0), 144);
        assert_eq!(NativeLogicStage::TwoAsymmetric.source_row(0), 144);
        assert_eq!(NativeLogicStage::TwoAsymmetric.source_row(1), 21);
        assert_eq!(NativeLogicStage::SevenTwenty.source_row(719), 719);
        assert_eq!(NativeLogicStage::Image.source_row(719), 719);
        assert_eq!(NativeLogicStage::One.phase_index(0), 4);
        assert_eq!(NativeLogicStage::Image.phase_index(0), 0);
        assert_eq!(NativeLogicStage::Image.phase_index(8), 8);
        let mut release = NativeReleaseReport {
            driven_high: false,
            handover_high: false,
            released_high: true,
            cl_before_disconnect: 336,
            cl_after_disconnect: 336,
            cl_before_release: 336,
            cl_after_release: 336,
        };
        assert!(release.matches(336));
        release.driven_high = true;
        assert!(!release.matches(336));
        release.driven_high = false;
        release.handover_high = true;
        assert!(!release.matches(336));
        release.handover_high = false;
        release.released_high = false;
        assert!(!release.matches(336));
        release.released_high = true;
        release.cl_after_release = 337;
        assert!(!release.matches(336));
        assert_eq!(PadCountValues::ZERO, PadCountValues::default());
    }
}
