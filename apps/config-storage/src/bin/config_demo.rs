// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![no_main]

// Explicitly armed panel-off storage test. Never touches panel I2C/GPIO,
// Wi-Fi, PSRAM or the APP core, and never writes without an ARM command.
use core::fmt::Write;
use core::panic::PanicInfo;

use esp_bootloader_esp_idf::partitions::{PARTITION_TABLE_MAX_LEN, read_partition_table};
use esp_hal::{
    Blocking,
    delay::Delay,
    flash::{Config as FlashConfig, Flash, MultiCoreStrategy},
    rtc_cntl::{
        Rtc, RwdtStage, RwdtStageAction,
        sleep::{LowPower, RtcSleepConfig},
        wakeup_cause,
    },
    time::{Duration, Instant},
    uart::{Config as UartConfig, Uart},
};
use inkplate_config_storage::{
    Error, Settings, Store, WifiSecurity,
    layout::{Entry, settings_index},
};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

fn error_name(error: Error) -> &'static str {
    match error {
        Error::InvalidGeometry => "invalid geometry",
        Error::InvalidRecord => "invalid record",
        Error::NewerRevision => "newer revision",
        Error::Flash => "flash",
        Error::Verify => "verify",
    }
}

fn dummy(generation: u32) -> Option<Settings> {
    let mut settings = Settings {
        security: match generation % 3 {
            0 => WifiSecurity::Auto,
            1 => WifiSecurity::Wpa2,
            _ => WifiSecurity::Wpa3,
        },
        ..Settings::default()
    };
    write!(&mut settings.ssid, "test-ssid-{generation}").ok()?;
    write!(&mut settings.password, "test-password-{generation}").ok()?;
    write!(&mut settings.origin, "test-origin-{generation}").ok()?;
    write!(&mut settings.device_id, "test-device-{generation}").ok()?;
    Some(settings)
}

struct LineReader {
    bytes: [u8; 64],
    len: usize,
    overflow: bool,
}

impl LineReader {
    fn new() -> Self {
        Self {
            bytes: [0; 64],
            len: 0,
            overflow: false,
        }
    }

    fn poll(&mut self, serial: &mut Uart<'_, Blocking>) -> Option<&[u8]> {
        for _ in 0..64 {
            if !serial.read_ready() {
                break;
            }
            let mut byte = [0];
            if serial.read(&mut byte) != Ok(1) {
                self.overflow = true;
                continue;
            }
            match byte[0] {
                b'\r' | b'\n' => {
                    let len = self.len;
                    let valid = !self.overflow;
                    self.len = 0;
                    self.overflow = false;
                    if !valid {
                        return Some(&[]);
                    }
                    if len != 0 {
                        return Some(&self.bytes[..len]);
                    }
                }
                value if self.len < self.bytes.len() => {
                    self.bytes[self.len] = value;
                    self.len += 1;
                }
                _ => self.overflow = true,
            }
        }
        None
    }
}

fn number(line: &[u8], prefix: &[u8]) -> Option<u32> {
    let rest = line.strip_prefix(prefix)?;
    core::str::from_utf8(rest).ok()?.parse::<u32>().ok()
}

#[esp_hal::main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());
    let mut rtc = Rtc::new(p.RTC_TIMER);
    rtc.rwdt
        .set_timeout(RwdtStage::Stage0, Duration::from_secs(30));
    rtc.rwdt
        .set_stage_action(RwdtStage::Stage0, RwdtStageAction::ResetSystem);
    rtc.rwdt.enable();
    rtc.rwdt.feed();
    let mut serial = Uart::new(p.UART0, UartConfig::default().with_baudrate(115_200))
        .unwrap()
        .with_tx(p.GPIO1)
        .with_rx(p.GPIO3);
    let delay = Delay::new();
    let _ = writeln!(serial, "Config storage panel-off test: no automatic writes");
    let _ = writeln!(
        serial,
        "Commands: ARM STATUS | ARM CHECK <n> | ARM SAVE <n> | ARM RESET | ARM SLEEP <n>"
    );

    macro_rules! refuse {
        ($message:expr) => {{
            let _ = writeln!(serial, "CONFIG REFUSED: {}", $message);
            loop {
                rtc.rwdt.feed();
                delay.delay_millis(100);
            }
        }};
    }
    if esp_hal::efuse::flash_encryption() {
        refuse!("encrypted flash unsupported");
    }
    let mut flash = match Flash::new(
        p.FLASH,
        FlashConfig::default().with_multi_core_strategy(MultiCoreStrategy::Error),
    ) {
        Ok(flash) => flash,
        Err(_) => refuse!("flash init"),
    };
    let capacity = match u32::try_from(flash.capacity()) {
        Ok(capacity) => capacity,
        Err(_) => refuse!("capacity"),
    };
    let mut table_buffer = [0; PARTITION_TABLE_MAX_LEN];
    let table = match read_partition_table(&mut flash, &mut table_buffer) {
        Ok(table) => table,
        Err(_) => refuse!("partition table"),
    };
    let mut raw = heapless::Vec::<_, 96>::new();
    for entry in table.iter() {
        if raw.push(entry).is_err() {
            refuse!("too many partitions");
        }
    }
    let mut entries = heapless::Vec::<Entry<'_>, 96>::new();
    for entry in &raw {
        if entries
            .push(Entry {
                kind: entry.raw_type(),
                subtype: entry.raw_subtype(),
                label: entry.label(),
                offset: entry.offset(),
                size: entry.len(),
                flags: entry.flags(),
            })
            .is_err()
        {
            refuse!("too many partitions");
        }
    }
    let index = match settings_index(&entries, capacity) {
        Ok(index) => index,
        Err(_) => refuse!("layout rejected"),
    };
    let entry = raw[index];
    let region = match entry.as_flash_region(&mut flash) {
        Ok(region) => region,
        Err(_) => refuse!("region"),
    };
    let mut store = match Store::new(region) {
        Ok(store) => store,
        Err(error) => refuse!(error_name(error)),
    };
    let _ = writeln!(
        serial,
        "CONFIG READY capacity={} offset={:#x} size={}",
        capacity,
        entry.offset(),
        entry.len()
    );

    let _ = writeln!(serial, "CONFIG WAKE {:?}", wakeup_cause());
    let mut reader = LineReader::new();
    loop {
        rtc.rwdt.feed();
        if let Some(line) = reader.poll(&mut serial) {
            if line == b"ARM STATUS" {
                let start = Instant::now();
                match store.load() {
                    Ok(Some(_)) => {
                        let _ = writeln!(
                            serial,
                            "CONFIG STATUS present=true elapsed_us={}",
                            start.elapsed().as_micros()
                        );
                    }
                    Ok(None) => {
                        let _ = writeln!(
                            serial,
                            "CONFIG STATUS present=false elapsed_us={}",
                            start.elapsed().as_micros()
                        );
                    }
                    Err(error) => {
                        let _ = writeln!(
                            serial,
                            "CONFIG STATUS ERROR: {} elapsed_us={}",
                            error_name(error),
                            start.elapsed().as_micros()
                        );
                    }
                }
            } else if let Some(generation) =
                number(line, b"ARM CHECK ").or_else(|| number(line, b"ARM SLEEP "))
            {
                let Some(expected) = dummy(generation) else {
                    let _ = writeln!(serial, "Rejected command");
                    continue;
                };
                let start = Instant::now();
                match store.load() {
                    Ok(Some(loaded)) if loaded == expected => {
                        if line.starts_with(b"ARM SLEEP ") {
                            // Only after a complete matching load. No save on sleep or wake.
                            let _ = writeln!(serial, "CONFIG SLEEP n={} timer_s=5", generation);
                            delay.delay_millis(20);
                            let mut power = LowPower::new(p.LPWR);
                            power.set_wakeup_deadline(Instant::now() + Duration::from_secs(5));
                            power.sleep_deep(RtcSleepConfig::deep());
                        }
                        let _ = writeln!(
                            serial,
                            "CONFIG CHECK OK n={} elapsed_us={}",
                            generation,
                            start.elapsed().as_micros()
                        );
                    }
                    Ok(Some(_)) => {
                        let _ = writeln!(
                            serial,
                            "CONFIG CHECK MISMATCH n={} elapsed_us={}",
                            generation,
                            start.elapsed().as_micros()
                        );
                    }
                    Ok(None) => {
                        let _ = writeln!(
                            serial,
                            "CONFIG CHECK EMPTY n={} elapsed_us={}",
                            generation,
                            start.elapsed().as_micros()
                        );
                    }
                    Err(error) => {
                        let _ = writeln!(
                            serial,
                            "CONFIG CHECK ERROR: {} n={} elapsed_us={}",
                            error_name(error),
                            generation,
                            start.elapsed().as_micros()
                        );
                    }
                }
            } else if let Some(generation) = number(line, b"ARM SAVE ") {
                let Some(value) = dummy(generation) else {
                    let _ = writeln!(serial, "Rejected command");
                    continue;
                };
                let start = Instant::now();
                match store.save(&value) {
                    Ok(()) => {
                        let _ = writeln!(
                            serial,
                            "CONFIG SAVE OK n={} elapsed_us={}",
                            generation,
                            start.elapsed().as_micros()
                        );
                    }
                    Err(error) => {
                        let _ = writeln!(
                            serial,
                            "CONFIG SAVE ERROR: {} n={} elapsed_us={}",
                            error_name(error),
                            generation,
                            start.elapsed().as_micros()
                        );
                    }
                }
            } else if line == b"ARM RESET" {
                let start = Instant::now();
                match store.reset() {
                    Ok(()) => {
                        let _ = writeln!(
                            serial,
                            "CONFIG RESET OK elapsed_us={}",
                            start.elapsed().as_micros()
                        );
                    }
                    Err(error) => {
                        let _ = writeln!(
                            serial,
                            "CONFIG RESET ERROR: {} elapsed_us={}",
                            error_name(error),
                            start.elapsed().as_micros()
                        );
                    }
                }
            } else {
                let _ = writeln!(serial, "Rejected command");
            }
        }
        delay.delay_millis(1);
    }
}
