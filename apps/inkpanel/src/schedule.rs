// SPDX-License-Identifier: Apache-2.0

#[derive(Clone, Copy)]
pub enum Schedule {
    Stockholm { minute: u16 },
    Periodic { minutes: u16 },
    Times(WakeTimes),
}

/// Sorted local minutes. Unused slots contain the end-of-day sentinel.
#[derive(Clone, Copy)]
pub struct WakeTimes([u16; 12]);

impl WakeTimes {
    pub fn parse(list: &str) -> Option<Self> {
        let mut times = [1440; 12];
        let mut previous = None;
        for (i, entry) in list.split(',').enumerate() {
            let (h, m) = entry.split_once(':')?;
            if h.len() != 2
                || m.len() != 2
                || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit())
            {
                return None;
            }
            let h = h.parse::<u16>().ok()?;
            let m = m.parse::<u16>().ok()?;
            let time = h * 60 + m;
            if h >= 24 || m >= 60 || previous.is_some_and(|v| time <= v) {
                return None;
            }
            *times.get_mut(i)? = time;
            previous = Some(time);
        }
        Some(Self(times))
    }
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
            Self::Stockholm { minute } if minute >= 1440 => return None,
            Self::Stockholm { .. } | Self::Times(_) => {
                let Some(now) = unix.filter(|s| (946684800..4102444800).contains(s)) else {
                    return Some(3600);
                };
                let (day, time) = local_minute(now / 60);
                // During the autumn fold, skip every minute already reached
                // in the first occurrence of the repeated hour.
                let mut reached = time;
                for back in 1..=60 {
                    let (d, m) = local_minute(now / 60 - back);
                    if d == day {
                        reached = reached.max(m);
                    }
                }
                let targets: &[u16] = match &self {
                    Self::Stockholm { minute } => core::slice::from_ref(minute),
                    Self::Times(times) => &times.0,
                    _ => return None,
                };
                let (next, target) = match targets
                    .iter()
                    .copied()
                    .find(|&m| m < 1440 && u64::from(m) > reached)
                {
                    Some(m) => (day, u64::from(m)),
                    None => (day + 1, u64::from(targets[0])),
                };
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
