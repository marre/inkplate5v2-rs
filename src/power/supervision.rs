// SPDX-License-Identifier: Apache-2.0

//! PCAL6416A PGOOD interrupt-shadow supervision.
//!
//! This module implements the portable protocol and state machine. The
//! target-only GPIO34 line and IRAM-resident sticky ISR are supplied through
//! [`IrqLine`]. All expander accesses preserve unrelated bits and read back
//! every write. Monitor mode permits only the owned PGOOD input latch and only
//! after a verified armed entry; ordinary snapshots remain unchanged.

use super::{
    DISPLAY0, Observation, PGOOD, Snapshot, expander::masked_update, logic, read_pair,
    read_register,
};
use embedded_hal::i2c::I2c;

pub(crate) const PGOOD_INPUT_LATCH: u8 = 0x44;
pub(crate) const PGOOD_PULL_ENABLE: u8 = 0x46;
pub(crate) const PGOOD_PULL_SELECT: u8 = 0x48;
pub(crate) const PGOOD_INTERRUPT_MASK: u8 = 0x4a;
pub(crate) const PGOOD_INTERRUPT_STATUS: u8 = 0x4c;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct LineObservation {
    pub(crate) high: bool,
    pub(crate) pending: bool,
    /// Saturating edge count from the IRAM-safe ISR. Cleared only while the
    /// expander monitor is disarmed and before a new session is published.
    pub(crate) sticky: u32,
    /// First captured CCOUNT value if the line implementation records one.
    pub(crate) first_edge_cycles: Option<u32>,
    /// Current CCOUNT at observation time for edge-to-checkpoint latency.
    pub(crate) observed_cycles: Option<u32>,
}

impl LineObservation {
    fn clear(&self, baseline: u32) -> bool {
        self.high && !self.pending && self.sticky == baseline
    }

    pub(crate) fn event_against(&self, baseline: u32) -> bool {
        !self.clear(baseline)
    }
}

/// One shared, bounded interrupt line. Implementations must not perform I2C
/// or unbounded work in the handler. `arm` clears stale state only while the
/// caller has verified the disarmed expander configuration.
pub(crate) trait IrqLine {
    fn arm(&mut self);
    fn observe(&mut self) -> LineObservation;
    fn disarm(&mut self);
}

/// Default line used by polled controllers and host tests; never armed.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct NoIrq;

impl IrqLine for NoIrq {
    fn arm(&mut self) {}
    fn observe(&mut self) -> LineObservation {
        LineObservation {
            high: true,
            ..LineObservation::default()
        }
    }
    fn disarm(&mut self) {}
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum MonitorPhase {
    #[default]
    ArmPre,
    ArmPost,
    BiasCheck,
    OutputCheck,
    SpvPre,
    SpvInputPre,
    SpvInputPost,
    SpvPost,
    FrameBoundary,
    FinalCheck,
    Disarm,
    Transport,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct EventEvidence {
    pub(crate) phase: MonitorPhase,
    pub(crate) line_before: LineObservation,
    pub(crate) line_after: Option<LineObservation>,
    pub(crate) status_before: Option<[u8; 2]>,
    pub(crate) status_after: Option<[u8; 2]>,
    pub(crate) input: Option<[u8; 2]>,
    pub(crate) config_latch: Option<u8>,
    pub(crate) config_mask: Option<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ConfigMismatch {
    pub(crate) latch: u8,
    pub(crate) mask: u8,
    pub(crate) pull_enable: u8,
    pub(crate) pull_select: u8,
    pub(crate) direction: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MonitorFault<E> {
    Bus(E),
    Readback {
        register: u8,
        expected: u8,
        actual: u8,
    },
    UntrustedConfig,
    UnexpectedConfig(ConfigMismatch),
    UnexpectedEvent(EventEvidence),
    NotArmed,
    AlreadyArmed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RestoreError<E> {
    Bus(E),
    Readback {
        register: u8,
        expected: u8,
        actual: u8,
    },
    ConfigNotRestored(ConfigMismatch),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RestoreReport<E> {
    pub(crate) mask: Result<(), RestoreError<E>>,
    pub(crate) latch: Result<(), RestoreError<E>>,
    pub(crate) verify: Result<(), RestoreError<E>>,
}

impl<E> RestoreReport<E> {
    pub(crate) fn restored(&self) -> bool {
        self.mask.is_ok() && self.latch.is_ok() && self.verify.is_ok()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ArmReport {
    pub(crate) line: LineObservation,
    pub(crate) input: [u8; 2],
    pub(crate) status_before: [u8; 2],
    pub(crate) status_after: [u8; 2],
    pub(crate) config_latch: u8,
    pub(crate) config_mask: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SupervisionError<E> {
    Monitor(MonitorFault<E>),
    ArmFailed {
        primary: MonitorFault<E>,
        restore: RestoreReport<E>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CheckpointReport {
    pub(crate) snapshot: Snapshot,
    pub(crate) line: LineObservation,
    pub(crate) status_before: [u8; 2],
    pub(crate) status_after: [u8; 2],
    pub(crate) input: [u8; 2],
    pub(crate) config_latch: u8,
    pub(crate) config_mask: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CleanupSnapshot<E> {
    pub(crate) snapshot: Snapshot,
    pub(crate) status_error: Option<RestoreError<E>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct DisarmReport<E> {
    pub(crate) mode_irq: bool,
    pub(crate) armed_on_entry: bool,
    pub(crate) restore: RestoreReport<E>,
    /// Status/line evidence read failure from cleanup suppression, if any.
    pub(crate) cleanup_status_error: Option<RestoreError<E>>,
    pub(crate) status_before: Result<[u8; 2], RestoreError<E>>,
    pub(crate) status_after: Result<[u8; 2], RestoreError<E>>,
    pub(crate) line_before: LineObservation,
    pub(crate) line_after: LineObservation,
    pub(crate) first_event: Option<EventEvidence>,
    pub(crate) new_event: bool,
}

impl<E> DisarmReport<E> {
    pub(crate) fn polled() -> Self {
        Self {
            mode_irq: false,
            armed_on_entry: false,
            restore: RestoreReport {
                mask: Ok(()),
                latch: Ok(()),
                verify: Ok(()),
            },
            cleanup_status_error: None,
            status_before: Ok([0; 2]),
            status_after: Ok([0; 2]),
            line_before: LineObservation {
                high: true,
                ..LineObservation::default()
            },
            line_after: LineObservation {
                high: true,
                ..LineObservation::default()
            },
            first_event: None,
            new_event: false,
        }
    }

    /// Configuration was restored to the verified unarmed state and no
    /// status/line evidence read in disarm failed. Event presence is reported
    /// separately by [`Self::events_clean`].
    pub(crate) fn restored(&self) -> bool {
        !self.mode_irq
            || (self.restore.restored()
                && self.cleanup_status_error.is_none()
                && self.status_before.is_ok()
                && self.status_after.is_ok())
    }

    /// No event occurred before or during disarming in a normal session.
    pub(crate) fn events_clean(&self) -> bool {
        !self.mode_irq || (self.first_event.is_none() && !self.new_event)
    }
}

#[derive(Clone, Copy)]
struct ConfigView {
    snapshot: Snapshot,
    pull_enable: u8,
    pull_select: u8,
    mask: [u8; 2],
}

impl ConfigView {
    fn into_snapshot(mut self, input: [u8; 2]) -> Snapshot {
        self.snapshot.port0.input = input[0];
        self.snapshot.port1.input = input[1];
        self.snapshot
    }

    fn pull_qualified(&self) -> bool {
        self.pull_enable & self.pull_select & PGOOD == PGOOD
    }

    fn unarmed_ok(&self) -> bool {
        let s = &self.snapshot;
        s.observation() != Observation::Unreliable
            && s.port0.direction & PGOOD == PGOOD
            && s.port0.latch & PGOOD == 0
            && self.mask[0] & PGOOD != 0
            && self.pull_qualified()
    }

    fn armed_ok(&self) -> bool {
        let s = &self.snapshot;
        s.observation_armed() != Observation::Unreliable
            && s.port0.direction & PGOOD == PGOOD
            && s.port0.latch & PGOOD == PGOOD
            && self.mask[0] & PGOOD == 0
            && self.pull_qualified()
    }

    fn mismatch(&self) -> ConfigMismatch {
        ConfigMismatch {
            latch: self.snapshot.port0.latch,
            mask: self.mask[0],
            pull_enable: self.pull_enable,
            pull_select: self.pull_select,
            direction: self.snapshot.port0.direction,
        }
    }

    fn armed_controls_match(&self, expected: u8) -> bool {
        let s = &self.snapshot;
        self.armed_ok()
            && s.port0.direction & (DISPLAY0 | PGOOD) == PGOOD
            && s.port0.output & DISPLAY0 == expected
            && s.port0.input & DISPLAY0 == expected
            && logic::gate_matches(s, true)
    }
}

/// Diagnostics for comparing IRQ-shadow and polled supervision sessions.
/// No event timestamps are emitted per row; failure evidence retains line
/// cycles in `EventEvidence`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct SupervisionReport {
    pub mode_irq: bool,
    pub simple_scan: bool,
    pub arm_successes: u32,
    pub disarms: u32,
    pub checkpoints: u32,
    pub input_checks: u32,
    pub line_checks: u32,
    pub events: u32,
}

struct ArmedState {
    baseline_sticky: u32,
}

pub(crate) struct PgoodSupervisor<L: IrqLine> {
    line: L,
    armed: Option<ArmedState>,
    first_event: Option<EventEvidence>,
    metrics: SupervisionReport,
}

impl<L: IrqLine> PgoodSupervisor<L> {
    pub(crate) fn new(line: L) -> Self {
        Self {
            line,
            armed: None,
            first_event: None,
            metrics: SupervisionReport {
                mode_irq: true,
                ..SupervisionReport::default()
            },
        }
    }

    pub(crate) fn is_armed(&self) -> bool {
        self.armed.is_some()
    }

    #[cfg(any(test, feature = "diagnostics"))]
    pub(crate) fn fixture_line(&mut self) -> &mut L {
        &mut self.line
    }

    #[cfg(any(test, feature = "diagnostics"))]
    pub(crate) fn fixture_arm_event_tracking(&mut self) {
        if self.armed.is_none() {
            self.first_event = None;
            self.metrics = SupervisionReport {
                mode_irq: true,
                ..SupervisionReport::default()
            };
            self.armed = Some(ArmedState { baseline_sticky: 0 });
        }
    }

    pub(crate) fn first_event(&self) -> Option<EventEvidence> {
        self.first_event
    }

    pub(crate) fn metrics(&self) -> SupervisionReport {
        self.metrics
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn checkpoint_count(&self) -> u32 {
        self.metrics.checkpoints
    }

    fn note_event(&mut self, evidence: EventEvidence) {
        self.metrics.events = self.metrics.events.saturating_add(1);
        if self.first_event.is_none() {
            self.first_event = Some(evidence);
        }
    }

    fn read_config<I: I2c>(bus: &mut I) -> Result<ConfigView, I::Error> {
        let [output0, output1] = read_pair(bus, 0x02)?;
        let [direction0, direction1] = read_pair(bus, 0x06)?;
        let [polarity0, polarity1] = read_pair(bus, 0x04)?;
        let [latch0, latch1] = read_pair(bus, PGOOD_INPUT_LATCH)?;
        let pull_enable = read_register(bus, PGOOD_PULL_ENABLE)?;
        let pull_select = read_register(bus, PGOOD_PULL_SELECT)?;
        let mask = read_pair(bus, PGOOD_INTERRUPT_MASK)?;
        Ok(ConfigView {
            snapshot: Snapshot {
                port0: super::Port {
                    input: 0,
                    output: output0,
                    direction: direction0,
                    polarity: polarity0,
                    latch: latch0,
                },
                port1: super::Port {
                    input: 0,
                    output: output1,
                    direction: direction1,
                    polarity: polarity1,
                    latch: latch1,
                },
            },
            pull_enable,
            pull_select,
            mask,
        })
    }

    fn event_evidence(
        phase: MonitorPhase,
        line_before: LineObservation,
        line_after: Option<LineObservation>,
    ) -> EventEvidence {
        EventEvidence {
            phase,
            line_before,
            line_after,
            ..EventEvidence::default()
        }
    }

    fn update_monitor<I: I2c>(
        bus: &mut I,
        register: u8,
        bits: u8,
    ) -> Result<(), MonitorFault<I::Error>> {
        masked_update(bus, register, PGOOD, bits).map_err(|error| match error {
            super::LatchError::InitialRead(error)
            | super::LatchError::Write(error)
            | super::LatchError::VerifyRead(error) => MonitorFault::Bus(error),
            super::LatchError::Mismatch { expected, actual } => MonitorFault::Readback {
                register,
                expected,
                actual,
            },
        })
    }

    fn update_restore<I: I2c>(
        bus: &mut I,
        register: u8,
        bits: u8,
    ) -> Result<(), RestoreError<I::Error>> {
        masked_update(bus, register, PGOOD, bits).map_err(|error| match error {
            super::LatchError::InitialRead(error)
            | super::LatchError::Write(error)
            | super::LatchError::VerifyRead(error) => RestoreError::Bus(error),
            super::LatchError::Mismatch { expected, actual } => RestoreError::Readback {
                register,
                expected,
                actual,
            },
        })
    }

    fn verify_unarmed<I: I2c>(bus: &mut I) -> Result<(), RestoreError<I::Error>> {
        let view = Self::read_config(bus).map_err(RestoreError::Bus)?;
        if view.unarmed_ok() {
            Ok(())
        } else {
            Err(RestoreError::ConfigNotRestored(view.mismatch()))
        }
    }

    fn restore_unarmed<I: I2c>(&mut self, bus: &mut I) -> RestoreReport<I::Error> {
        // Mask first so a newly armed latch cannot assert INT while restoring.
        let mask = Self::update_restore(bus, PGOOD_INTERRUPT_MASK, PGOOD);
        let latch = Self::update_restore(bus, PGOOD_INPUT_LATCH, 0);
        let verify = Self::verify_unarmed(bus);
        RestoreReport {
            mask,
            latch,
            verify,
        }
    }

    fn fail_arm<I: I2c>(
        &mut self,
        bus: &mut I,
        primary: MonitorFault<I::Error>,
    ) -> SupervisionError<I::Error> {
        self.line.disarm();
        let restore = self.restore_unarmed(bus);
        SupervisionError::ArmFailed { primary, restore }
    }

    /// Arm the expander monitor and MCU line only after verified stable bias
    /// with OE still low. Any low line, pending status, event, or uncertain
    /// write aborts and restores the normal unarmed configuration.
    pub(crate) fn arm<I: I2c>(
        &mut self,
        bus: &mut I,
    ) -> Result<ArmReport, SupervisionError<I::Error>> {
        if self.armed.is_some() {
            return Err(SupervisionError::Monitor(MonitorFault::AlreadyArmed));
        }
        self.first_event = None;
        self.metrics = SupervisionReport {
            mode_irq: true,
            ..SupervisionReport::default()
        };

        let line_before = self.line.observe();
        let mut evidence = Self::event_evidence(MonitorPhase::ArmPre, line_before, None);

        let view =
            Self::read_config(bus).map_err(|e| SupervisionError::Monitor(MonitorFault::Bus(e)))?;
        evidence.config_latch = Some(view.snapshot.port0.latch);
        evidence.config_mask = Some(view.mask[0]);

        let status_before = read_pair(bus, PGOOD_INTERRUPT_STATUS)
            .map_err(|e| SupervisionError::Monitor(MonitorFault::Bus(e)))?;
        evidence.status_before = Some(status_before);
        let line_mid = self.line.observe();
        evidence.line_after = Some(line_mid);

        if line_before.event_against(0) || line_mid.event_against(0) || status_before != [0, 0] {
            self.note_event(evidence);
            return Err(SupervisionError::Monitor(MonitorFault::UnexpectedEvent(
                evidence,
            )));
        }
        if !view.unarmed_ok() {
            return Err(SupervisionError::Monitor(MonitorFault::UnexpectedConfig(
                view.mismatch(),
            )));
        }

        let line_pre_input = self.line.observe();
        if line_pre_input.event_against(0) {
            evidence.line_after = Some(line_pre_input);
            self.note_event(evidence);
            return Err(SupervisionError::Monitor(MonitorFault::UnexpectedEvent(
                evidence,
            )));
        }

        let input =
            read_pair(bus, 0x00).map_err(|e| SupervisionError::Monitor(MonitorFault::Bus(e)))?;
        evidence.input = Some(input);
        let status_after = read_pair(bus, PGOOD_INTERRUPT_STATUS)
            .map_err(|e| SupervisionError::Monitor(MonitorFault::Bus(e)))?;
        evidence.status_after = Some(status_after);
        let line_after = self.line.observe();
        evidence.line_after = Some(line_after);

        if line_after.event_against(0) || status_after != [0, 0] || input[0] & PGOOD == 0 {
            self.note_event(evidence);
            return Err(SupervisionError::Monitor(MonitorFault::UnexpectedEvent(
                evidence,
            )));
        }

        // Latch first, then unmask. Both writes preserve unrelated bits and
        // verify readback before proceeding.
        if let Err(primary) = Self::update_monitor(bus, PGOOD_INPUT_LATCH, PGOOD) {
            return Err(self.fail_arm(bus, primary));
        }
        if let Err(primary) = Self::update_monitor(bus, PGOOD_INTERRUPT_MASK, 0) {
            return Err(self.fail_arm(bus, primary));
        }

        let line_pre_arm = self.line.observe();
        let status_pre_arm = match read_pair(bus, PGOOD_INTERRUPT_STATUS) {
            Ok(status) => status,
            Err(error) => {
                return Err(self.fail_arm(bus, MonitorFault::Bus(error)));
            }
        };
        if line_pre_arm.event_against(0) || status_pre_arm != [0, 0] {
            let evidence = EventEvidence {
                phase: MonitorPhase::ArmPost,
                line_before: line_pre_arm,
                line_after: None,
                status_before: Some(status_pre_arm),
                config_latch: Some(PGOOD),
                config_mask: Some(0),
                ..EventEvidence::default()
            };
            self.note_event(evidence);
            return Err(self.fail_arm(bus, MonitorFault::UnexpectedEvent(evidence)));
        }

        self.line.arm();
        let line_arm = self.line.observe();
        if line_arm.event_against(0) {
            let evidence = EventEvidence {
                phase: MonitorPhase::ArmPost,
                line_before: line_arm,
                line_after: None,
                status_before: Some(status_pre_arm),
                config_latch: Some(PGOOD),
                config_mask: Some(0),
                ..EventEvidence::default()
            };
            self.note_event(evidence);
            return Err(self.fail_arm(bus, MonitorFault::UnexpectedEvent(evidence)));
        }

        // Repeat full status/input/config qualification through the newly
        // armed configuration before publishing armed state.
        let report = match self.armed_checkpoint(bus, MonitorPhase::ArmPost, 0) {
            Ok(report) => report,
            Err(SupervisionError::Monitor(primary)) => return Err(self.fail_arm(bus, primary)),
            Err(other) => return Err(other),
        };

        self.armed = Some(ArmedState {
            baseline_sticky: report.line.sticky,
        });
        self.metrics.arm_successes = self.metrics.arm_successes.saturating_add(1);
        Ok(ArmReport {
            line: report.line,
            input: report.input,
            status_before: report.status_before,
            status_after: report.status_after,
            config_latch: report.config_latch,
            config_mask: report.config_mask,
        })
    }

    fn armed_checkpoint<I: I2c>(
        &mut self,
        bus: &mut I,
        phase: MonitorPhase,
        baseline: u32,
    ) -> Result<CheckpointReport, SupervisionError<I::Error>> {
        let line_before = self.line.observe();
        let mut evidence = Self::event_evidence(phase, line_before, None);
        let view =
            Self::read_config(bus).map_err(|e| SupervisionError::Monitor(MonitorFault::Bus(e)))?;
        evidence.config_latch = Some(view.snapshot.port0.latch);
        evidence.config_mask = Some(view.mask[0]);
        let line_config = self.line.observe();
        evidence.line_after = Some(line_config);

        let status_before = read_pair(bus, PGOOD_INTERRUPT_STATUS)
            .map_err(|e| SupervisionError::Monitor(MonitorFault::Bus(e)))?;
        evidence.status_before = Some(status_before);
        if line_before.event_against(baseline)
            || line_config.event_against(baseline)
            || status_before != [0, 0]
        {
            self.note_event(evidence);
            return Err(SupervisionError::Monitor(MonitorFault::UnexpectedEvent(
                evidence,
            )));
        }
        let line_pre_input = self.line.observe();
        if line_pre_input.event_against(baseline) {
            evidence.line_after = Some(line_pre_input);
            self.note_event(evidence);
            return Err(SupervisionError::Monitor(MonitorFault::UnexpectedEvent(
                evidence,
            )));
        }

        // The input read acknowledges latched interrupts; all pre-read and
        // post-read evidence is retained in the event record.
        let input =
            read_pair(bus, 0x00).map_err(|e| SupervisionError::Monitor(MonitorFault::Bus(e)))?;
        evidence.input = Some(input);
        let status_after = read_pair(bus, PGOOD_INTERRUPT_STATUS)
            .map_err(|e| SupervisionError::Monitor(MonitorFault::Bus(e)))?;
        evidence.status_after = Some(status_after);
        let line_after = self.line.observe();
        evidence.line_after = Some(line_after);

        if line_after.event_against(baseline) || status_after != [0, 0] || input[0] & PGOOD == 0 {
            self.note_event(evidence);
            return Err(SupervisionError::Monitor(MonitorFault::UnexpectedEvent(
                evidence,
            )));
        }

        let snapshot = view.into_snapshot(input);
        if !view.armed_ok() {
            return Err(SupervisionError::Monitor(MonitorFault::UnexpectedConfig(
                view.mismatch(),
            )));
        }

        self.metrics.checkpoints = self.metrics.checkpoints.saturating_add(1);
        Ok(CheckpointReport {
            snapshot,
            line: line_after,
            status_before,
            status_after,
            input,
            config_latch: view.snapshot.port0.latch,
            config_mask: view.mask[0],
        })
    }

    /// Full armed-session check with monitored input read and configuration
    /// validation. Event/status evidence is captured before input ACK.
    pub(crate) fn checkpoint<I: I2c>(
        &mut self,
        bus: &mut I,
        phase: MonitorPhase,
    ) -> Result<CheckpointReport, SupervisionError<I::Error>> {
        let Some(armed) = self.armed.as_ref() else {
            return Err(SupervisionError::Monitor(MonitorFault::NotArmed));
        };
        let baseline = armed.baseline_sticky;
        self.armed_checkpoint(bus, phase, baseline)
    }

    /// Centralized monitored input read for SPV/control transactions. It
    /// observes status and the sticky line before acknowledging input and
    /// rechecks both afterwards; an event never returns a healthy result.
    pub(crate) fn read_input_checked<I: I2c>(
        &mut self,
        bus: &mut I,
        phase: MonitorPhase,
    ) -> Result<[u8; 2], SupervisionError<I::Error>> {
        let Some(armed) = self.armed.as_ref() else {
            return Err(SupervisionError::Monitor(MonitorFault::NotArmed));
        };
        let baseline = armed.baseline_sticky;
        self.metrics.input_checks = self.metrics.input_checks.saturating_add(1);

        let line_before = self.line.observe();
        let mut evidence = Self::event_evidence(phase, line_before, None);
        if line_before.event_against(baseline) {
            self.note_event(evidence);
            return Err(SupervisionError::Monitor(MonitorFault::UnexpectedEvent(
                evidence,
            )));
        }
        let status_before = read_pair(bus, PGOOD_INTERRUPT_STATUS)
            .map_err(|e| SupervisionError::Monitor(MonitorFault::Bus(e)))?;
        evidence.status_before = Some(status_before);
        if status_before != [0, 0] {
            self.note_event(evidence);
            return Err(SupervisionError::Monitor(MonitorFault::UnexpectedEvent(
                evidence,
            )));
        }
        let line_pre_input = self.line.observe();
        if line_pre_input.event_against(baseline) {
            evidence.line_after = Some(line_pre_input);
            self.note_event(evidence);
            return Err(SupervisionError::Monitor(MonitorFault::UnexpectedEvent(
                evidence,
            )));
        }

        let input =
            read_pair(bus, 0x00).map_err(|e| SupervisionError::Monitor(MonitorFault::Bus(e)))?;
        evidence.input = Some(input);
        let status_after = read_pair(bus, PGOOD_INTERRUPT_STATUS)
            .map_err(|e| SupervisionError::Monitor(MonitorFault::Bus(e)))?;
        evidence.status_after = Some(status_after);
        let line_after = self.line.observe();
        evidence.line_after = Some(line_after);
        if line_after.event_against(baseline) || status_after != [0, 0] || input[0] & PGOOD == 0 {
            self.note_event(evidence);
            return Err(SupervisionError::Monitor(MonitorFault::UnexpectedEvent(
                evidence,
            )));
        }
        Ok(input)
    }

    /// Cheap bounded checkpoint: sample GPIO34 level, hardware status and
    /// sticky flag without I2C. Records first event evidence.
    pub(crate) fn line_check(&mut self, phase: MonitorPhase) -> Option<EventEvidence> {
        let baseline = self.armed.as_ref()?.baseline_sticky;
        self.metrics.line_checks = self.metrics.line_checks.saturating_add(1);
        let line = self.line.observe();
        if line.event_against(baseline) {
            let evidence = Self::event_evidence(phase, line, Some(line));
            self.note_event(evidence);
            Some(evidence)
        } else {
            None
        }
    }

    /// Configuration-only snapshot for cleanup suppression. It does not
    /// acknowledge input interrupts, records line/status evidence only while
    /// armed, and leaves the trust decision to
    /// [`Snapshot::cleanup_trusted`].
    pub(crate) fn cleanup_snapshot<I: I2c>(
        &mut self,
        bus: &mut I,
    ) -> Result<CleanupSnapshot<I::Error>, SupervisionError<I::Error>> {
        let view =
            Self::read_config(bus).map_err(|e| SupervisionError::Monitor(MonitorFault::Bus(e)))?;
        let mut status_error = None;
        if let Some(armed) = self.armed.as_ref() {
            let baseline = armed.baseline_sticky;
            let line_before = self.line.observe();
            let mut evidence = Self::event_evidence(MonitorPhase::FinalCheck, line_before, None);
            evidence.config_latch = Some(view.snapshot.port0.latch);
            evidence.config_mask = Some(view.mask[0]);
            let status = read_pair(bus, PGOOD_INTERRUPT_STATUS);
            evidence.status_before = status.as_ref().ok().copied();
            let status_event = match status {
                Ok(status) => status != [0, 0],
                Err(error) => {
                    status_error = Some(RestoreError::Bus(error));
                    true
                }
            };
            let line_after = self.line.observe();
            evidence.line_after = Some(line_after);
            if line_before.event_against(baseline)
                || line_after.event_against(baseline)
                || status_event
            {
                self.note_event(evidence);
            }
        }
        Ok(CleanupSnapshot {
            snapshot: view.into_snapshot([0, 0]),
            status_error,
        })
    }

    /// Disarm the monitor, restore the normal unlatched/masked configuration
    /// with readback, and retain first-event evidence. All steps are attempted
    /// and all results retained even after a failure.
    pub(crate) fn disarm<I: I2c>(&mut self, bus: &mut I) -> DisarmReport<I::Error> {
        self.metrics.disarms = self.metrics.disarms.saturating_add(1);
        let armed_on_entry = self.armed.take().is_some();
        let baseline = 0;
        let line_before = self.line.observe();
        let status_before = read_pair(bus, PGOOD_INTERRUPT_STATUS).map_err(RestoreError::Bus);

        let status_before_event = match &status_before {
            Ok(status) => *status != [0, 0],
            Err(_) => true,
        };
        let event_on_entry = line_before.event_against(baseline) || status_before_event;
        let prior_event = self.first_event.take();

        // Keep MCU edge capture active while the expander is masked and
        // unlatched so a PGOOD pulse during restoration cannot lose both its
        // sticky MCU evidence and its soon-masked expander status.
        let restore = self.restore_unarmed(bus);
        let status_after = read_pair(bus, PGOOD_INTERRUPT_STATUS).map_err(RestoreError::Bus);
        let line_active = self.line.observe();
        self.line.disarm();
        let line_post = self.line.observe();
        let line_after = if line_active.event_against(baseline) {
            line_active
        } else {
            line_post
        };

        let mut new_event = armed_on_entry && event_on_entry;
        if let Ok(status) = status_after
            && status != [0, 0]
        {
            new_event = true;
        }
        if armed_on_entry
            && (status_after.is_err()
                || line_active.event_against(baseline)
                || line_post.event_against(baseline))
        {
            new_event = true;
        }

        let mut first_event = prior_event;
        if first_event.is_none() && new_event {
            let evidence = EventEvidence {
                phase: MonitorPhase::Disarm,
                line_before,
                line_after: Some(line_after),
                status_before: status_before.as_ref().ok().copied(),
                status_after: status_after.as_ref().ok().copied(),
                ..EventEvidence::default()
            };
            first_event = Some(evidence);
        }
        DisarmReport {
            mode_irq: true,
            armed_on_entry,
            restore,
            cleanup_status_error: None,
            status_before,
            status_after,
            line_before,
            line_after,
            first_event,
            new_event,
        }
    }
}

/// Runtime-selected supervision. Selection occurs before any bias/power
/// operation; IRQ unavailability leaves the existing polled path selected.
pub(crate) struct SelectedSupervision<L: IrqLine = NoIrq> {
    inner: Option<PgoodSupervisor<L>>,
    simple_scan: bool,
}

impl<L: IrqLine> SelectedSupervision<L> {
    pub(crate) fn polled() -> Self {
        Self {
            inner: None,
            simple_scan: false,
        }
    }

    pub(crate) fn irq(line: L) -> Self {
        Self {
            inner: Some(PgoodSupervisor::new(line)),
            simple_scan: false,
        }
    }

    pub(crate) fn simple_irq(line: L) -> Self {
        Self {
            inner: Some(PgoodSupervisor::new(line)),
            simple_scan: true,
        }
    }

    pub(crate) fn from_optional_irq(line: Option<L>) -> Self {
        match line {
            Some(line) => Self::simple_irq(line),
            None => Self::polled(),
        }
    }

    pub(crate) fn selected(&self) -> bool {
        self.inner.is_some()
    }

    pub(crate) fn simple_scan(&self) -> bool {
        self.simple_scan && self.inner.is_some()
    }

    pub(crate) fn inner_mut(&mut self) -> Option<&mut PgoodSupervisor<L>> {
        self.inner.as_mut()
    }

    pub(crate) fn disarm<I: I2c>(&mut self, bus: &mut I) -> DisarmReport<I::Error> {
        match self.inner.as_mut() {
            Some(supervisor) => supervisor.disarm(bus),
            None => DisarmReport::polled(),
        }
    }

    pub(crate) fn first_event(&self) -> Option<EventEvidence> {
        self.inner.as_ref().and_then(PgoodSupervisor::first_event)
    }

    pub(crate) fn metrics(&self) -> SupervisionReport {
        let mut report = self
            .inner
            .as_ref()
            .map_or_else(SupervisionReport::default, PgoodSupervisor::metrics);
        report.simple_scan = self.simple_scan();
        report
    }
}

#[cfg(test)]
mod tests;
