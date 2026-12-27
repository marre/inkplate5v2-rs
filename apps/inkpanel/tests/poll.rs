// SPDX-License-Identifier: Apache-2.0
use inkpanel::{schedule::Schedule, *};

const LEN: (&str, &[u8]) = ("Content-Length", b"460800");
const TAG: (&str, &[u8]) = ("ETag", b"W/\"old\"");
const NEW: (&str, &[u8]) = ("etag", b"\"new\"");

fn frame() -> Box<[u8; FRAME]> {
    vec![0; FRAME].into_boxed_slice().try_into().unwrap()
}

fn download<'a, 'b>(
    poll: Poll<'a>,
    frame: &'b mut [u8; FRAME],
    fields: &[(&str, &[u8])],
    value: u8,
) -> Option<Refresh<'a, 'b>> {
    let mut body = poll.response(200, fields, frame).unwrap();
    for _ in 0..720 {
        body.push(&[value; 640]).unwrap();
    }
    body.finish().unwrap()
}

fn seed() -> Record {
    let mut state = empty_record();
    download(Poll::new(&mut state, b"url"), &mut frame(), &[LEN, TAG], 3)
        .unwrap()
        .run(
            |_| Ok::<_, ()>(()),
            |image| {
                assert!(image.iter().all(|b| *b == 3));
                Ok(())
            },
        )
        .unwrap();
    state
}

#[test]
fn conditional_and_hash_fallback() {
    let mut state = seed();
    let mut image = frame();
    let poll = Poll::new(&mut state, b"url");
    assert_eq!(poll.if_none_match(), Some(TAG.1));
    assert!(
        poll.response(304, &[TAG], &mut image)
            .unwrap()
            .finish()
            .unwrap()
            .is_none()
    );
    assert!(
        Poll::new(&mut state, b"url")
            .response(304, &[NEW], &mut image)
            .is_err()
    );
    for fields in [&[LEN, NEW][..], &[LEN]] {
        assert!(download(Poll::new(&mut state, b"url"), &mut image, fields, 3).is_none());
        assert_eq!(
            Poll::new(&mut state, b"url").if_none_match(),
            fields.get(1).map(|p| p.1)
        );
    }
    assert!(
        Poll::new(&mut state, b"url")
            .response(304, &[], &mut image)
            .is_err()
    );
}

#[test]
fn cold_changed_and_corrupt_force_refresh() {
    let good = seed();
    let mut bad = good;
    bad[68] = 255;
    for (mut state, url) in [(empty_record(), b"url"), (good, b"new"), (bad, b"url")] {
        assert!(Poll::new(&mut state, url).if_none_match().is_none());
        assert!(download(Poll::new(&mut state, url), &mut frame(), &[LEN, TAG], 3).is_some());
    }
}

#[test]
fn reject_status_framing_and_bad_tags() {
    let mut state = seed();
    let before = state;
    let mut long = [b'x'; 129];
    long[0] = b'"';
    long[128] = b'"';
    for fields in [
        &[][..],
        &[LEN, LEN],
        &[("content-length", b"460801")],
        &[LEN, ("Transfer-Encoding", b"chunked")],
        &[LEN, ("content-encoding", b"gzip")],
        &[LEN, TAG, NEW],
        &[LEN, ("etag", b"unquoted")],
        &[LEN, ("etag", b"\"a\rb\"")],
        &[LEN, ("etag", &long)],
    ] {
        assert!(
            Poll::new(&mut state, b"url")
                .response(200, fields, &mut frame())
                .is_err()
        );
    }
    assert!(
        Poll::new(&mut state, b"url")
            .response(206, &[LEN], &mut frame())
            .is_err()
    );
    let mut image = frame();
    for status in [200, 304] {
        let mut body = Poll::new(&mut state, b"url")
            .response(status, &[LEN], &mut image)
            .unwrap();
        if status == 200 {
            body.push(&vec![1; FRAME]).unwrap();
        }
        assert_eq!(body.push(&[1]), Err(Error::Length));
        assert!(body.finish().is_err());
    }
    let mut body = Poll::new(&mut state, b"url")
        .response(200, &[LEN, NEW], &mut image)
        .unwrap();
    body.push(&vec![1; FRAME - 1]).unwrap();
    assert!(body.finish().is_err());
    assert_eq!(state, before);
}

#[test]
fn redirect_discards_both_validators() {
    let mut state = seed();
    assert!(Poll::new(&mut state, b"url").redirect(301, "http").is_err());
    let poll = Poll::new(&mut state, b"url")
        .redirect(302, "https")
        .unwrap();
    assert!(poll.if_none_match().is_none());
    assert!(poll.redirect(307, "https").is_err());
    let poll = Poll::new(&mut state, b"url")
        .redirect(308, "https")
        .unwrap();
    assert!(download(poll, &mut frame(), &[LEN, NEW], 3).is_none());
    assert!(Poll::new(&mut state, b"url").if_none_match().is_none());
}

#[test]
fn interrupted_and_failed_refresh() {
    let mut state = seed();
    let before = state;
    let mut image = frame();
    {
        let mut body = Poll::new(&mut state, b"url")
            .response(200, &[LEN, NEW], &mut image)
            .unwrap();
        body.push(&[1; 640]).unwrap();
        // transport timeout, no finish
    }
    assert_eq!(state, before);
    let mut rtc = before;
    let pending = download(Poll::new(&mut state, b"url"), &mut image, &[LEN, NEW], 4).unwrap();
    assert_eq!(
        pending.run(
            |r| {
                rtc = *r;
                Ok(())
            },
            |_| Err("shutdown")
        ),
        Err("shutdown")
    );
    assert_eq!(rtc, empty_record());
    assert_eq!(state, rtc);
    let pending = download(Poll::new(&mut state, b"url"), &mut image, &[LEN, NEW], 4).unwrap();
    assert_eq!(pending.run(|_| Err("write"), |_| panic!()), Err("write"));
}

#[test]
fn stockholm_and_backoff() {
    let daily = Schedule::default();
    assert_eq!(daily.delay(Some(1774674000), 0), Some(23 * 3600));
    assert_eq!(daily.delay(Some(1792814400), 0), Some(25 * 3600));
    let early = Schedule::Stockholm { minute: 150 };
    assert_eq!(early.delay(Some(1774745400), 0), Some(600));
    assert_eq!(early.delay(Some(1792890600), 0), Some(24 * 3600 + 1200));
    assert_eq!(daily.delay(None, 0), Some(3600));
    assert_eq!(Schedule::Periodic { minutes: 0 }.delay(None, 0), None);
    let periodic = Schedule::Periodic { minutes: 10 };
    assert_eq!(
        [0, 1, 2, 3, 4, 255].map(|n| periodic.delay(None, n).unwrap()),
        [600, 300, 900, 3600, 3600, 3600]
    );
}

#[test]
fn decimal_length_and_fragment_boundaries() {
    let mut image = frame();
    let mut state = empty_record();
    for invalid in [
        "+460800",
        "460800,460800",
        "460800 ",
        "-460800",
        "18446744073710012416",
        "",
    ] {
        assert!(matches!(
            Poll::new(&mut state, b"url").response(
                200,
                &[("Content-Length", invalid.as_bytes())],
                &mut image
            ),
            Err(Error::Length)
        ));
    }
    let mut body = Poll::new(&mut state, b"url")
        .response(
            200,
            &[
                ("CONTENT-length", b"00460800"),
                ("Content-Encoding", b"IDENTITY"),
            ],
            &mut image,
        )
        .unwrap();
    body.push(&[0x0f]).unwrap();
    body.push(&vec![0xab; FRAME - 2]).unwrap();
    body.push(&[0x11]).unwrap();
    body.finish()
        .unwrap()
        .unwrap()
        .run(
            |_| Ok::<_, ()>(()),
            |f| {
                assert_eq!(&f[..2], &[0x0f, 0xab]);
                assert_eq!(&f[FRAME - 2..], &[0xab, 0x11]);
                Ok(())
            },
        )
        .unwrap();
}

#[test]
fn weak_comparison_and_opaque_tag_limits() {
    let mut state = seed();
    let mut image = frame();
    assert!(
        Poll::new(&mut state, b"url")
            .response(304, &[("eTAG", b"\"old\"")], &mut image)
            .unwrap()
            .finish()
            .unwrap()
            .is_none()
    );
    let mut max = [0xff; 128];
    max[0] = b'"';
    max[127] = b'"';
    for tag in [b"\"\"".as_slice(), &max, b"W/\"abc\\def\""] {
        assert!(
            download(
                Poll::new(&mut state, b"url"),
                &mut image,
                &[LEN, ("ETag", tag)],
                3
            )
            .is_none()
        );
        assert_eq!(Poll::new(&mut state, b"url").if_none_match(), Some(tag));
    }
    for tag in [
        "w/\"a\"",
        "W/W/\"x\"",
        "\"a b\"",
        "\"a\x7f\"",
        "\"x\",\"y\"",
    ] {
        assert!(matches!(
            Poll::new(&mut state, b"url").response(
                200,
                &[LEN, ("etag", tag.as_bytes())],
                &mut image
            ),
            Err(Error::Header)
        ));
    }
}

#[test]
fn redirected_304_never_reuses_original_identity() {
    let mut state = seed();
    for status in [301, 302, 303, 307, 308] {
        assert!(matches!(
            Poll::new(&mut state, b"url")
                .redirect(status, "https")
                .unwrap()
                .response(304, &[TAG], &mut frame()),
            Err(Error::Status)
        ));
    }
    assert!(
        Poll::new(&mut state, b"url")
            .redirect(305, "https")
            .is_err()
    );
    assert_eq!(Poll::new(&mut state, b"url").if_none_match(), Some(TAG.1));
}

#[test]
fn torn_commit_cannot_authorize_conditional_request() {
    use std::cell::Cell;
    let mut state = seed();
    let mut retained = state;
    let phase = Cell::new(0);
    let mut image = frame();
    let change = download(Poll::new(&mut state, b"url"), &mut image, &[LEN, NEW], 9).unwrap();
    let result = change.run(
        |r| {
            if phase.get() == 0 {
                assert_eq!(r, &empty_record());
                retained = *r;
                phase.set(1);
                Ok(())
            } else {
                assert_eq!(phase.get(), 2);
                retained[..100].copy_from_slice(&r[..100]);
                Err("interrupted")
            }
        },
        |_| {
            assert_eq!(phase.get(), 1);
            phase.set(2);
            Ok(())
        },
    );
    assert_eq!(result, Err("interrupted"));
    assert_eq!(state, empty_record());
    assert!(Poll::new(&mut retained, b"url").if_none_match().is_none());
    let original = seed();
    for i in 0..original.len() {
        let mut damaged = original;
        damaged[i] ^= 1;
        assert!(Poll::new(&mut damaged, b"url").if_none_match().is_none());
    }
}

#[test]
fn stockholm_gap_fold_and_second_boundaries() {
    let early = Schedule::Stockholm { minute: 150 };
    // March 29 and October 25, 2026. A missed 02:30 runs at 03:00.
    assert_eq!(early.delay(Some(1774745999), 0), Some(1));
    assert_eq!(early.delay(Some(1774746000), 0), Some(23 * 3600 + 1800));
    // First 02:30 only, even when the clock rolls back to 02:00.
    assert_eq!(early.delay(Some(1792888199), 0), Some(1));
    assert_eq!(early.delay(Some(1792888200), 0), Some(25 * 3600));
    assert_eq!(early.delay(Some(1792890000), 0), Some(24 * 3600 + 1800));
    assert_eq!(Schedule::Stockholm { minute: 1440 }.delay(None, 0), None);
}
