// SPDX-License-Identifier: Apache-2.0

//! Exclusive ownership of the detached classic ESP32 scan transport.
//!
//! The HAL keeps responsibility for peripheral and clock guards. Real panel
//! pins are never handed to its eager parallel-output constructor.

use crate::{
    explicit_frame::cadence::ImageSchedule,
    resources::{BoardResources, PgoodInterruptResources},
};
use esp_hal::{
    Blocking,
    gpio::{AnyPin, Flex, NoPin, OutputConfig, Pin},
    i2s::parallel::{I2sParallel, TxEightBits},
    peripherals::{DMA_I2S1, GPIO0, GPIO2, GPIO21, GPIO22, GPIO32, GPIO33, I2C0, I2S1},
    time::Rate,
};

pub(crate) struct BusResources<'d> {
    pub(crate) i2c: I2C0<'d>,
    pub(crate) sda: GPIO21<'d>,
    pub(crate) scl: GPIO22<'d>,
    pub(crate) pgood_interrupt: Option<PgoodInterruptResources<'d>>,
}

/// Unconfigured scan resources. Merely moving the pin tokens into this
/// owner does not configure a pad or start I2S.
pub(crate) struct PendingScan<'d> {
    i2s: I2S1<'d>,
    dma_channel: DMA_I2S1<'d>,
    data: [AnyPin<'d>; 8],
    cl: GPIO0<'d>,
    le: GPIO2<'d>,
    ckv: GPIO32<'d>,
    sph: GPIO33<'d>,
    schedule: ImageSchedule,
}

pub(crate) fn split<'d>(
    resources: BoardResources<'d>,
    schedule: ImageSchedule,
) -> (BusResources<'d>, PendingScan<'d>) {
    let bus = BusResources {
        i2c: resources.i2c,
        sda: resources.sda,
        scl: resources.scl,
        pgood_interrupt: resources.pgood_interrupt,
    };
    let scan = PendingScan {
        i2s: resources.i2s,
        dma_channel: resources.dma_channel,
        data: [
            resources.d0.degrade(),
            resources.d1.degrade(),
            resources.d2.degrade(),
            resources.d3.degrade(),
            resources.d4.degrade(),
            resources.d5.degrade(),
            resources.d6.degrade(),
            resources.d7.degrade(),
        ],
        cl: resources.cl,
        le: resources.le,
        ckv: resources.ckv,
        sph: resources.sph,
        schedule,
    };
    (bus, scan)
}

struct Pins<'d> {
    data: [Flex<'d>; 8],
    cl: Flex<'d>,
    le: Flex<'d>,
    ckv: Flex<'d>,
    sph: Flex<'d>,
}

/// Configure a pin with its output driver and input buffer disabled, no
/// pull, and a low software output latch. Flex::new resets its GPIO route.
fn park<'d>(pin: impl Pin + 'd) -> Flex<'d> {
    let mut pad = Flex::new(pin);
    pad.set_output_enable(false);
    pad.set_low();
    pad.apply_output_config(&OutputConfig::default());
    pad.set_input_enable(false);
    pad
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TransferState {
    Unconfigured,
    Ready,
    Faulted,
}

/// Persistent internal DMA arena and descriptor storage for the powered
/// explicit path. The HAL static cells initialise this storage once per boot;
/// raw pointers are stored so each operation creates a short-lived exclusive
/// borrow only while the session is active and after verified DMA stop.
/// CLAIMED remains held after the first claim; the active-session flag gates
/// reuse across verified refreshes.
pub(crate) struct OpticalStorage {
    pub(crate) arena: *mut u8,
    pub(crate) arena_len: usize,
    pub(crate) descriptors: *mut esp_hal::dma::DmaDescriptor,
    pub(crate) descriptor_count: usize,
}

/// Owns the I2S1 clock guards and every scan pad. Initially detached; powered
/// routing requires a separate checked step.
pub(crate) struct DetachedScan<'d> {
    parallel: I2sParallel<'d, Blocking>,
    pins: Pins<'d>,
    state: TransferState,
    // Set before OUTLINK_START; clear only after verified finite completion.
    dma_pending: bool,
    explicit_routed: bool,
    optical_storage: Option<OpticalStorage>,
    optical_session_active: bool,
    ckv_direct: bool,
    schedule: ImageSchedule,
}

impl<'d> PendingScan<'d> {
    /// This is a hardware operation. Call only after the owning board has
    /// inspected retained power and established verified digital standby.
    pub(crate) fn initialize_detached(self) -> DetachedScan<'d> {
        let pins = Pins {
            data: self.data.map(park),
            cl: park(self.cl),
            le: park(self.le),
            ckv: park(self.ckv),
            sph: park(self.sph),
        };
        let parallel = I2sParallel::new(
            self.i2s,
            self.dma_channel,
            Rate::from_mhz(32),
            TxEightBits::new(NoPin, NoPin, NoPin, NoPin, NoPin, NoPin, NoPin, NoPin),
            NoPin,
        );
        DetachedScan {
            parallel,
            pins,
            state: TransferState::Unconfigured,
            // The owned HAL constructor resets TX/DMA without starting a link.
            dma_pending: false,
            explicit_routed: false,
            optical_storage: None,
            optical_session_active: false,
            ckv_direct: false,
            schedule: self.schedule,
        }
    }
}

// Register access is isolated in this module and requires the owned HAL guard.
#[allow(unsafe_code)]
mod registers;

mod pins;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ScanError {
    Configuration(registers::ConfigError),
    Explicit(registers::TransferError),
    NotPrepared,
    Route(pins::RouteError),
}

#[cfg(feature = "diagnostics")]
impl ScanError {
    pub(crate) fn is_expected_deadline_fixture(&self) -> bool {
        matches!(
            self,
            Self::Explicit(registers::TransferError::CycleRefill {
                frame: 0,
                block: 0,
                reason: crate::explicit_frame::cadence::TimingFault::ProducerLate,
                ..
            })
        )
    }

    pub(crate) fn is_expected_deadline_pending_stop(&self) -> bool {
        matches!(
            self,
            Self::Route(pins::RouteError::Stop(stop))
                if stop.reason == crate::dma_poll::PollError::DmaUnconfirmed && stop.dma_pending
        )
    }
}

impl crate::power::lifecycle::ScanControl for DetachedScan<'_> {
    type Error = ScanError;

    fn quiesce(&mut self) -> Result<(), Self::Error> {
        DetachedScan::quiesce(self).map_err(ScanError::Route)
    }
}

pub(crate) struct ScanSlot<'d> {
    pending: Option<PendingScan<'d>>,
    active: Option<DetachedScan<'d>>,
}

impl<'d> ScanSlot<'d> {
    pub(crate) fn new(pending: PendingScan<'d>) -> Self {
        Self {
            pending: Some(pending),
            active: None,
        }
    }

    fn active(&mut self) -> Result<&mut DetachedScan<'d>, ScanError> {
        self.active.as_mut().ok_or(ScanError::NotPrepared)
    }
}

#[cfg(all(feature = "diagnostics", target_arch = "xtensa"))]
impl DetachedScan<'_> {
    pub(crate) fn attach_pad_counters(
        &mut self,
        counters: &mut crate::PadCounters<'_>,
    ) -> Result<(), ScanError> {
        if self.state != TransferState::Ready || !self.explicit_routed || self.dma_pending {
            return Err(ScanError::NotPrepared);
        }
        counters.attach_inputs(
            self.pins.cl.peripheral_input(),
            self.pins.sph.peripheral_input(),
            self.pins.le.peripheral_input(),
            self.pins.data[0].peripheral_input(),
            self.pins.data[1].peripheral_input(),
        );
        Ok(())
    }
}

impl crate::power::lifecycle::ScanControl for ScanSlot<'_> {
    type Error = ScanError;

    fn prepare(&mut self) -> Result<(), Self::Error> {
        let pending = self.pending.take().ok_or(ScanError::NotPrepared)?;
        let scan = pending.initialize_detached();
        self.active = Some(scan);
        self.active()?
            .configure_scan_profile()
            .map_err(ScanError::Configuration)
    }

    fn quiesce(&mut self) -> Result<(), Self::Error> {
        match self.active.as_mut() {
            Some(scan) => scan.quiesce().map_err(ScanError::Route),
            None => Ok(()), // Pending tokens have never configured the pads.
        }
    }
}
