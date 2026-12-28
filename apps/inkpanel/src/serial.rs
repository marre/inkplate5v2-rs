// SPDX-License-Identifier: Apache-2.0
//! IP1: a single, exclusive, boot-time provisioning session.
use crate::config::{interval, minute, validate};
use core::fmt::Write;
use embedded_storage::nor_flash::NorFlash;
use heapless::{String, Vec};
use inkplate_config_storage::{Error, Settings, Store, WifiSecurity};

pub type Reply = String<768>;
const INVALID: &str = "INVALID";

#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub enum Exit {
    Continue,
    Normal,
    Update,
}

pub struct Session {
    line: Vec<u8, 768>,
    discard: bool,
    active: bool,
    started: u64,
    idle: u64,
    partial: u64,
    exit: Exit,
}

impl Session {
    pub fn new(now_ms: u64) -> Self {
        Self {
            line: Vec::new(),
            discard: false,
            active: false,
            started: now_ms,
            idle: now_ms,
            partial: now_ms,
            exit: Exit::Continue,
        }
    }

    /// Check even when no bytes arrive. A partial line cannot extend entry.
    pub fn poll(&mut self, now: u64) -> Exit {
        if self.exit == Exit::Continue
            && (now.saturating_sub(self.started) >= 300_000
                || now.saturating_sub(self.idle) >= if self.active { 120_000 } else { 10_000 })
        {
            self.exit = Exit::Normal;
            self.clear();
        }
        if !self.line.is_empty() && now.saturating_sub(self.partial) >= 2000 {
            self.clear();
            self.discard = true;
        }
        self.exit
    }

    fn clear(&mut self) {
        self.line.as_mut_slice().fill(0);
        self.line.clear();
    }

    pub fn byte<F: NorFlash>(&mut self, now: u64, b: u8, store: &mut Store<F>) -> Option<Reply> {
        if self.poll(now) != Exit::Continue {
            return None;
        }
        if b != b'\n' {
            if self.line.is_empty() {
                self.partial = now;
            }
            if !self.discard && self.line.push(b).is_err() {
                self.discard = true;
            }
            return None;
        }
        let mut reply = Reply::new();
        let result = if self.discard {
            Err("FRAME")
        } else if let Ok(line) = core::str::from_utf8(&self.line) {
            command(line, store, &mut self.active, &mut self.exit, &mut reply)
        } else {
            Err("FRAME")
        };
        self.clear();
        self.discard = false;
        if let Err(code) = result {
            reply.clear();
            let _ = writeln!(reply, "IP1\tERR\t{code}");
        } else {
            self.idle = now;
        }
        Some(reply)
    }
}

fn storage(err: Error) -> &'static str {
    match err {
        Error::NewerRevision => "FUTURE",
        Error::InvalidRecord => "RECORD",
        _ => "FLASH",
    }
}

fn command<F: NorFlash>(
    line: &str,
    store: &mut Store<F>,
    active: &mut bool,
    exit: &mut Exit,
    out: &mut Reply,
) -> Result<(), &'static str> {
    let Some(cmd) = line.strip_prefix("IP1\t") else {
        return Err("VERSION");
    };
    if cmd == "ENTER" {
        *active = true;
        return writeln!(
            out,
            "IP1\tOK\tInkpanel\t{}\tREAD,SAVE,UPDATE,RESET,EXIT",
            env!("CARGO_PKG_VERSION")
        )
        .map_err(|_| "FRAME");
    }
    if !*active {
        return Err("LOCKED");
    }
    match cmd {
        "READ" => {
            let Some(s) = store.load_supported().map_err(storage)? else {
                return out.push_str("IP1\tEMPTY\n").map_err(|_| "FRAME");
            };
            for field in [&s.ssid, &s.origin, &s.device_id] {
                if field.chars().any(char::is_control) {
                    return Err("RECORD");
                }
            }
            let multiple = !s.wake_times.is_empty();
            if multiple
                && (s.periodic || crate::schedule::WakeTimes::parse(&s.wake_times).is_none())
            {
                return Err("RECORD");
            }
            write!(
                out,
                "IP1\tDATA\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                s.ssid,
                s.security as u8,
                s.origin,
                s.device_id,
                s.enabled as u8,
                if multiple { 2 } else { s.periodic as u8 },
                minute(&s).map_err(|_| "RECORD")?,
                interval(&s).map_err(|_| "RECORD")?
            )
            .map_err(|_| "FRAME")?;
            if multiple {
                write!(out, "\t{}", s.wake_times).map_err(|_| "FRAME")?;
            }
            out.push('\n').map_err(|_| "FRAME")?;
            return Ok(());
        }
        "RESET\tERASE" => {
            if let Err(error) = store.load_supported()
                && error != Error::InvalidRecord
            {
                return Err(storage(error));
            }
            store.reset().map_err(storage)?;
        }
        "UPDATE" => {
            let s = store.load_supported().map_err(storage)?.ok_or(INVALID)?;
            validate(&s).map_err(|_| INVALID)?;
            *exit = Exit::Update;
        }
        "EXIT" => *exit = Exit::Normal,
        _ => {
            let Some(fields) = cmd.strip_prefix("SAVE\t") else {
                return Err("COMMAND");
            };
            let previous = store.load_supported().map_err(storage)?.unwrap_or_default();
            let s = edit(fields, previous)?;
            store.save(&s).map_err(storage)?;
        }
    }
    out.push_str("IP1\tOK\n").map_err(|_| "FRAME")
}

fn edit(fields: &str, mut s: Settings) -> Result<Settings, &'static str> {
    let mut parts = fields.split('\t');
    let mut next = || parts.next().ok_or(INVALID);
    s.ssid = next()?.try_into().map_err(|_| INVALID)?;
    s.security = match next()? {
        "0" => WifiSecurity::Auto,
        "1" => WifiSecurity::Wpa2,
        "2" => WifiSecurity::Wpa3,
        _ => return Err(INVALID),
    };
    s.origin = next()?.try_into().map_err(|_| INVALID)?;
    s.device_id = next()?.try_into().map_err(|_| INVALID)?;
    let boolean = |v: &str| match v {
        "1" => Ok(true),
        "0" => Ok(false),
        _ => Err(INVALID),
    };
    s.enabled = boolean(next()?)?;
    let mode = next()?;
    s.periodic = match mode {
        "2" => false,
        _ => boolean(mode)?,
    };
    s.minute_plus_one = next()?
        .parse::<u32>()
        .map_err(|_| INVALID)?
        .checked_add(1)
        .ok_or(INVALID)?;
    s.interval_minutes = next()?.parse().map_err(|_| INVALID)?;
    if s.interval_minutes == 0 {
        return Err(INVALID);
    }
    s.wake_times.clear();
    if mode == "2" {
        s.wake_times.push_str(next()?).map_err(|_| INVALID)?;
        if s.wake_times.is_empty() {
            return Err(INVALID);
        }
    }
    match (next()?, next()?) {
        ("keep", "") => (),
        ("clear", "") => s.password.clear(),
        ("replace", v) if !v.is_empty() => s.password = v.try_into().map_err(|_| INVALID)?,
        _ => return Err(INVALID),
    }
    if parts.next().is_some() {
        return Err(INVALID);
    }
    validate(&s).map_err(|_| INVALID)?;
    Ok(s)
}
