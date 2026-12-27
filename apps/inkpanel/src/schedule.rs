// SPDX-License-Identifier: Apache-2.0

#[derive(Clone, Copy)]
pub enum Schedule {
    Stockholm { minute: u16 },
    Periodic { minutes: u16 },
}

impl Default for Schedule {
    fn default() -> Self {
        Self::Stockholm { minute: 360 }
    }
}

// UTC days since 1970. EU transitions occur at 01:00 UTC on the last
// Sunday of March and October. Restrict the calendar to 2000..=2099.
fn local_minute(utc: u64) -> (u64, u64) {
    let mut jan = 10957;
    let mut year = 2000;
    loop {
        let leap = u64::from(year % 4 == 0);
        if utc / 1440 < jan + 365 + leap {
            let transition = |ordinal| {
                let last = jan + ordinal + leap;
                (last - (last + 4) % 7) * 1440 + 60
            };
            let summer = (transition(89)..transition(303)).contains(&utc);
            let local = utc + if summer { 120 } else { 60 };
            return (local / 1440, local % 1440);
        }
        jan += 365 + leap;
        year += 1;
    }
}

impl Schedule {
    /// Seconds until timer wake. Failures are consecutive network errors only.
    pub fn delay(self, unix: Option<u64>, failures: u8) -> Option<u32> {
        let normal = match self {
            Self::Periodic {
                minutes: minutes @ 1..=1440,
            } => u32::from(minutes) * 60,
            Self::Stockholm { minute } if minute < 1440 => {
                let Some(now) = unix.filter(|s| (946684800..4102444800).contains(s)) else {
                    return Some(3600);
                };
                let (day, time) = local_minute(now / 60);
                let target = u64::from(minute);
                // During the repeated hour the first occurrence has already
                // passed if an earlier minute today reached the target.
                let passed = time >= target
                    || (0..=60).any(|back| {
                        let (d, m) = local_minute(now / 60 - back);
                        d == day && m >= target
                    });
                let next = day + u64::from(passed);
                let minutes = (1..=1500).find(|delta| {
                    let (d, m) = local_minute(now / 60 + delta);
                    d == next && m >= target
                })?;
                (minutes * 60 - now % 60) as u32
            }
            _ => return None,
        };
        Some(match failures {
            0 => normal,
            1 => 300,
            2 => 900,
            3 => 3600,
            _ => normal.max(3600),
        })
    }
}
