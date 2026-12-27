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
