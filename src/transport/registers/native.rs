// SPDX-License-Identifier: Apache-2.0

use super::{
    ConfigError, ROW_TIMEOUT_US, StopFailure, now_us, request_link_stop, reset_stopped_with,
};
use crate::{
    Frame, HEIGHT, ROW_BYTES,
    compact_experiment::{NativePadCounters, samples},
    compact_frame::{
        NATIVE16_ROW_BYTES, fill_native16_active, initialize_native16_tail, reference_native16,
    },
    dma_poll::{PollError, wait, wait_edge},
    explicit_frame::FusedPhase,
    native16::{
        EXPECTED_NATIVE_CL, EXPECTED_NATIVE_LE, EXPECTED_NATIVE_SPH_LOW, NATIVE_ARENA_BYTES,
        NATIVE_SLOT_BYTES, NATIVE_SLOT_COUNT, NativeClock, NativeLogicReport, NativeLogicStage,
        NativeReleaseReport, NativeRowCaseReport, NativeRowIo, NativeRowMode, NativeRunConfig,
        NativeRunError, NativeSlots, PadCountValues, drain_idle, eof_descriptor_matches,
        eof_observed, run_native_rows, start_status_clean, stopped_after_stop,
    },
    power::lifecycle::native16::NativeLogicProbe,
    scanline::reverse_pixels,
    transport::{DetachedScan, NativeStorage, ScanError, ScanSlot, TransferState},
    waveform::{DRIVE_ROW_BYTES, GrayPhase, PHASES},
};
use core::{
    mem::size_of,
    sync::atomic::{AtomicBool, Ordering, fence},
};
use esp_hal::{
    clock::cpu_clock,
    delay::Delay,
    dma::{DmaDescriptor, Owner},
    gpio::{Flex, OutputSignal},
    pcnt::channel::{CtrlMode, EdgeMode},
    peripherals::I2S1,
    xtensa_lx::timer::get_cycle_count,
};

const PRODUCER_BUDGET_US: u64 = 70;
const NATIVE_DATA: [OutputSignal; 8] = [
    OutputSignal::I2S1O_DATA_8,
    OutputSignal::I2S1O_DATA_9,
    OutputSignal::I2S1O_DATA_10,
    OutputSignal::I2S1O_DATA_11,
    OutputSignal::I2S1O_DATA_12,
    OutputSignal::I2S1O_DATA_13,
    OutputSignal::I2S1O_DATA_14,
    OutputSignal::I2S1O_DATA_15,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NativeRowFault {
    Eof(PollError),
    Drain(PollError),
    Stop(PollError),
    EofDescriptor { expected: u32, observed: u32 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NativeError {
    InvalidState,
    Profile,
    Storage,
    Encoding,
    Precheck {
        row: usize,
        stop: StopFailure,
    },
    Reset {
        row: usize,
        stop: StopFailure,
    },
    PrecheckAtStart(StopFailure),
    ResetAtStart(StopFailure),
    StaleDmaStatus {
        row: usize,
        raw: u32,
    },
    Start {
        row: usize,
        poll: PollError,
    },
    Finish {
        row: usize,
        fault: NativeRowFault,
    },
    ProducerLate {
        elapsed_us: u64,
        budget_us: u64,
    },
    Validation {
        phase: u8,
        slot: usize,
        row: usize,
    },
    LogicHandover(PadCountValues),
    LogicCounts {
        row: usize,
        phase: u8,
        actual: PadCountValues,
        expected: PadCountValues,
    },
    LogicRelease(NativeReleaseReport),
    Verify(StopFailure),
}

#[repr(align(4))]
struct NativeMemory {
    arena: [u8; NATIVE_ARENA_BYTES],
    descriptors: [DmaDescriptor; NATIVE_SLOT_COUNT],
}

static mut NATIVE_MEMORY: NativeMemory = NativeMemory {
    arena: [0; NATIVE_ARENA_BYTES],
    descriptors: [DmaDescriptor::EMPTY; NATIVE_SLOT_COUNT],
};
static NATIVE_CLAIMED: AtomicBool = AtomicBool::new(false);

fn in_dram(address: usize, bytes: usize) -> bool {
    address & 3 == 0
        && (0x3ff0_0000..0x4000_0000).contains(&address)
        && address
            .checked_add(bytes)
            .is_some_and(|end| end <= 0x4000_0000)
}

fn cycles_to_us_ceil(cycles: u32, cpu_hz: u32) -> u64 {
    let hz = u64::from(cpu_hz.max(1));
    u64::from(cycles)
        .saturating_mul(1_000_000)
        .saturating_add(hz.saturating_sub(1))
        / hz
}

fn cycles_to_us_floor(cycles: u64, cpu_hz: u32) -> u64 {
    cycles.saturating_mul(1_000_000) / u64::from(cpu_hz.max(1))
}

fn elapsed_since(start_us: u64) -> Result<u64, PollError> {
    now_us()
        .checked_sub(start_us)
        .ok_or(PollError::ClockRegressed)
}

#[inline(never)]
fn warm_source_cache(rows: &[[u8; ROW_BYTES]]) {
    let mut acc = 0u8;
    for row in rows {
        for &byte in row {
            acc ^= byte;
        }
    }
    core::hint::black_box(acc);
}

#[allow(unsafe_code)]
fn write_slot(
    arena: *mut u8,
    phase: &FusedPhase,
    source: &[u8; ROW_BYTES],
    slot: usize,
) -> Result<(), NativeError> {
    if slot >= NATIVE_SLOT_COUNT {
        return Err(NativeError::Storage);
    }
    let ptr = arena.wrapping_add(slot * NATIVE_SLOT_BYTES);
    if !in_dram(ptr as usize, NATIVE_SLOT_BYTES) {
        return Err(NativeError::Storage);
    }
    // SAFETY: the claimed internal arena holds exactly two aligned row slots.
    // The caller is the single producer and only passes a slot that the
    // ownership state confirms is CPU-owned, with no DMA access; the borrow is
    // short-lived and does not escape.
    let slot_ref = unsafe { &mut *ptr.cast::<[u8; NATIVE_SLOT_BYTES]>() };
    fill_native16_active(phase, source, slot_ref).ok_or(NativeError::Encoding)?;
    let _ = core::hint::black_box(slot_ref);
    Ok(())
}

fn map_run_error(error: NativeRunError<NativeError>) -> NativeError {
    match error {
        NativeRunError::Flow(_) => NativeError::InvalidState,
        NativeRunError::Io(error) => error,
        NativeRunError::ProducerLate {
            elapsed_us,
            budget_us,
        } => NativeError::ProducerLate {
            elapsed_us,
            budget_us,
        },
    }
}

#[derive(Clone, Copy)]
struct NativeRowStart {
    start_us: u64,
}

struct TargetNativeIo<'a, 'd> {
    scan: &'a mut DetachedScan<'d>,
    rows: &'a [[u8; ROW_BYTES]],
    arena: *mut u8,
    descriptors: *mut DmaDescriptor,
    phase: Option<FusedPhase>,
    current_phase: u8,
    cpu_hz: u32,
    samples: &'a mut [u32; HEIGHT * PHASES],
    sample_count: usize,
    last_start_cycles: Option<u32>,
    last_finish_cycles: Option<u32>,
    stats: NativeRowCaseReport,
    stage: Option<NativeLogicStage>,
    probe: Option<&'a mut NativePadCounters<'d>>,
    logic_first_row: bool,
    first_counts: Option<PadCountValues>,
    last_counts: Option<PadCountValues>,
    max_d0_high: i16,
    max_d1_high: i16,
}

impl<'a, 'd> TargetNativeIo<'a, 'd> {
    fn new(
        scan: &'a mut DetachedScan<'d>,
        rows: &'a [[u8; ROW_BYTES]],
        arena: *mut u8,
        descriptors: *mut DmaDescriptor,
        cpu_hz: u32,
        samples: &'a mut [u32; HEIGHT * PHASES],
        stats: NativeRowCaseReport,
    ) -> Self {
        Self {
            scan,
            rows,
            arena,
            descriptors,
            phase: None,
            current_phase: 0,
            cpu_hz,
            samples,
            sample_count: 0,
            last_start_cycles: None,
            last_finish_cycles: None,
            stats,
            stage: None,
            probe: None,
            logic_first_row: false,
            first_counts: None,
            last_counts: None,
            max_d0_high: 0,
            max_d1_high: 0,
        }
    }

    fn new_logic(
        scan: &'a mut DetachedScan<'d>,
        rows: &'a [[u8; ROW_BYTES]],
        arena: *mut u8,
        descriptors: *mut DmaDescriptor,
        cpu_hz: u32,
        samples: &'a mut [u32; HEIGHT * PHASES],
        stats: NativeRowCaseReport,
        stage: NativeLogicStage,
        probe: &'a mut NativePadCounters<'d>,
    ) -> Self {
        let mut io = Self::new(scan, rows, arena, descriptors, cpu_hz, samples, stats);
        io.stage = Some(stage);
        io.probe = Some(probe);
        io.logic_first_row = true;
        io
    }

    fn source_row(&self, row: usize) -> usize {
        self.stage.map_or(row, |stage| stage.source_row(row))
    }

    fn expected_counts(&self, row: usize) -> Result<PadCountValues, NativeError> {
        let source = self
            .rows
            .get(self.source_row(row))
            .ok_or(NativeError::Encoding)?;
        let reference = GrayPhase::new(self.current_phase as usize).ok_or(NativeError::Encoding)?;
        let mut logical = [0u8; DRIVE_ROW_BYTES];
        reference.encode(source, &mut logical);
        let mut d0_high = 0i16;
        let mut d1_high = 0i16;
        for &byte in logical.iter() {
            let wire = reverse_pixels(byte);
            if wire & 1 != 0 {
                d0_high = d0_high.saturating_add(1);
            }
            if wire & 2 != 0 {
                d1_high = d1_high.saturating_add(1);
            }
        }
        Ok(PadCountValues {
            cl: EXPECTED_NATIVE_CL,
            sph_low: EXPECTED_NATIVE_SPH_LOW,
            le: EXPECTED_NATIVE_LE,
            d0_high,
            d1_high,
        })
    }

    fn set_phase(&mut self, phase_index: usize) -> Result<(), NativeError> {
        let start = get_cycle_count();
        let phase = FusedPhase::new(phase_index).ok_or(NativeError::Encoding)?;
        let cycles = get_cycle_count().wrapping_sub(start);
        self.stats.lut_setup.record(cycles);
        self.phase = Some(phase);
        self.current_phase = u8::try_from(phase_index).map_err(|_| NativeError::Encoding)?;
        self.last_start_cycles = None;
        self.last_finish_cycles = None;
        Ok(())
    }

    fn validate_slots(
        &self,
        mode: NativeRowMode,
        rows_per_phase: usize,
    ) -> Result<(), NativeError> {
        if self.stage.is_some() {
            if rows_per_phase == 1 {
                return self.validate_slot(0, 0);
            }
            if rows_per_phase < 2 {
                return Err(NativeError::Encoding);
            }
            self.validate_slot(0, rows_per_phase - 2)?;
            return self.validate_slot(1, rows_per_phase - 1);
        }
        if !mode.changing() {
            for (slot, row) in [0usize, 1usize].into_iter().enumerate() {
                self.validate_slot(slot, row)?;
            }
            return Ok(());
        }
        if rows_per_phase < 2 {
            return Err(NativeError::Encoding);
        }
        self.validate_slot(0, rows_per_phase - 2)?;
        self.validate_slot(1, rows_per_phase - 1)
    }

    fn validate_slot(&self, slot: usize, row: usize) -> Result<(), NativeError> {
        let source_row = self.source_row(row);
        let source = self.rows.get(source_row).ok_or(NativeError::Encoding)?;
        let mut expected = [0u8; NATIVE16_ROW_BYTES];
        reference_native16(self.current_phase as usize, source, &mut expected)
            .ok_or(NativeError::Encoding)?;
        let ptr = self
            .arena
            .wrapping_add(slot.saturating_mul(NATIVE_SLOT_BYTES));
        if slot >= NATIVE_SLOT_COUNT || !in_dram(ptr as usize, NATIVE_SLOT_BYTES) {
            return Err(NativeError::Storage);
        }
        // SAFETY: the session owns both slots, all DMA work is stopped, and
        // this slot is CPU-owned; the shared slice is read-only for this check.
        let actual = unsafe { core::slice::from_raw_parts(ptr, NATIVE_SLOT_BYTES) };
        if actual != expected.as_slice() {
            return Err(NativeError::Validation {
                phase: self.current_phase,
                slot,
                row: source_row,
            });
        }
        Ok(())
    }
}

impl NativeRowIo for TargetNativeIo<'_, '_> {
    type Error = NativeError;
    type Mark = NativeRowStart;

    fn precheck(&mut self, row: usize) -> Result<(), Self::Error> {
        if self.probe.is_some() {
            let probe = self.probe.as_deref_mut().ok_or(NativeError::InvalidState)?;
            if self.logic_first_row {
                self.logic_first_row = false;
            } else {
                probe.begin();
            }
        }
        let start = get_cycle_count();
        self.scan
            .verify_stopped()
            .map_err(|stop| NativeError::Precheck { row, stop })?;
        self.stats
            .precheck
            .record(get_cycle_count().wrapping_sub(start));
        Ok(())
    }

    fn reset(&mut self, row: usize) -> Result<(), Self::Error> {
        let start = get_cycle_count();
        reset_stopped_with(|| Delay::new().delay_micros(1));
        self.scan
            .verify_stopped()
            .map_err(|stop| NativeError::Reset { row, stop })?;
        self.stats
            .reset
            .record(get_cycle_count().wrapping_sub(start));
        Ok(())
    }

    fn prepare(&mut self, slot: usize, _row: usize) -> Result<(), Self::Error> {
        if slot >= NATIVE_SLOT_COUNT {
            return Err(NativeError::Storage);
        }
        let start = get_cycle_count();
        let slot_ptr = self.arena.wrapping_add(slot * NATIVE_SLOT_BYTES);
        let desc_ptr = self.descriptors.wrapping_add(slot);
        if !in_dram(slot_ptr as usize, NATIVE_SLOT_BYTES)
            || (desc_ptr as usize) & 3 != 0
            || !in_dram(
                desc_ptr as usize,
                size_of::<DmaDescriptor>() * NATIVE_SLOT_COUNT,
            )
            || size_of::<DmaDescriptor>() != 12
        {
            return Err(NativeError::Storage);
        }
        // SAFETY: the claimed static descriptor array contains exactly two
        // aligned descriptors; the previous verified stop released this slot
        // and no DMA is active. Initialized fields are written before the
        // start-path release fence.
        let desc = unsafe { &mut *desc_ptr };
        *desc = DmaDescriptor::EMPTY;
        desc.set_size(NATIVE_SLOT_BYTES);
        desc.set_length(NATIVE_SLOT_BYTES);
        desc.buffer = slot_ptr;
        desc.next = core::ptr::null_mut();
        desc.reset_for_tx(true);
        if desc.buffer as usize != slot_ptr as usize
            || !desc.next.is_null()
            || desc.size() != NATIVE_SLOT_BYTES
            || desc.len() != NATIVE_SLOT_BYTES
            || desc.owner() != Owner::Dma
            || !desc.flags.suc_eof()
        {
            return Err(NativeError::Storage);
        }
        self.stats
            .descriptor
            .record(get_cycle_count().wrapping_sub(start));
        Ok(())
    }

    fn start(&mut self, slot: usize, row: usize) -> Result<Self::Mark, Self::Error> {
        if slot >= NATIVE_SLOT_COUNT {
            return Err(NativeError::Storage);
        }
        let method_start = get_cycle_count();
        let descriptor = self.descriptors.wrapping_add(slot) as usize;
        if (descriptor & 3) != 0 || !in_dram(descriptor, size_of::<DmaDescriptor>()) {
            return Err(NativeError::Storage);
        }
        let regs = I2S1::regs();
        let pending = regs.int_raw().read().bits();
        // SAFETY: the exclusively owned I2S1 is stopped with all pads detached
        // or safely routed and both slots/descriptors validated; these are the
        // documented local W1C clear, burst configuration and 20-bit OUT_LINK
        // address writes with no shared clock access.
        unsafe {
            regs.int_clr().write(|w| w.bits(pending));
            regs.lc_conf().write(|w| w.bits(0x0a00));
            regs.out_link()
                .modify(|_, w| w.outlink_addr().bits((descriptor & 0x000f_ffff) as u32));
        }
        let raw = regs.int_raw().read();
        if !start_status_clean(
            raw.out_total_eof().bit_is_set(),
            raw.out_dscr_err().bit_is_set(),
        ) {
            return Err(NativeError::StaleDmaStatus {
                row,
                raw: raw.bits(),
            });
        }
        let start_cycles = get_cycle_count();
        let start_us = now_us();
        self.scan.dma_pending = true;
        fence(Ordering::SeqCst);
        regs.out_link().modify(|_, w| w.outlink_start().set_bit());
        wait_edge(
            start_us,
            ROW_TIMEOUT_US,
            now_us,
            || {
                let raw = regs.int_raw().read();
                if raw.out_dscr_err().bit_is_set() {
                    Err(PollError::Descriptor)
                } else {
                    Ok(raw.tx_rempty().bit_is_set())
                }
            },
            || {},
        )
        .map_err(|poll| NativeError::Start { row, poll })?;
        Delay::new().delay_micros(1);
        self.scan.pins.native_set_ckv_high();
        regs.conf().modify(|_, w| w.tx_start().set_bit());
        Delay::new().delay_micros(1);
        let end_cycles = get_cycle_count();
        self.stats
            .start
            .record(end_cycles.wrapping_sub(method_start));
        if let Some(previous) = self.last_start_cycles {
            let period = start_cycles.wrapping_sub(previous);
            self.stats.row_period.record(period);
            if let Some(entry) = self.samples.get_mut(self.sample_count) {
                *entry = period;
                self.sample_count += 1;
            }
        }
        if let Some(previous) = self.last_finish_cycles {
            self.stats
                .handoff
                .record(start_cycles.wrapping_sub(previous));
        }
        self.last_start_cycles = Some(start_cycles);
        Ok(NativeRowStart { start_us })
    }

    fn fill(&mut self, slot: usize, row: usize) -> Result<u64, Self::Error> {
        let source = self
            .rows
            .get(self.source_row(row))
            .ok_or(NativeError::Encoding)?;
        let phase = self.phase.as_ref().ok_or(NativeError::Encoding)?;
        let start = get_cycle_count();
        write_slot(self.arena, phase, source, slot)?;
        let cycles = get_cycle_count().wrapping_sub(start);
        self.stats.producer.record(cycles);
        let elapsed_us = cycles_to_us_ceil(cycles, self.cpu_hz);
        self.stats.max_producer_us = self.stats.max_producer_us.max(elapsed_us);
        Ok(elapsed_us)
    }

    fn finish(&mut self, slot: usize, mark: Self::Mark, row: usize) -> Result<(), Self::Error> {
        if slot >= NATIVE_SLOT_COUNT {
            return Err(NativeError::Storage);
        }
        let descriptor = self.descriptors.wrapping_add(slot) as usize;
        if (descriptor & 3) != 0 || !in_dram(descriptor, size_of::<DmaDescriptor>()) {
            return Err(NativeError::Storage);
        }
        let regs = I2S1::regs();
        let eof_start_cycles = get_cycle_count();
        let elapsed = elapsed_since(mark.start_us).map_err(|poll| NativeError::Finish {
            row,
            fault: NativeRowFault::Eof(poll),
        })?;
        let remaining = ROW_TIMEOUT_US.saturating_sub(elapsed);
        wait(remaining, now_us, || {
            let raw = regs.int_raw().read();
            match eof_observed(
                raw.out_total_eof().bit_is_set(),
                raw.out_dscr_err().bit_is_set(),
            ) {
                Err(_) => Err(PollError::Descriptor),
                Ok(observed) => Ok(observed),
            }
        })
        .map_err(|poll| NativeError::Finish {
            row,
            fault: NativeRowFault::Eof(poll),
        })?;
        let eof_done_cycles = get_cycle_count();
        self.stats
            .eof_wait
            .record(eof_done_cycles.wrapping_sub(eof_start_cycles));

        let drain_start_cycles = get_cycle_count();
        let elapsed = elapsed_since(mark.start_us).map_err(|poll| NativeError::Finish {
            row,
            fault: NativeRowFault::Drain(poll),
        })?;
        let remaining = ROW_TIMEOUT_US.saturating_sub(elapsed);
        wait(remaining, now_us, || {
            let raw = regs.int_raw().read();
            let state = regs.state().read();
            match drain_idle(
                state.tx_idle().bit_is_set(),
                raw.out_dscr_err().bit_is_set(),
            ) {
                Err(_) => Err(PollError::Descriptor),
                Ok(idle) => Ok(idle),
            }
        })
        .map_err(|poll| NativeError::Finish {
            row,
            fault: NativeRowFault::Drain(poll),
        })?;
        let drain_done_cycles = get_cycle_count();
        self.stats
            .drain_wait
            .record(drain_done_cycles.wrapping_sub(drain_start_cycles));
        self.stats
            .eof_to_idle
            .record(drain_done_cycles.wrapping_sub(eof_done_cycles));

        let stop_start_cycles = get_cycle_count();
        request_link_stop();
        regs.conf().modify(|_, w| w.tx_start().clear_bit());
        let elapsed = elapsed_since(mark.start_us).map_err(|poll| NativeError::Finish {
            row,
            fault: NativeRowFault::Stop(poll),
        })?;
        let remaining = ROW_TIMEOUT_US.saturating_sub(elapsed);
        wait(remaining, now_us, || {
            let raw = regs.int_raw().read();
            let state = regs.state().read();
            let conf = regs.conf().read();
            match stopped_after_stop(
                conf.tx_start().bit_is_set(),
                state.tx_idle().bit_is_set(),
                raw.out_dscr_err().bit_is_set(),
            ) {
                Err(_) => Err(PollError::Descriptor),
                Ok(stopped) => Ok(stopped),
            }
        })
        .map_err(|poll| NativeError::Finish {
            row,
            fault: NativeRowFault::Stop(poll),
        })?;
        fence(Ordering::SeqCst);
        self.scan.dma_pending = false;
        let stop_done_cycles = get_cycle_count();
        self.stats
            .stop
            .record(stop_done_cycles.wrapping_sub(stop_start_cycles));

        let observed = regs.out_eof_des_addr().read().bits();
        let expected = descriptor as u32;
        if !eof_descriptor_matches(expected, observed) {
            return Err(NativeError::Finish {
                row,
                fault: NativeRowFault::EofDescriptor { expected, observed },
            });
        }
        self.last_finish_cycles = Some(get_cycle_count());
        if self.stage.is_some() {
            self.validate_slot(slot, row)?;
        }
        Ok(())
    }

    fn latch(&mut self, _slot: usize, row: usize) -> Result<(), Self::Error> {
        let start = get_cycle_count();
        self.scan.pins.native_latch_row();
        self.stats
            .latch
            .record(get_cycle_count().wrapping_sub(start));
        if self.probe.is_some() {
            let actual = {
                let probe = self.probe.as_deref_mut().ok_or(NativeError::InvalidState)?;
                probe.pause();
                probe.counts()
            };
            let expected = self.expected_counts(row)?;
            if actual != expected {
                return Err(NativeError::LogicCounts {
                    row,
                    phase: self.current_phase,
                    actual,
                    expected,
                });
            }
            if self.first_counts.is_none() {
                self.first_counts = Some(actual);
            }
            self.last_counts = Some(actual);
            self.max_d0_high = self.max_d0_high.max(actual.d0_high);
            self.max_d1_high = self.max_d1_high.max(actual.d1_high);
        }
        Ok(())
    }
}

impl DetachedScan<'_> {
    pub(crate) fn prepare_native_clock(&mut self, clock: NativeClock) -> Result<(), ConfigError> {
        if self.state != TransferState::Unconfigured {
            return Err(ConfigError::Busy);
        }
        self.state = TransferState::Faulted;
        let regs = I2S1::regs();
        let actual = regs.clkm_conf().read().bits();
        if !clock.matches(actual) {
            return Err(ConfigError::UnexpectedClock(actual));
        }
        if regs.conf().read().tx_start().bit_is_set() || regs.conf().read().rx_start().bit_is_set()
        {
            return Err(ConfigError::Busy);
        }
        self.native_clock = Some(clock);
        self.state = TransferState::Ready;
        Ok(())
    }

    pub(crate) fn native_configure_profile(&mut self) -> Result<(), NativeError> {
        if self.state != TransferState::Ready
            || self.explicit_routed
            || self.native_routed
            || self.dma_pending
            || self.native_session_active
        {
            return Err(NativeError::InvalidState);
        }
        let clock = self.native_clock.ok_or(NativeError::InvalidState)?;
        self.state = TransferState::Faulted;
        let regs = I2S1::regs();
        if !clock.matches(regs.clkm_conf().read().bits())
            || regs.conf().read().tx_start().bit_is_set()
            || regs.conf().read().rx_start().bit_is_set()
        {
            return Err(NativeError::Profile);
        }
        // SAFETY: the exclusively owned I2S1 is stopped with every pad
        // detached; these are the historical native16 local profile writes
        // (LCD 16-bit mode, BCK divisor 1, TX_STOP_EN set) and never touch
        // shared clock configuration.
        unsafe {
            regs.conf2().write(|w| w.bits(0x20));
            regs.sample_rate_conf().write(|w| w.bits(0x0041_0041));
            regs.fifo_conf().write(|w| w.bits(0x0019_3820));
            regs.conf1().write(|w| w.bits(0x189));
            regs.conf_chan().write(|w| w.bits(9));
            regs.timing().write(|w| w.bits(0));
        }
        regs.conf().modify(|_, w| {
            w.rx_mono().set_bit();
            w.tx_mono().set_bit();
            w.rx_right_first().set_bit();
            w.tx_right_first().set_bit()
        });
        let conf = regs.conf().read();
        if !clock.matches(regs.clkm_conf().read().bits())
            || regs.conf2().read().bits() != 0x20
            || regs.sample_rate_conf().read().bits() != 0x0041_0041
            || regs.fifo_conf().read().bits() != 0x0019_3820
            || regs.conf1().read().bits() != 0x189
            || regs.conf_chan().read().bits() != 9
            || regs.timing().read().bits() != 0
            || !conf.tx_mono().bit_is_set()
            || !conf.rx_mono().bit_is_set()
            || !conf.tx_right_first().bit_is_set()
            || !conf.rx_right_first().bit_is_set()
            || conf.tx_start().bit_is_set()
            || conf.rx_start().bit_is_set()
        {
            return Err(NativeError::Profile);
        }
        self.state = TransferState::Ready;
        Ok(())
    }

    #[allow(unsafe_code)]
    pub(crate) fn native_begin_session(&mut self) -> Result<(), NativeError> {
        if self.state != TransferState::Ready
            || self.explicit_routed
            || self.native_routed
            || self.dma_pending
            || self.native_session_active
            || self.native_clock.is_none()
            || (self.native_storage.is_some() && !NATIVE_CLAIMED.load(Ordering::Acquire))
        {
            return Err(NativeError::InvalidState);
        }
        self.state = TransferState::Faulted;
        if self.native_storage.is_none() {
            if NATIVE_CLAIMED.swap(true, Ordering::AcqRel) {
                return Err(NativeError::Storage);
            }
            // SAFETY: the atomic transition grants this boot-exclusive owner
            // access to the aligned static internal-DRAM arena and descriptors.
            // Tails are initialized once before any descriptor references them.
            let (arena, descriptors) = unsafe {
                let memory = &mut *core::ptr::addr_of_mut!(NATIVE_MEMORY);
                for slot in memory.arena.as_chunks_mut::<NATIVE_SLOT_BYTES>().0 {
                    initialize_native16_tail(slot);
                }
                for descriptor in memory.descriptors.iter_mut() {
                    *descriptor = DmaDescriptor::EMPTY;
                }
                (memory.arena.as_mut_ptr(), memory.descriptors.as_mut_ptr())
            };
            if !in_dram(arena as usize, NATIVE_ARENA_BYTES)
                || !in_dram(
                    descriptors as usize,
                    size_of::<DmaDescriptor>() * NATIVE_SLOT_COUNT,
                )
            {
                return Err(NativeError::Storage);
            }
            self.native_storage = Some(NativeStorage { arena, descriptors });
        }
        self.verify_stopped()
            .map_err(NativeError::PrecheckAtStart)?;
        reset_stopped_with(|| Delay::new().delay_micros(1));
        self.verify_stopped().map_err(NativeError::ResetAtStart)?;
        self.native_session_active = true;
        self.state = TransferState::Ready;
        Ok(())
    }

    pub(crate) fn native_run_cases(
        &mut self,
        frame: Frame<'_>,
        on_case: &mut dyn FnMut(NativeRowCaseReport),
    ) -> Result<(), NativeError> {
        if self.state != TransferState::Ready
            || self.explicit_routed
            || self.native_routed
            || self.dma_pending
            || !self.native_session_active
            || self.native_storage.is_none()
        {
            return Err(NativeError::InvalidState);
        }
        if !samples::begin() {
            return Err(NativeError::InvalidState);
        }
        let result = self.native_run_cases_inner(frame, on_case);
        samples::end();
        result
    }

    #[allow(unsafe_code)]
    fn native_run_cases_inner(
        &mut self,
        frame: Frame<'_>,
        on_case: &mut dyn FnMut(NativeRowCaseReport),
    ) -> Result<(), NativeError> {
        let (rows, remainder) = frame.as_bytes().as_chunks::<ROW_BYTES>();
        if !remainder.is_empty() || rows.len() != HEIGHT {
            return Err(NativeError::Encoding);
        }
        let cpu_hz = cpu_clock().as_hz();
        warm_source_cache(rows);
        let (arena, descriptors) = {
            let storage = self.native_storage.as_ref().ok_or(NativeError::Storage)?;
            (storage.arena, storage.descriptors)
        };
        if !in_dram(arena as usize, NATIVE_ARENA_BYTES)
            || !in_dram(
                descriptors as usize,
                size_of::<DmaDescriptor>() * NATIVE_SLOT_COUNT,
            )
        {
            return Err(NativeError::Storage);
        }
        let cases: [(NativeRowMode, u8, u32); 6] = [
            (NativeRowMode::SequentialPrefilled, 1, HEIGHT as u32),
            (NativeRowMode::SequentialChanging, 1, HEIGHT as u32),
            (NativeRowMode::OverlappedPrefilled, 1, HEIGHT as u32),
            (NativeRowMode::OverlappedChanging, 1, HEIGHT as u32),
            (
                NativeRowMode::SequentialChanging,
                PHASES as u8,
                (HEIGHT * PHASES) as u32,
            ),
            (
                NativeRowMode::OverlappedChanging,
                PHASES as u8,
                (HEIGHT * PHASES) as u32,
            ),
        ];
        let samples = samples::samples_mut();
        let mut slots = NativeSlots::new();
        let regs = I2S1::regs();
        let (clkm_conf, sample_rate_conf, fifo_conf, conf1) = (
            regs.clkm_conf().read().bits(),
            regs.sample_rate_conf().read().bits(),
            regs.fifo_conf().read().bits(),
            regs.conf1().read().bits(),
        );
        for (mode, phases, rows_total) in cases {
            if !mode.changing() {
                let phase0 = FusedPhase::new(0).ok_or(NativeError::Encoding)?;
                for (slot, row) in [0usize, 1usize].into_iter().enumerate() {
                    slots
                        .take_for_fill(slot)
                        .map_err(|_| NativeError::InvalidState)?;
                    let source = rows.get(row).ok_or(NativeError::Encoding)?;
                    write_slot(arena, &phase0, source, slot)?;
                }
            }
            let mut stats = NativeRowCaseReport::EMPTY;
            stats.mode = mode;
            stats.phases = phases;
            stats.rows = rows_total;
            stats.producer_budget_us = if mode.changing() {
                PRODUCER_BUDGET_US
            } else {
                NativeRowCaseReport::NO_PRODUCER_BUDGET
            };
            stats.cpu_hz = cpu_hz;
            stats.clkm_conf = clkm_conf;
            stats.sample_rate_conf = sample_rate_conf;
            stats.fifo_conf = fifo_conf;
            stats.conf1 = conf1;
            let (mut report, sample_count) = {
                let mut io = TargetNativeIo::new(
                    self,
                    rows,
                    arena,
                    descriptors,
                    cpu_hz,
                    &mut *samples,
                    stats,
                );
                let mut timed_cycles = 0u64;
                let rows_per_phase = HEIGHT;
                let budget = if mode.changing() {
                    Some(PRODUCER_BUDGET_US)
                } else {
                    None
                };
                for phase in 0..phases {
                    let phase_start = get_cycle_count();
                    io.set_phase(phase as usize)?;
                    let config = NativeRunConfig {
                        rows: rows_per_phase,
                        mode,
                        producer_budget_us: budget,
                    };
                    run_native_rows(&mut io, &mut slots, config).map_err(map_run_error)?;
                    timed_cycles = timed_cycles
                        .saturating_add(u64::from(get_cycle_count().wrapping_sub(phase_start)));
                    io.validate_slots(mode, rows_per_phase)?;
                }
                let mut report = io.stats;
                report.elapsed_cycles = timed_cycles;
                report.elapsed_us = cycles_to_us_floor(timed_cycles, cpu_hz);
                report.row_period_samples = u32::try_from(io.sample_count).unwrap_or(u32::MAX);
                report.max_producer_us = cycles_to_us_ceil(report.producer.max_cycles, cpu_hz);
                (report, io.sample_count)
            };
            if sample_count > 0 {
                let slice = samples
                    .get_mut(..sample_count)
                    .ok_or(NativeError::Storage)?;
                slice.sort_unstable();
                let at = |percent: u32| -> u32 {
                    let scaled = percent as usize * sample_count;
                    let index = ((scaled + 99) / 100)
                        .saturating_sub(1)
                        .min(sample_count.saturating_sub(1));
                    slice.get(index).copied().unwrap_or(0)
                };
                report.row_period_p50_cycles = at(50);
                report.row_period_p95_cycles = at(95);
                report.row_period_p99_cycles = at(99);
            }
            report.validated = true;
            on_case(report);
        }
        Ok(())
    }

    pub(crate) fn native_end_session(&mut self) -> Result<(), NativeError> {
        if self.state != TransferState::Faulted
            || self.explicit_routed
            || self.native_routed
            || self.ckv_direct
            || self.dma_pending
            || !self.native_session_active
            || self.native_storage.is_none()
        {
            return Err(NativeError::InvalidState);
        }
        self.verify_stopped().map_err(NativeError::Verify)?;
        self.native_session_active = false;
        self.state = TransferState::Ready;
        Ok(())
    }
}

impl crate::power::lifecycle::native16::Native16Scan for ScanSlot<'_> {
    fn native_configure(&mut self) -> Result<(), Self::Error> {
        self.active()?
            .native_configure_profile()
            .map_err(ScanError::Native)
    }

    fn native_begin_session(&mut self) -> Result<(), Self::Error> {
        self.active()?
            .native_begin_session()
            .map_err(ScanError::Native)
    }

    fn native_run_cases(
        &mut self,
        frame: Frame<'_>,
        on_case: &mut dyn FnMut(NativeRowCaseReport),
    ) -> Result<(), Self::Error> {
        self.active()?
            .native_run_cases(frame, on_case)
            .map_err(ScanError::Native)
    }

    fn native_end_session(&mut self) -> Result<(), Self::Error> {
        self.active()?
            .native_end_session()
            .map_err(ScanError::Native)
    }
}

fn detach_native_pin(pin: &mut Flex<'_>, signal: OutputSignal) {
    pin.set_output_enable(false);
    signal.disconnect_from(pin);
    pin.set_low();
    pin.set_input_enable(false);
}

impl<'d> DetachedScan<'d> {
    pub(crate) fn native_attach_probe(
        &mut self,
        probe: &mut NativePadCounters<'d>,
    ) -> Result<(), NativeError> {
        if self.state != TransferState::Ready
            || self.explicit_routed
            || self.native_routed
            || self.dma_pending
            || !self.native_session_active
        {
            return Err(NativeError::InvalidState);
        }
        probe
            .cl
            .channel0
            .set_edge_signal(self.pins.cl.peripheral_input());
        probe
            .sph_low
            .channel0
            .set_edge_signal(self.pins.cl.peripheral_input());
        probe
            .sph_low
            .channel0
            .set_ctrl_signal(self.pins.sph.peripheral_input());
        probe
            .le
            .channel0
            .set_edge_signal(self.pins.le.peripheral_input());
        probe
            .d0_high
            .channel0
            .set_edge_signal(self.pins.cl.peripheral_input());
        probe
            .d0_high
            .channel0
            .set_ctrl_signal(self.pins.data[0].peripheral_input());
        probe
            .d1_high
            .channel0
            .set_edge_signal(self.pins.cl.peripheral_input());
        probe
            .d1_high
            .channel0
            .set_ctrl_signal(self.pins.data[1].peripheral_input());
        for unit in probe.units() {
            unit.channel0
                .set_input_mode(EdgeMode::Hold, EdgeMode::Increment);
            unit.channel0.set_ctrl_mode(CtrlMode::Keep, CtrlMode::Keep);
            unit.channel1.set_input_mode(EdgeMode::Hold, EdgeMode::Hold);
        }
        for unit in [&probe.d0_high, &probe.d1_high] {
            unit.channel0
                .set_ctrl_mode(CtrlMode::Disable, CtrlMode::Keep);
        }
        probe
            .sph_low
            .channel0
            .set_ctrl_mode(CtrlMode::Keep, CtrlMode::Disable);
        Ok(())
    }

    pub(crate) fn native_run_logic_stage(
        &mut self,
        frame: Frame<'_>,
        stage: NativeLogicStage,
        probe: &mut NativePadCounters<'d>,
    ) -> Result<NativeLogicReport, NativeError> {
        if self.state != TransferState::Ready
            || self.explicit_routed
            || !self.native_routed
            || self.dma_pending
            || !self.native_session_active
            || self.native_storage.is_none()
        {
            return Err(NativeError::InvalidState);
        }
        if !samples::begin() {
            return Err(NativeError::InvalidState);
        }
        let result = self.native_run_logic_stage_inner(frame, stage, probe);
        samples::end();
        result
    }

    #[allow(unsafe_code)]
    fn native_run_logic_stage_inner(
        &mut self,
        frame: Frame<'_>,
        stage: NativeLogicStage,
        probe: &mut NativePadCounters<'d>,
    ) -> Result<NativeLogicReport, NativeError> {
        let (rows, remainder) = frame.as_bytes().as_chunks::<ROW_BYTES>();
        if !remainder.is_empty() || rows.len() != HEIGHT {
            return Err(NativeError::Encoding);
        }
        let cpu_hz = cpu_clock().as_hz();
        warm_source_cache(rows);
        let (arena, descriptors) = {
            let storage = self.native_storage.as_ref().ok_or(NativeError::Storage)?;
            (storage.arena, storage.descriptors)
        };
        if !in_dram(arena as usize, NATIVE_ARENA_BYTES)
            || !in_dram(
                descriptors as usize,
                size_of::<DmaDescriptor>() * NATIVE_SLOT_COUNT,
            )
        {
            return Err(NativeError::Storage);
        }
        let samples = samples::samples_mut();
        let mut slots = NativeSlots::new();
        let regs = I2S1::regs();
        let (clkm_conf, sample_rate_conf, fifo_conf, conf1) = (
            regs.clkm_conf().read().bits(),
            regs.sample_rate_conf().read().bits(),
            regs.fifo_conf().read().bits(),
            regs.conf1().read().bits(),
        );
        let mut stats = NativeRowCaseReport::EMPTY;
        stats.mode = NativeRowMode::OverlappedChanging;
        stats.phases = stage.phases();
        stats.rows = stage.rows();
        stats.producer_budget_us = PRODUCER_BUDGET_US;
        stats.cpu_hz = cpu_hz;
        stats.clkm_conf = clkm_conf;
        stats.sample_rate_conf = sample_rate_conf;
        stats.fifo_conf = fifo_conf;
        stats.conf1 = conf1;
        let (mut timing, sample_count, first, last, max_d0_high, max_d1_high) = {
            let mut io = TargetNativeIo::new_logic(
                self,
                rows,
                arena,
                descriptors,
                cpu_hz,
                &mut *samples,
                stats,
                stage,
                probe,
            );
            let mut timed_cycles = 0u64;
            for phase in 0..stage.phases() {
                let phase_start = get_cycle_count();
                io.set_phase(stage.phase_index(phase))?;
                let config = NativeRunConfig {
                    rows: stage.rows_per_phase(),
                    mode: NativeRowMode::OverlappedChanging,
                    producer_budget_us: Some(PRODUCER_BUDGET_US),
                };
                run_native_rows(&mut io, &mut slots, config).map_err(map_run_error)?;
                timed_cycles = timed_cycles
                    .saturating_add(u64::from(get_cycle_count().wrapping_sub(phase_start)));
                io.validate_slots(NativeRowMode::OverlappedChanging, stage.rows_per_phase())?;
            }
            let mut timing = io.stats;
            timing.elapsed_cycles = timed_cycles;
            timing.elapsed_us = cycles_to_us_floor(timed_cycles, cpu_hz);
            timing.row_period_samples = u32::try_from(io.sample_count).unwrap_or(u32::MAX);
            timing.max_producer_us = cycles_to_us_ceil(timing.producer.max_cycles, cpu_hz);
            (
                timing,
                io.sample_count,
                io.first_counts.unwrap_or(PadCountValues::ZERO),
                io.last_counts.unwrap_or(PadCountValues::ZERO),
                io.max_d0_high,
                io.max_d1_high,
            )
        };
        if sample_count > 0 {
            let slice = samples
                .get_mut(..sample_count)
                .ok_or(NativeError::Storage)?;
            slice.sort_unstable();
            let at = |percent: u32| -> u32 {
                let scaled = percent as usize * sample_count;
                let index = ((scaled + 99) / 100)
                    .saturating_sub(1)
                    .min(sample_count.saturating_sub(1));
                slice.get(index).copied().unwrap_or(0)
            };
            timing.row_period_p50_cycles = at(50);
            timing.row_period_p95_cycles = at(95);
            timing.row_period_p99_cycles = at(99);
        }
        timing.validated = true;
        Ok(NativeLogicReport {
            stage,
            rows: stage.rows(),
            phases: stage.phases(),
            first,
            last,
            max_d0_high,
            max_d1_high,
            release: NativeReleaseReport::default(),
            timing,
            validated: false,
        })
    }

    pub(crate) fn native_finish_logic(
        &mut self,
        probe: &mut NativePadCounters<'d>,
    ) -> Result<NativeReleaseReport, NativeError> {
        if self.state != TransferState::Ready
            || self.explicit_routed
            || !self.native_routed
            || self.dma_pending
            || !self.native_session_active
        {
            return Err(NativeError::InvalidState);
        }
        self.verify_stopped().map_err(NativeError::Verify)?;
        probe.pause();
        let mut release = NativeReleaseReport {
            driven_high: self.pins.cl.is_high(),
            cl_before_disconnect: probe.counts().cl,
            ..NativeReleaseReport::default()
        };
        probe.resume_cl();
        self.pins.cl.set_low();
        OutputSignal::I2S1O_BCK.disconnect_from(&self.pins.cl);
        Delay::new().delay_micros(1);
        release.handover_high = self.pins.cl.is_high();
        probe.pause();
        release.cl_after_disconnect = probe.counts().cl;
        detach_native_pin(&mut self.pins.sph, OutputSignal::I2S1O_DATA_16);
        for (pin, signal) in self.pins.data.iter_mut().zip(NATIVE_DATA) {
            detach_native_pin(pin, signal);
        }
        for pin in [&mut self.pins.ckv, &mut self.pins.le] {
            pin.set_output_enable(false);
            pin.set_low();
            pin.set_input_enable(false);
        }
        release.cl_before_release = probe.counts().cl;
        self.pins.cl.set_output_enable(false);
        Delay::new().delay_micros(2);
        release.released_high = self.pins.cl.is_high();
        release.cl_after_release = probe.counts().cl;
        self.pins.cl.set_low();
        self.pins.cl.set_input_enable(false);
        self.native_routed = false;
        self.state = TransferState::Faulted;
        if !release.matches(EXPECTED_NATIVE_CL) {
            return Err(NativeError::LogicRelease(release));
        }
        Ok(release)
    }
}

impl<'d> crate::power::lifecycle::native16::Native16LogicScan for ScanSlot<'d> {
    type Probe = NativePadCounters<'d>;

    fn native_attach_probe(&mut self, probe: &mut Self::Probe) -> Result<(), Self::Error> {
        self.active()?
            .native_attach_probe(probe)
            .map_err(ScanError::Native)
    }

    fn native_route_idle(&mut self, probe: &mut Self::Probe) -> Result<(), Self::Error> {
        let scan = self.active()?;
        scan.route_native_idle().map_err(ScanError::Route)?;
        let counts = probe.counts();
        if counts != PadCountValues::ZERO {
            return Err(ScanError::Native(NativeError::LogicHandover(counts)));
        }
        Ok(())
    }

    fn native_logic_run(
        &mut self,
        frame: Frame<'_>,
        stage: NativeLogicStage,
        probe: &mut Self::Probe,
    ) -> Result<NativeLogicReport, Self::Error> {
        self.active()?
            .native_run_logic_stage(frame, stage, probe)
            .map_err(ScanError::Native)
    }

    fn native_logic_finish(
        &mut self,
        probe: &mut Self::Probe,
    ) -> Result<NativeReleaseReport, Self::Error> {
        self.active()?
            .native_finish_logic(probe)
            .map_err(ScanError::Native)
    }
}
