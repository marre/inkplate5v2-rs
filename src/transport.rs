// SPDX-License-Identifier: Apache-2.0

//! Exclusive ownership of the detached classic ESP32 scan transport.
//!
//! The HAL keeps responsibility for peripheral and clock guards. Real
//! panel pins are never handed to its eager parallel-output constructor.

use crate::resources::{BoardResources, DMA_ROW_BYTES, DmaCapacityError};
use crate::row_attempt::TransferState;
use esp_hal::{
    Blocking,
    dma::DmaTxBuf,
    gpio::{AnyPin, Flex, NoPin, OutputConfig, Pin},
    i2s::parallel::{I2sParallel, TxEightBits},
    peripherals::{DMA_I2S1, GPIO0, GPIO2, GPIO21, GPIO22, GPIO32, GPIO33, I2C0, I2S1},
    time::Rate,
};

pub(crate) struct BusResources<'d> {
    pub(crate) i2c: I2C0<'d>,
    pub(crate) sda: GPIO21<'d>,
    pub(crate) scl: GPIO22<'d>,
}

/// Unconfigured scan resources. Merely moving the pin tokens into this
/// owner does not configure a pad or start I2S.
pub(crate) struct PendingScan<'d> {
    i2s: I2S1<'d>,
    dma_channel: DMA_I2S1<'d>,
    buffer: DmaTxBuf,
    data: [AnyPin<'d>; 8],
    cl: GPIO0<'d>,
    le: GPIO2<'d>,
    ckv: GPIO32<'d>,
    sph: GPIO33<'d>,
}

pub(crate) fn split<'d>(resources: BoardResources<'d>) -> (BusResources<'d>, PendingScan<'d>) {
    let bus = BusResources {
        i2c: resources.i2c,
        sda: resources.sda,
        scl: resources.scl,
    };
    let scan = PendingScan {
        i2s: resources.i2s,
        dma_channel: resources.dma_channel,
        buffer: resources.dma_buffer,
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

/// Current physical routing of the owned scan pads. Cleanup must detach
/// the exact set connected by the active route rather than assuming the
/// validated 8-bit lane mapping.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Routing {
    Detached,
    Standard,
    Native,
}

/// Owns the I2S1 clock guards, static DMA buffer and every scan pad.
/// Initially detached; powered routing requires a separate checked step.
pub(crate) struct DetachedScan<'d> {
    parallel: I2sParallel<'d, Blocking>,
    buffer: DmaTxBuf,
    pins: Pins<'d>,
    state: TransferState,
    // Set before OUTLINK_START; clear only after verified finite completion.
    dma_pending: bool,
    route: Routing,
    #[cfg(feature = "native16-probe")]
    native_descriptors: [Option<usize>; 2],
    #[cfg(all(feature = "native16-probe", feature = "transport-profile"))]
    native_profile: crate::NativeSequenceProfile,
    #[cfg(all(feature = "dma-panel-timing", feature = "encoded-demo"))]
    timing_buffers: Option<[DmaTxBuf; 2]>,
    #[cfg(feature = "transport-profile")]
    row_profile: crate::TransportBreakdown,
}

impl<'d> PendingScan<'d> {
    /// This is a hardware operation. Call only after the owning board has
    /// inspected retained power and established verified digital standby.
    /// The caller must not use a freshly allocated token as off-state proof.
    ///
    /// Insufficient capacity leaves every scan token with the caller,
    /// without touching I2S or GPIO.
    pub(crate) fn initialize_detached(self) -> Result<DetachedScan<'d>, (Self, DmaCapacityError)> {
        let actual = self.buffer.capacity();
        if actual < DMA_ROW_BYTES {
            return Err((self, DmaCapacityError { actual }));
        }
        let pins = Pins {
            data: self.data.map(park),
            cl: park(self.cl),
            le: park(self.le),
            ckv: park(self.ckv),
            sph: park(self.sph),
        };
        let parallel_rate = if cfg!(feature = "explicit32-dma") {
            32
        } else {
            16
        };
        let parallel = I2sParallel::new(
            self.i2s,
            self.dma_channel,
            Rate::from_mhz(parallel_rate),
            TxEightBits::new(NoPin, NoPin, NoPin, NoPin, NoPin, NoPin, NoPin, NoPin),
            NoPin,
        );
        Ok(DetachedScan {
            parallel,
            buffer: self.buffer,
            pins,
            state: TransferState::Unconfigured,
            // The owned HAL constructor resets TX/DMA without starting a link.
            dma_pending: false,
            route: Routing::Detached,
            #[cfg(feature = "native16-probe")]
            native_descriptors: [None, None],
            #[cfg(all(feature = "native16-probe", feature = "transport-profile"))]
            native_profile: crate::NativeSequenceProfile::default(),
            #[cfg(all(feature = "dma-panel-timing", feature = "encoded-demo"))]
            timing_buffers: None,
            #[cfg(feature = "transport-profile")]
            row_profile: crate::TransportBreakdown::default(),
        })
    }
}

impl DetachedScan<'_> {
    /// Stage only when no DMA access is possible. A faulted owner never
    /// exposes or rewrites its buffer or descriptors.
    pub(crate) fn stage(
        &mut self,
        packed: &[u8; DMA_ROW_BYTES],
    ) -> Result<(), registers::TransferError> {
        if !self.state.can_stage(self.dma_pending) {
            return Err(registers::TransferError::InvalidState);
        }
        self.buffer.fill(packed);
        self.state = TransferState::Staged;
        Ok(())
    }
}

// Register access is isolated in this module and requires the owned HAL guard.
#[allow(unsafe_code)]
mod registers;

mod pins;

#[cfg(feature = "dma-panel-timing")]
mod dma_timing;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ScanError {
    Configuration(registers::ConfigError),
    Capacity(DmaCapacityError),
    NotPrepared,
    Route(pins::RouteError),
    Stage(registers::TransferError),
    Transfer(registers::FailedTransfer),
}

impl crate::power::lifecycle::ScanControl for DetachedScan<'_> {
    type Error = ScanError;

    fn establish_idle(&mut self) -> Result<(), Self::Error> {
        self.route_powered_idle().map_err(ScanError::Route)
    }

    fn quiesce(&mut self) -> Result<(), Self::Error> {
        DetachedScan::quiesce(self).map_err(ScanError::Route)
    }
}

impl crate::power::lifecycle::FrameScan for DetachedScan<'_> {
    fn direct_step(&mut self, step: crate::timing::Step) -> Result<(), Self::Error> {
        DetachedScan::direct_step(self, step).map_err(ScanError::Route)
    }

    fn send_row(&mut self, row: &[u8; DMA_ROW_BYTES]) -> Result<(), Self::Error> {
        self.stage(row).map_err(ScanError::Stage)?;
        self.send_staged().map_err(ScanError::Transfer)
    }

    fn repeat_row(&mut self) -> Result<(), Self::Error> {
        self.send_repeated().map_err(ScanError::Transfer)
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

    #[cfg(feature = "transport-profile")]
    pub(crate) fn transport_breakdown(&self) -> Option<crate::TransportBreakdown> {
        self.active.as_ref().map(|scan| scan.row_profile)
    }

    fn active(&mut self) -> Result<&mut DetachedScan<'d>, ScanError> {
        self.active.as_mut().ok_or(ScanError::NotPrepared)
    }
}

impl crate::power::lifecycle::ScanControl for ScanSlot<'_> {
    type Error = ScanError;

    fn prepare(&mut self) -> Result<(), Self::Error> {
        let pending = self.pending.take().ok_or(ScanError::NotPrepared)?;
        match pending.initialize_detached() {
            Ok(scan) => self.active = Some(scan),
            Err((pending, error)) => {
                self.pending = Some(pending);
                return Err(ScanError::Capacity(error));
            }
        }
        #[cfg(feature = "explicit32-dma")]
        return self
            .active()?
            .configure_explicit_benchmark()
            .map_err(ScanError::Configuration);
        #[cfg(not(feature = "explicit32-dma"))]
        self.active()?
            .configure_scan_profile()
            .map_err(ScanError::Configuration)
    }

    fn establish_idle(&mut self) -> Result<(), Self::Error> {
        self.active()?
            .route_powered_idle()
            .map_err(ScanError::Route)
    }

    fn quiesce(&mut self) -> Result<(), Self::Error> {
        match self.active.as_mut() {
            Some(scan) => scan.quiesce().map_err(ScanError::Route),
            None => Ok(()), // Pending tokens have never configured the pads.
        }
    }
}

impl crate::power::lifecycle::FrameScan for ScanSlot<'_> {
    fn direct_step(&mut self, step: crate::timing::Step) -> Result<(), Self::Error> {
        self.active()?.direct_step(step).map_err(ScanError::Route)
    }

    fn send_row(&mut self, row: &[u8; DMA_ROW_BYTES]) -> Result<(), Self::Error> {
        self.active()?.stage(row).map_err(ScanError::Stage)?;
        self.active()?.send_staged().map_err(ScanError::Transfer)
    }

    fn repeat_row(&mut self) -> Result<(), Self::Error> {
        self.active()?.send_repeated().map_err(ScanError::Transfer)
    }
}

#[cfg(feature = "demo")]
pub(crate) mod probe;
