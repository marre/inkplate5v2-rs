// SPDX-License-Identifier: Apache-2.0
#![cfg(feature = "encoded-demo")]

#[path = "../examples/demo/pattern.rs"]
mod pattern;

use embedded_graphics_core::{draw_target::DrawTarget, pixelcolor::Gray4};
use inkplate5v2::{
    FRAME_BYTES, Framebuffer, HEIGHT, WIDTH,
    encoded::{
        ENCODED_BYTES, EncodedFrame, EncodedFramebuffer, Traversal, encode, encode_rows,
        encode_traversal,
    },
};

#[test]
fn build_time_and_direct_drawing_match_reference() {
    let mut gray = vec![0; FRAME_BYTES];
    let mut fb = Framebuffer::new(&mut gray).unwrap();
    pattern::draw(&mut fb, false);
    let mut expected = vec![0; ENCODED_BYTES];
    assert!(encode(fb.as_frame(), &mut expected));
    assert_eq!(
        expected.as_slice(),
        include_bytes!(concat!(env!("OUT_DIR"), "/test-image.bin")).as_slice()
    );
    let mut actual = vec![0xff; ENCODED_BYTES];
    {
        let mut target = EncodedFramebuffer::new(&mut actual).unwrap();
        target.clear(Gray4::new(15)).unwrap();
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                target.set_pixel(x, y, Gray4::new(pattern::shade(x, y)));
            }
        }
        target.set_pixel(WIDTH, 0, Gray4::new(0));
        target.set_pixel(0, HEIGHT, Gray4::new(0));
    }
    assert_eq!(actual, expected);
    assert!(EncodedFrame::checked_against(&actual, fb.as_frame()).is_some());
    assert!(EncodedFrame::checked_against(&actual[1..], fb.as_frame()).is_none());
    for index in [0, 320, ENCODED_BYTES - 1] {
        actual[index] ^= 1;
        assert!(EncodedFrame::checked_against(&actual, fb.as_frame()).is_none());
        actual[index] ^= 1;
    }
}

#[test]
fn traversal_and_streaming_preserve_encoded_bytes() {
    let mut gray = vec![0; FRAME_BYTES];
    let mut fb = Framebuffer::new(&mut gray).unwrap();
    let mut expected = vec![0; ENCODED_BYTES];
    let mut actual = vec![0; ENCODED_BYTES];
    for inverted in [false, true] {
        pattern::draw(&mut fb, inverted);
        assert!(encode(fb.as_frame(), &mut expected));
        for mode in [
            Traversal::PhaseMajor,
            Traversal::RowMajor,
            Traversal::CachedRow,
            Traversal::RepeatedRow,
        ] {
            actual.fill(0xff);
            assert!(encode_traversal(fb.as_frame(), &mut actual, mode));
            assert_eq!(actual, expected);
        }
        actual.fill(0xff);
        assert!(encode_rows(&mut actual, |y, row| {
            for (i, byte) in row.iter_mut().enumerate() {
                let value = pattern::shade(i * 2, y) << 4 | pattern::shade(i * 2 + 1, y);
                *byte = if inverted { !value } else { value };
            }
        }));
        assert_eq!(actual, expected);
    }
    assert!(!encode_rows(&mut actual[1..], |_, _| unreachable!()));
}
