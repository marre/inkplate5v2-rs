// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![no_main]
use core::{fmt::Write, panic::PanicInfo};
use embassy_executor::Spawner;
use esp_bootloader_esp_idf::partitions::{PARTITION_TABLE_MAX_LEN, read_partition_table};
use esp_hal::{
    Blocking,
    clock::CpuClock,
    flash::{Config as FlashConfig, Flash, MultiCoreStrategy},
    psram::{Psram, PsramConfig, PsramVaddrMode},
    ram,
    rtc_cntl::{
        Rtc, RwdtStage, RwdtStageAction, WakeupSource,
        sleep::{LowPower, RtcSleepConfig},
        wakeup_cause,
    },
    time::{Duration, Instant},
    timer::timg::TimerGroup,
    uart::{Config, Uart},
};
use inkpanel::{
    config, network,
    retained::{self, Slot},
    serial::{Exit, Session},
};
use inkplate_config_storage::{
    Settings, Store,
    layout::{Entry, settings_index},
};
#[cfg(not(feature = "panel-off"))]
use inkplate5v2::Frame;
use inkplate5v2::{BoardResources, BoardState, Inkplate5V2, PgoodInterruptResources};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {
        core::hint::spin_loop()
    }
}

// SAFETY: this binary is the sole provider of the getrandom 0.4 custom
// symbol. getrandom supplies exclusive writable storage, possibly uninitialized.
#[unsafe(no_mangle)]
unsafe extern "Rust" fn __getrandom_v03_custom(
    dest: *mut u8,
    len: usize,
) -> Result<(), getrandom::Error> {
    let rng = esp_hal::rng::Trng::try_new().map_err(|_| getrandom::Error::UNSUPPORTED)?;
    if len != 0 {
        // SAFETY: initialize the entire destination before creating a slice.
        unsafe {
            dest.write_bytes(0, len);
            rng.read(core::slice::from_raw_parts_mut(dest, len));
        }
    }
    Ok(())
}

#[ram(unstable(rtc_slow, persistent))]
static mut RTC_SLOT: Slot = [0; core::mem::size_of::<Slot>()];

fn load() -> Slot {
    // SAFETY: this single boot task owns the RTC byte array. No invalid
    // bit patterns exist, including on cold boot or after interrupted writes.
    unsafe { (&raw const RTC_SLOT).read_volatile() }
}

fn persist(value: Slot) -> Result<(), ()> {
    // SAFETY: exclusive single-task access to retained RAM as above.
    unsafe {
        (&raw mut RTC_SLOT).write_volatile(value);
    }
    if load() == value { Ok(()) } else { Err(()) }
}

fn settings(
    flash: esp_hal::peripherals::FLASH<'_>,
    uart: &mut Uart<'_, Blocking>,
    rtc: &mut Rtc<'_>,
    timer: bool,
) -> Option<(Settings, inkpanel::schedule::Schedule)> {
    if esp_hal::efuse::flash_encryption() {
        return None;
    }
    let mut flash = Flash::new(
        flash,
        FlashConfig::default().with_multi_core_strategy(MultiCoreStrategy::Error),
    )
    .ok()?;
    let capacity = u32::try_from(flash.capacity()).ok()?;
    let mut buffer = [0; PARTITION_TABLE_MAX_LEN];
    let table = read_partition_table(&mut flash, &mut buffer).ok()?;
    let raw: heapless::Vec<_, 96> = table.iter().take(96).collect();
    let mut entries = heapless::Vec::<_, 96>::new();
    if table.iter().count() != raw.len() {
        return None;
    }
    for entry in &raw {
        entries
            .push(Entry {
                kind: entry.raw_type(),
                subtype: entry.raw_subtype(),
                label: entry.label(),
                offset: entry.offset(),
                size: entry.len(),
                flags: entry.flags(),
            })
            .ok()?;
    }
    let index = settings_index(&entries, capacity).ok()?;
    let mut store = Store::new(raw.get(index)?.as_flash_region(&mut flash).ok()?).ok()?;
    let mut manual = false;
    if !timer {
        let start = Instant::now();
        let mut session = Session::new(0);
        loop {
            let now = (Instant::now() - start).as_millis();
            match session.poll(now) {
                Exit::Normal => break,
                Exit::Update => {
                    manual = true;
                    break;
                }
                Exit::Continue => {}
            }
            rtc.rwdt.feed();
            if uart.read_ready() {
                let mut b = [0];
                if uart.read(&mut b) != Ok(1) {
                    return None;
                }
                if let Some(reply) = session.byte(now, b[0], &mut store) {
                    uart.write_str(&reply).ok()?;
                    uart.flush().ok()?;
                }
            } else {
                esp_hal::delay::Delay::new().delay_millis(1);
            }
        }
    }
    let s = store.load_supported().ok()??;
    let schedule = config::validate(&s).ok()?;
    (manual || (s.enabled && !cfg!(feature = "panel-off"))).then_some((s, schedule))
}

#[esp_hal::main]
async fn main(_spawner: Spawner) -> ! {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let mut rtc = Rtc::new(p.RTC_TIMER);
    rtc.rwdt
        .set_timeout(RwdtStage::Stage0, Duration::from_secs(30));
    rtc.rwdt
        .set_stage_action(RwdtStage::Stage0, RwdtStageAction::ResetSystem);
    rtc.rwdt.enable();
    let mut uart = Uart::new(p.UART0, Config::default().with_baudrate(115200))
        .unwrap()
        .with_tx(p.GPIO1)
        .with_rx(p.GPIO3);
    macro_rules! halt {
        ($reason:expr) => {{
            let _ = writeln!(uart, "Inkpanel stopped: {:?}", $reason);
            loop {
                rtc.rwdt.feed();
                esp_hal::delay::Delay::new().delay_millis(100);
            }
        }};
    }
    let timer = wakeup_cause().iter().eq([WakeupSource::Timer]);
    let resources = BoardResources {
        i2c: p.I2C0,
        sda: p.GPIO21,
        scl: p.GPIO22,
        i2s: p.I2S1,
        dma_channel: p.DMA_I2S1,
        cl: p.GPIO0,
        le: p.GPIO2,
        ckv: p.GPIO32,
        sph: p.GPIO33,
        d0: p.GPIO4,
        d1: p.GPIO5,
        d2: p.GPIO18,
        d3: p.GPIO19,
        d4: p.GPIO23,
        d5: p.GPIO25,
        d6: p.GPIO26,
        d7: p.GPIO27,
        pgood_interrupt: Some(PgoodInterruptResources {
            io_mux: p.IO_MUX,
            pin: p.GPIO34,
        }),
    };
    let mut board = Inkplate5V2::new(resources);
    if let Err(e) = board.initialize() {
        halt!(e);
    }
    let previous = load();
    if retained::decode(&previous, &[0; 32], false).is_err() {
        halt!("interrupted refresh, isolate and inspect");
    }
    let mut power = LowPower::new(p.LPWR);
    let mut sleep = RtcSleepConfig::deep();
    sleep.set_rtc_slowmem_pd_en(false);
    #[cfg(feature = "panel-off")]
    macro_rules! probe_sleep {
        () => {{
            if persist(retention_probe()).is_err() {
                halt!("RTC probe write");
            }
            let _ = writeln!(uart, "IPTEST SLEEP 5");
            let _ = uart.flush();
            power.set_wakeup_deadline(Instant::now() + Duration::from_secs(5));
            rtc.rwdt.disable();
            power.sleep_deep(sleep)
        }};
    }
    #[cfg(feature = "panel-off")]
    if timer {
        // Use the real slot layout with a deliberately empty display identity.
        // Never allow a diagnostic marker to satisfy a production GET.
        if previous != retention_probe() {
            halt!("timer wake without expected RTC slot");
        }
        let _ = writeln!(uart, "IPTEST TIMER RTC_OK");
        let _ = uart.flush();
    } else {
        let _ = writeln!(uart, "IPTEST PANEL_OFF");
    }
    let Some((settings, schedule)) = settings(p.FLASH, &mut uart, &mut rtc, timer) else {
        #[cfg(feature = "panel-off")]
        if !timer {
            probe_sleep!();
        }
        // The HAL requires a wake source even without an enabled profile.
        power.set_wakeup_deadline(Instant::now() + Duration::from_secs(86400));
        rtc.rwdt.disable();
        power.sleep_deep(sleep)
    };

    let id = config::identity(&settings);
    let Ok((mut record, failures)) = retained::decode(&previous, &id, timer) else {
        halt!("RTC");
    };
    let psram = Psram::new(
        p.PSRAM,
        PsramConfig {
            psram_vaddr_mode: PsramVaddrMode::Normal,
            ..Default::default()
        },
    );
    let (ptr, len) = psram.raw_parts();
    const TOTAL: usize = inkpanel::FRAME + network::SCRATCH;
    if ptr.is_null() || len < TOTAL {
        halt!("PSRAM capacity");
    }
    // SAFETY: checked exclusive PSRAM mapping, no APP CPU or PSRAM
    // allocator. Initialize before borrowing, then split disjoint buffers.
    let bytes = unsafe {
        ptr.write_bytes(0, TOTAL);
        core::slice::from_raw_parts_mut(ptr, TOTAL)
    };
    for mask in [0x55, 0xaa] {
        bytes.fill(mask);
        if core::hint::black_box(&*bytes).iter().any(|b| *b != mask) {
            halt!("PSRAM probe");
        }
    }
    let (frame, scratch) = bytes.split_at_mut(inkpanel::FRAME);
    esp_alloc::heap_allocator!(#[ram(reclaimed)] size: 96*1024);
    esp_rtos::start(TimerGroup::new(p.TIMG1).timer0);
    rtc.rwdt
        .set_timeout(RwdtStage::Stage0, Duration::from_secs(100));
    rtc.rwdt.feed();
    let mut time = None;
    let result = network::download(
        p.WIFI,
        &settings,
        &mut record,
        frame.try_into().unwrap(),
        scratch.try_into().unwrap(),
        &mut time,
    )
    .await;
    rtc.rwdt.feed();
    rtc.rwdt
        .set_timeout(RwdtStage::Stage0, Duration::from_secs(30));
    let stats = esp_alloc::HEAP.stats();
    let _ = writeln!(uart, "Network heap peak={} bytes", stats.max_usage);
    let failures = match result {
        Err(network::Failure::Radio) => halt!("radio teardown"),
        Err(e) => {
            let _ = writeln!(uart, "Fetch failed: {e:?}");
            failures.saturating_add(1).min(4)
        }
        Ok(None) => 0,
        #[cfg(feature = "panel-off")]
        Ok(Some(_)) => {
            // Drop the pending refresh without committing a validator.
            let _ = writeln!(uart, "IPTEST FRAME_OK RADIO_OFF");
            0
        }
        #[cfg(not(feature = "panel-off"))]
        Ok(Some(refresh)) => {
            let mut armed = true;
            let result = refresh.run(
                |image| {
                    persist(retained::encode(&id, image, 0, armed))?;
                    armed = false;
                    Ok::<_, ()>(())
                },
                |bytes| {
                    let frame = Frame::from_bytes(bytes).map_err(|_| ())?;
                    if let Err(e) = board.display().refresh(frame) {
                        halt!(e);
                    }
                    if board.state() != BoardState::Idle {
                        halt!("shutdown");
                    }
                    Ok(())
                },
            );
            if result.is_err() {
                halt!("RTC commit");
            }
            let _ = writeln!(uart, "Refresh complete, digital shutdown verified");
            0
        }
    };
    if board.state() != BoardState::Idle {
        halt!("not idle");
    }
    #[cfg(feature = "panel-off")]
    {
        let _ = (schedule, failures);
        probe_sleep!();
    }
    #[cfg(not(feature = "panel-off"))]
    {
        if persist(retained::encode(&id, &record, failures, false)).is_err() {
            halt!("RTC readback");
        }
        let seconds = if settings.enabled {
            schedule
                .delay(time.map(|t| t.now()), failures)
                .unwrap_or(3600)
        } else {
            86400
        };
        let _ = writeln!(uart, "Idle, sleep seconds={seconds}");
        let _ = uart.flush();
        power.set_wakeup_deadline(Instant::now() + Duration::from_secs(u64::from(seconds)));
        rtc.rwdt.disable();
        power.sleep_deep(sleep)
    }
}

#[cfg(feature = "panel-off")]
fn retention_probe() -> Slot {
    retained::encode(&[0x5a; 32], &inkpanel::empty_record(), 3, false)
}
