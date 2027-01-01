// SPDX-License-Identifier: Apache-2.0
use inkpanel::{http::Transport, *};

#[test]
fn staged_transport_hashes_decoded_frame_only() {
    let mut record = empty_record();
    let mut scratch = [0; 4096];
    let mut stage = [0; 8];
    let frame: Box<[u8; FRAME]> = vec![0x46; FRAME].into_boxed_slice().try_into().unwrap();
    for (tag, bytes) in [("one", b"abc".as_slice()), ("two", b"defgh".as_slice())] {
        let mut transport = Transport::new(
            Poll::new(&mut record, b"source"),
            StagedSink::new(&mut stage),
            &mut scratch,
        );
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nETag: \"{}\"\r\n\r\n",
            bytes.len(),
            tag
        );
        for b in head.bytes().chain(bytes.iter().copied()) {
            assert!(transport.push(&[b]).unwrap().is_none());
        }
        let Received::Image(pending, staged) = transport.finish().unwrap() else {
            panic!()
        };
        assert_eq!(staged, bytes);
        let result = pending.complete(&frame);
        if tag == "one" {
            result
                .unwrap()
                .run(|_| Ok::<_, ()>(()), |_| Ok(()))
                .unwrap();
        } else {
            assert!(result.is_none());
        }
    }
    assert_eq!(
        Poll::new(&mut record, b"source").if_none_match(),
        Some(b"\"two\"".as_slice())
    );
}

#[test]
fn staged_transport_rejects_bad_lengths_and_dropped_decode() {
    let mut record = empty_record();
    let before = record;
    let mut scratch = [0; 4096];
    let mut stage = [0; 4];
    for data in [
        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n".as_slice(),
        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nab",
        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabcd",
        b"HTTP/1.1 200 OK\r\nContent-Length: 18446744073709551616\r\n\r\n",
    ] {
        let mut transport = Transport::new(
            Poll::new(&mut record, b"source"),
            StagedSink::new(&mut stage),
            &mut scratch,
        );
        if transport.push(data).is_err() {
            assert!(transport.push(b"").is_err());
        }
        assert!(transport.finish().is_err());
        assert_eq!(record, before);
    }
    let mut transport = Transport::new(
        Poll::new(&mut record, b"source"),
        StagedSink::new(&mut stage),
        &mut scratch,
    );
    transport
        .push(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nETag: \"new\"\r\n\r\nabc")
        .unwrap();
    let Received::Image(_pending, _) = transport.finish().unwrap() else {
        panic!()
    };
    // Decode failed; release the pending token without completing a frame.
    drop(_pending);
    assert_eq!(record, before);
}

struct Reject;
impl ImageSink for Reject {
    type Output = ();
    fn check_length(&self, _: usize) -> Result<(), Error> {
        Ok(())
    }
    fn push(&mut self, _: &[u8]) -> Result<(), Error> {
        Err(Error::Image)
    }
    fn finish(self) -> Result<(), Error> {
        panic!("failed sink must never finish")
    }
}

#[test]
fn decoder_error_is_sticky() {
    let mut record = empty_record();
    let mut body = Poll::new(&mut record, b"source")
        .begin(200, &[("Content-Length", b"2")], Reject)
        .unwrap();
    assert_eq!(body.push(b"x"), Err(Error::Image));
    assert_eq!(body.push(b"y"), Err(Error::Length));
    assert!(body.finish().is_err());
    assert_eq!(record, empty_record());
}
