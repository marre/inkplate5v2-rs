// SPDX-License-Identifier: Apache-2.0

use super::shared::{Command, DisplayPhase, DisplayShared, OperationOutcome};
use super::{DisplayClock, DisplayWait, FailureReport, RefreshSummary};
use crate::power::{
    lifecycle::{
        CleanupPrelude, Controller, ScanControl,
        operation::{OperationNotice, OperationPhase, RefreshMachine},
        optical::ExplicitOpticalScan,
    },
    recovery::RecoveryMachine,
    resume::Step,
};
use crate::{Framebuffer, power::supervision::IrqLine};
use embedded_hal::i2c::I2c;

#[allow(clippy::large_enum_variant)]
// Worker stack state only; no heap allocation/boxing is available in the BSP.
enum Active<Ie, Te> {
    Refresh {
        id: super::OperationId,
        frame: Framebuffer<'static>,
        machine: RefreshMachine<Ie, Te>,
        started_us: u64,
        scan_started_us: Option<u64>,
        scan_complete_us: Option<u64>,
    },
    Recover {
        id: super::OperationId,
        prelude: Option<CleanupPrelude<Ie, Te>>,
        recovery: RecoveryMachine<Ie>,
    },
}

pub(crate) struct WorkerCore<'s, I: I2c, T, L: IrqLine>
where
    T: ExplicitOpticalScan,
{
    controller: Controller<I, T, L>,
    shared: &'s DisplayShared,
    active: Option<Active<I::Error, <T as ScanControl>::Error>>,
}

impl<'s, I: I2c, T, L: IrqLine> WorkerCore<'s, I, T, L>
where
    T: ExplicitOpticalScan,
    I::Error: core::fmt::Debug,
    <T as ScanControl>::Error: core::fmt::Debug,
{
    pub(crate) fn new(controller: Controller<I, T, L>, shared: &'s DisplayShared) -> Self {
        Self {
            controller,
            shared,
            active: None,
        }
    }

    fn start_command(&mut self, command: Command, clock: &impl DisplayClock) {
        match command {
            Command::Refresh { id, frame } => {
                self.shared.update_phase(id, DisplayPhase::PowerUp);
                self.active = Some(Active::Refresh {
                    id,
                    frame,
                    machine: RefreshMachine::new(),
                    started_us: clock.now_us(),
                    scan_started_us: None,
                    scan_complete_us: None,
                });
            }
            Command::Recover { id } => {
                self.shared.update_phase(id, DisplayPhase::Recover);
                let mut now_us = || clock.now_us();
                match self.controller.begin_recover(&mut now_us) {
                    Ok((prelude, recovery)) => {
                        self.active = Some(Active::Recover {
                            id,
                            prelude: Some(prelude),
                            recovery,
                        });
                    }
                    Err(error) => {
                        self.shared
                            .finish_recover(id, false, FailureReport::capture(&error));
                    }
                }
            }
        }
    }

    pub(crate) async fn run<W: DisplayWait>(&mut self, wait: &mut W, clock: &impl DisplayClock) {
        loop {
            if self.active.is_none()
                && let Some(command) = self.shared.take_command()
            {
                self.start_command(command, clock);
            }
            if self.active.is_some() {
                self.drive_active(wait, clock).await;
                continue;
            }
            self.shared.wait_for_work().await;
        }
    }

    async fn drive_active<W: DisplayWait>(&mut self, wait: &mut W, clock: &impl DisplayClock) {
        let Self {
            controller,
            shared,
            active,
        } = self;
        if matches!(active, Some(Active::Refresh { .. })) {
            loop {
                let (step, scan_complete, scan_started_now, scan_complete_now, phase) = {
                    let Some(Active::Refresh { frame, machine, .. }) = active.as_mut() else {
                        return;
                    };
                    let mut scan_complete = false;
                    let mut scan_started_now = None;
                    let mut scan_complete_now = None;
                    let mut phase = None;
                    let frame_view = frame.as_frame();
                    let mut observe = |_| {};
                    let mut notice = |notice: OperationNotice| match notice {
                        OperationNotice::Phase(next) => {
                            let next = match next {
                                OperationPhase::PowerUp => DisplayPhase::PowerUp,
                                OperationPhase::BiasRamp => DisplayPhase::BiasRamp,
                                OperationPhase::Scan => {
                                    scan_started_now = Some(clock.now_us());
                                    DisplayPhase::Scan
                                }
                                OperationPhase::ScanComplete => DisplayPhase::ScanComplete,
                                OperationPhase::Shutdown => DisplayPhase::Shutdown,
                                OperationPhase::FaultCleanup => DisplayPhase::FaultCleanup,
                            };
                            phase = Some(next);
                        }
                        OperationNotice::ScanComplete => {
                            scan_complete = true;
                            scan_complete_now = Some(clock.now_us());
                        }
                    };
                    let mut now_ms = || clock.now_ms();
                    let mut now_us = || clock.now_us();
                    let step = machine.poll(
                        controller,
                        frame_view,
                        &mut *wait,
                        &mut now_ms,
                        &mut now_us,
                        &mut observe,
                        &mut notice,
                    );
                    (
                        step,
                        scan_complete,
                        scan_started_now,
                        scan_complete_now,
                        phase,
                    )
                };
                if let Some(Active::Refresh {
                    id,
                    scan_started_us,
                    scan_complete_us,
                    ..
                }) = active.as_mut()
                {
                    let id = *id;
                    if let Some(started) = scan_started_now {
                        scan_started_us.get_or_insert(started);
                    }
                    if let Some(complete) = scan_complete_now {
                        scan_complete_us.get_or_insert(complete);
                    }
                    if scan_complete {
                        shared.publish_scan_complete(id);
                    }
                    if let Some(phase) = phase {
                        shared.update_phase(id, phase);
                    }
                }
                match step {
                    Step::Wait(request) => {
                        let Some(Active::Refresh { id, .. }) = active.as_ref() else {
                            return;
                        };
                        shared.update_phase(*id, wait_phase_to_display(request.phase));
                        wait.wait(request).await;
                    }
                    Step::Done(result) => {
                        let Some(Active::Refresh {
                            id,
                            frame,
                            started_us,
                            scan_started_us,
                            scan_complete_us,
                            ..
                        }) = active.take()
                        else {
                            return;
                        };
                        let (outcome, summary, diagnostic_report) = match result {
                            Ok(cycle) => {
                                let now_us = clock.now_us();
                                let scan_start = scan_started_us.unwrap_or(started_us);
                                let scan_end = scan_complete_us.unwrap_or(now_us);
                                let tx = controller.transactions_report();
                                (
                                    OperationOutcome::Ready,
                                    Some(RefreshSummary {
                                        total_us: now_us.saturating_sub(started_us),
                                        power_up_us: scan_start.saturating_sub(started_us),
                                        scan_us: scan_end.saturating_sub(scan_start),
                                        shutdown_us: now_us.saturating_sub(scan_end),
                                        cycle_elapsed_us: cycle.elapsed_us,
                                        frames: cycle.frames,
                                        blocks: cycle.blocks,
                                        max_refill_us: cycle.max_refill_us,
                                        max_late_us: cycle.max_late_us,
                                        min_margin_us: cycle.min_margin_us,
                                        max_handoff_us: cycle.max_handoff_us,
                                        transactions_total: tx.total,
                                        transactions_power_up: tx.power_up,
                                        transactions_arm: tx.arm,
                                        transactions_arm_us: tx.arm_us,
                                        transactions_setup: tx.setup,
                                        transactions_spv: tx.spv,
                                        transactions_rows: tx.rows,
                                        transactions_settle: tx.settle,
                                        transactions_rail_after: tx.rail_after,
                                        transactions_disarm: tx.disarm,
                                        transactions_disarm_us: tx.disarm_us,
                                        transactions_shutdown: tx.shutdown,
                                    }),
                                    None,
                                )
                            }
                            Err(error) => (
                                OperationOutcome::Fault {
                                    containment_verified: error.containment_verified(),
                                },
                                None,
                                Some(FailureReport::capture(&error)),
                            ),
                        };
                        shared.finish_refresh(id, outcome, frame, summary, diagnostic_report);
                        return;
                    }
                }
            }
        }
        if matches!(active, Some(Active::Recover { .. })) {
            loop {
                let step = {
                    let Some(Active::Recover {
                        prelude, recovery, ..
                    }) = active.as_mut()
                    else {
                        return;
                    };
                    let mut now_ms = || clock.now_ms();
                    let step = controller.poll_recovery(recovery, &mut now_ms);
                    let _ = prelude;
                    step
                };
                match step {
                    Step::Wait(request) => {
                        if let Some(Active::Recover { id, .. }) = active.as_ref() {
                            shared.update_phase(*id, DisplayPhase::Recover);
                        }
                        wait.wait(request).await;
                    }
                    Step::Done(power) => {
                        let Some(Active::Recover { id, prelude, .. }) = active.take() else {
                            return;
                        };
                        let (verified, diagnostic_report) = match prelude {
                            Some(prelude) => {
                                let cleanup = prelude.finish(power);
                                (cleanup.verified(), FailureReport::capture(&cleanup))
                            }
                            None => (false, FailureReport::capture(&"missing recovery prelude")),
                        };
                        shared.finish_recover(id, verified, diagnostic_report);
                        return;
                    }
                }
            }
        }
        *active = None;
    }
}

fn wait_phase_to_display(phase: crate::power::resume::WaitPhase) -> DisplayPhase {
    use crate::power::resume::WaitPhase as W;
    match phase {
        W::ContainmentPanelGap
        | W::ContainmentVcomGap
        | W::DischargePoll
        | W::DischargeSettle
        | W::SleepGuard => DisplayPhase::Shutdown,
        W::RampPoll | W::RampSettle | W::BiasVerify => DisplayPhase::BiasRamp,
    }
}

#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
mod target {
    use super::super::{DisplayClock, DisplayWait};
    use super::*;
    use crate::board::{BoardI2c, BoardLine, BoardScan, BoardState, Inkplate5V2};

    /// Rejected worker construction carrying the original board back to the
    /// caller so faulted hardware can still be explicitly recovered.
    pub struct WorkerRejected<'d> {
        state: BoardState,
        board: Inkplate5V2<'d>,
    }

    impl<'d> WorkerRejected<'d> {
        pub fn state(&self) -> BoardState {
            self.state
        }

        pub fn into_board(self) -> Inkplate5V2<'d> {
            self.board
        }
    }

    impl core::fmt::Debug for WorkerRejected<'_> {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("WorkerRejected")
                .field("state", &self.state)
                .finish()
        }
    }

    #[cfg(feature = "defmt")]
    impl defmt::Format for WorkerRejected<'_> {
        fn format(&self, f: defmt::Formatter<'_>) {
            defmt::write!(f, "WorkerRejected {{ state: {} }}", self.state());
        }
    }

    pub struct DisplayWorker<'d, 's> {
        core: WorkerCore<'s, BoardI2c<'d>, BoardScan<'d>, BoardLine<'d>>,
    }

    impl<'d, 's> DisplayWorker<'d, 's> {
        /// Move an already initialized, Idle board into the worker. The board
        /// must remain exclusively owned by the worker for its lifetime. On
        /// rejection the original board is returned in `WorkerRejected` so a
        /// faulted board retains its hardware owner for explicit recovery.
        pub fn new(
            board: Inkplate5V2<'d>,
            shared: &'s DisplayShared,
        ) -> Result<Self, WorkerRejected<'d>> {
            let controller = board
                .into_worker_controller()
                .map_err(|(state, board)| WorkerRejected { state, board })?;
            Ok(Self {
                core: WorkerCore::new(controller, shared),
            })
        }

        /// Long-lived worker loop. Must be polled by an executor/task; an
        /// abandoned executor makes no progress. Dropping the worker does not
        /// perform or await cleanup.
        pub async fn run<W: DisplayWait>(&mut self, wait: &mut W, clock: &impl DisplayClock) {
            self.core.run(wait, clock).await
        }
    }

    /// Classic ESP32 monotonic clock backed by the HAL LACT timer.
    pub struct SystemClock;

    impl DisplayClock for SystemClock {
        fn now_ms(&self) -> u64 {
            esp_hal::time::Instant::now()
                .duration_since_epoch()
                .as_millis()
        }

        fn now_us(&self) -> u64 {
            esp_hal::time::Instant::now()
                .duration_since_epoch()
                .as_micros()
        }
    }
}

#[cfg(all(feature = "esp32", target_arch = "xtensa"))]
pub use target::{DisplayWorker, SystemClock, WorkerRejected};
