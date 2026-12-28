// SPDX-License-Identifier: Apache-2.0
use inkpanel::{config::*, schedule::Schedule};
use inkplate_config_storage::{Settings, WifiSecurity};

fn example() -> Settings {
    Settings {
        origin: "https://images.example.org/latest.bin".try_into().unwrap(),
        ssid: "home".try_into().unwrap(),
        ..Settings::default()
    }
}

#[test]
fn legacy_defaults_are_disabled_and_daily() {
    let mut s = example();
    assert!(!s.enabled);
    assert!(matches!(
        validate(&s),
        Ok(Schedule::Stockholm { minute: 360 })
    ));
    let old = identity(&s);
    s.enabled = true;
    assert_ne!(old, identity(&s));
    s.minute_plus_one = 1;
    assert!(matches!(
        validate(&s),
        Ok(Schedule::Stockholm { minute: 0 })
    ));
    s.periodic = true;
    assert!(matches!(
        validate(&s),
        Ok(Schedule::Periodic { minutes: 60 })
    ));
    s.minute_plus_one = 1441;
    assert_eq!(minute(&s), Err(Invalid::Schedule));
    assert!(validate(&s).is_err());
    s.interval_minutes = u32::MAX;
    assert_eq!(interval(&s), Err(Invalid::Schedule));
}

#[test]
fn reject_ambiguous_urls_and_invalid_credentials() {
    for url in [
        "http://x/y",
        "https://u@x/y",
        "https://x:0/y",
        "https://x:65536/y",
        "https://x/y#z",
        "https://x/\r\n",
        "https://x/x y",
        "https://x/%A",
        "https://-x/a",
        "https://x..y/a",
        "https://x\\y/a",
    ] {
        assert_eq!(Url::parse(url), Err(Invalid::Url));
    }
    assert_eq!(
        Url::parse("https://a.example:8443/x%20y?id=1").unwrap(),
        Url {
            host: "a.example",
            port: 8443,
            path: "/x%20y?id=1"
        }
    );
    let mut s = example();
    s.security = WifiSecurity::Wpa2;
    assert!(matches!(validate(&s), Err(Invalid::Password)));
    s.password = "12345678".try_into().unwrap();
    assert!(validate(&s).is_ok());
    s.ssid = "ö".repeat(17).as_str().try_into().unwrap();
    assert!(matches!(validate(&s), Err(Invalid::Ssid)));
}

#[test]
fn unsupported_security_is_never_downgraded() {
    let mut s = example();
    s.security = WifiSecurity::Wpa3;
    s.password = "test-only".try_into().unwrap();
    assert!(matches!(validate(&s), Err(Invalid::Password)));
}

#[test]
fn stockholm_multiple_wakes() {
    let mut s = example();
    let old = identity(&s);
    s.wake_times = "05:05,06:05,07:05,08:05,09:05,10:05,15:05,16:05,17:05,18:05,19:05,20:05"
        .try_into()
        .unwrap();
    let schedule = validate(&s).unwrap();
    assert_ne!(old, identity(&s));
    // 2026-12-28 at 05:05 Stockholm.
    let mut now = 1798430700;
    for hours in [1, 1, 1, 1, 1, 5, 1, 1, 1, 1, 1, 9] {
        assert_eq!(schedule.delay(Some(now - 1), 0), Some(1));
        assert_eq!(schedule.delay(Some(now), 0), Some(hours * 3600));
        now += u64::from(hours) * 3600;
    }
    // Local 20:05 on the nights before the March and October clock changes.
    assert_eq!(schedule.delay(Some(1774724700), 0), Some(8 * 3600));
    assert_eq!(schedule.delay(Some(1792865100), 0), Some(10 * 3600));
    s.periodic = true;
    assert!(validate(&s).is_err());
    s.periodic = false;
    s.wake_times = "02:15,02:45,04:00".try_into().unwrap();
    let dst = validate(&s).unwrap();
    assert_eq!(dst.delay(Some(1774745999), 0), Some(1));
    assert_eq!(dst.delay(Some(1774746000), 0), Some(3600));
    assert_eq!(dst.delay(Some(1792890000), 0), Some(7200));
}
