// SPDX-License-Identifier: Apache-2.0
use inkpanel::{config::Url, http::*, *};

#[test]
fn fragmented_native_http() {
    let mut record = empty_record();
    let poll = Poll::new(&mut record, b"source");
    let url = Url::parse("https://images.example:8443/native?x=1").unwrap();
    assert_eq!(request(&url,&poll).unwrap().as_slice(),b"GET /native?x=1 HTTP/1.1\r\nHost: images.example:8443\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n");
    let mut f: Box<[u8; FRAME]> = vec![0; FRAME].into_boxed_slice().try_into().unwrap();
    let mut scratch = [0; 4096];
    let mut r = Response::new(poll, &mut f, &mut scratch);
    for b in b"HTTP/1.1 200 OK\r\nContent-Length: 460800\r\nETag: \"x\"\r\n\r\nabc" {
        assert!(r.push(&[*b]).unwrap().is_none());
    }
    r.push(&vec![1; FRAME - 3]).unwrap();
    let Outcome::Image(Some(change)) = r.finish().unwrap() else {
        panic!()
    };
    change
        .run(
            |_| Ok::<_, ()>(()),
            |f| {
                assert_eq!(&f[..3], b"abc");
                Ok(())
            },
        )
        .unwrap();
    let poll = Poll::new(&mut record, b"source");
    assert!(
        request(&url, &poll)
            .unwrap()
            .ends_with(b"If-None-Match: \"x\"\r\n\r\n")
    );
    let mut r = Response::new(poll, &mut f, &mut scratch);
    let Some(Outcome::Redirect(_, next, _)) = r
        .push(b"HTTP/1.1 302 Found\r\nLocation: https://b/path\r\n\r\n")
        .unwrap()
    else {
        panic!()
    };
    assert!(next.if_none_match().is_none());
}

#[test]
fn bad_responses_leave_state_empty() {
    let mut record = empty_record();
    let mut f: Box<[u8; FRAME]> = vec![0; FRAME].into_boxed_slice().try_into().unwrap();
    for head in [
        "HTTP/1.1 200 OK\nContent-Length: 460800\n\n",
        "HTTP/1.1 302 Found\r\nLocation: http://x/y\r\n\r\n",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 460800\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 460800\r\n\r\nshort",
        &"a".repeat(4097),
    ] {
        let mut scratch = [0; 4096];
        let mut r = Response::new(Poll::new(&mut record, b"src"), &mut f, &mut scratch);
        assert!(r.push(head.as_bytes()).is_err() || r.finish().is_err());
        assert_eq!(record, empty_record());
    }
}
