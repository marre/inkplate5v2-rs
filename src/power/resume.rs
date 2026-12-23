// SPDX-License-Identifier: Apache-2.0

//! Shared, allocation-free wait points for resumable power lifecycle stages.
//!
//! A stage returns [`Step::Wait`] only after completing any preceding bus
//! transaction and before the next verification or bus operation. Callers
//! must honor the requested duration before polling the stage again. The
//! blocking driver uses `DelayNs`; an event/async driver may suspend between
//! checks. No bus transaction is held across a wait point.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum WaitPhase {
    ContainmentPanelGap,
    ContainmentVcomGap,
    RampPoll,
    RampSettle,
    BiasVerify,
    DischargePoll,
    DischargeSettle,
    SleepGuard,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct WaitRequest {
    pub phase: WaitPhase,
    pub milliseconds: u32,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Step<T> {
    Wait(WaitRequest),
    Done(T),
}
