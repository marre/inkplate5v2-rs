// SPDX-License-Identifier: Apache-2.0
use crate::schedule::Schedule;
use inkplate_config_storage::{Settings, WifiSecurity};
use sha2::{Digest, Sha256};

#[derive(Debug, PartialEq, Eq)]
pub enum Invalid {
    Ssid,
    Password,
    Url,
    DeviceId,
    Schedule,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Url<'a> {
    pub host: &'a str,
    pub port: u16,
    pub path: &'a str,
}

impl<'a> Url<'a> {
    /// DNS authority and an absolute HTTP request target, including query.
    pub fn parse(input: &'a str) -> Result<Self, Invalid> {
        let rest = input.strip_prefix("https://").ok_or(Invalid::Url)?;
        let split = rest.find('/').ok_or(Invalid::Url)?;
        let (authority, path) = rest.split_at(split);
        let (host, port) = match authority.split_once(':') {
            Some((h, p)) if p.bytes().all(|b| b.is_ascii_digit()) => {
                (h, p.parse::<u16>().map_err(|_| Invalid::Url)?)
            }
            Some(_) => return Err(Invalid::Url),
            None => (authority, 443),
        };
        if input.len() > 160
            || port == 0
            || !host.bytes().any(|b| b.is_ascii_alphabetic())
            || host.split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return Err(Invalid::Url);
        }
        let mut bytes = path.bytes();
        while let Some(b) = bytes.next() {
            if b == b'%' {
                for _ in 0..2 {
                    if !bytes.next().is_some_and(|c| c.is_ascii_hexdigit()) {
                        return Err(Invalid::Url);
                    }
                }
            } else if !b.is_ascii_alphanumeric() && !b"-._~!$&'()*+,;=:@/?".contains(&b) {
                return Err(Invalid::Url);
            }
        }
        Ok(Self { host, port, path })
    }
}

pub fn minute(s: &Settings) -> Result<u16, Invalid> {
    match s.minute_plus_one {
        0 => Ok(360),
        1..=1440 => Ok((s.minute_plus_one - 1) as u16),
        _ => Err(Invalid::Schedule),
    }
}

pub fn interval(s: &Settings) -> Result<u16, Invalid> {
    match s.interval_minutes {
        0 => Ok(60),
        1..=1440 => Ok(s.interval_minutes as u16),
        _ => Err(Invalid::Schedule),
    }
}

/// Validate both schedule fields even when one is inactive.
pub fn validate(s: &Settings) -> Result<Schedule, Invalid> {
    if s.security == WifiSecurity::Wpa3 {
        return Err(Invalid::Password);
    }
    let minute = minute(s)?;
    let minutes = interval(s)?;
    if s.ssid.is_empty() || s.ssid.len() > 32 || s.ssid.chars().any(char::is_control) {
        return Err(Invalid::Ssid);
    }
    if !(s.password.is_empty() && s.security == WifiSecurity::Auto
        || (8..=63).contains(&s.password.len())
            && s.password.bytes().all(|b| (32..=126).contains(&b)))
    {
        return Err(Invalid::Password);
    }
    if s.device_id.len() > 64 || s.device_id.chars().any(char::is_control) {
        return Err(Invalid::DeviceId);
    }
    Url::parse(&s.origin)?;
    Ok(if !s.wake_times.is_empty() {
        if s.periodic {
            return Err(Invalid::Schedule);
        }
        Schedule::Times(crate::schedule::WakeTimes::parse(&s.wake_times).ok_or(Invalid::Schedule)?)
    } else if s.periodic {
        Schedule::Periodic { minutes }
    } else {
        Schedule::Stockholm { minute }
    })
}

/// Bind the retained record to the full settings without storing plaintext.
pub fn identity(s: &Settings) -> [u8; 32] {
    let mut hash = Sha256::new();
    for field in [&s.origin, &s.ssid, &s.password, &s.device_id] {
        hash.update([field.len() as u8]);
        hash.update(field.as_bytes());
    }
    hash.update([s.security as u8, s.enabled as u8, s.periodic as u8]);
    hash.update(s.minute_plus_one.to_le_bytes());
    hash.update(s.interval_minutes.to_le_bytes());
    hash.update(s.wake_times.as_bytes());
    hash.finalize().into()
}
