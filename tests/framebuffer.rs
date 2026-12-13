// SPDX-License-Identifier: Apache-2.0

use embedded_graphics_core::{
    Pixel,
    draw_target::DrawTarget,
    geometry::{OriginDimensions, Point, Size},
    pixelcolor::{Gray4, GrayColor},
};
use inkplate5v2::{FRAME_BYTES, Frame, Framebuffer, HEIGHT, ROW_BYTES, WIDTH};

#[test]
fn dimensions_and_exact_lengths() {
    assert_eq!(
        (WIDTH, HEIGHT, ROW_BYTES, FRAME_BYTES),
        (1280, 720, 640, 460800)
    );
    for len in [0, FRAME_BYTES - 1, FRAME_BYTES + 1] {
        let mut bytes = vec![0; len];
        assert_eq!(Frame::from_bytes(&bytes).err().unwrap().actual, len);
        assert_eq!(Framebuffer::new(&mut bytes).err().unwrap().actual, len);
    }
    let mut bytes = vec![0xa3; FRAME_BYTES];
    let fb = Framebuffer::new(&mut bytes).unwrap();
    assert_eq!(fb.size(), Size::new(1280, 720));
    assert!(fb.as_bytes().iter().all(|&b| b == 0xa3));
}

#[test]
fn native_layout_and_nibble_preservation() {
    let mut bytes = vec![0x57; FRAME_BYTES];
    let mut fb = Framebuffer::new(&mut bytes).unwrap();
    assert_eq!(fb.pixel(Point::new(0, 0)), Some(Gray4::new(5)));
    assert_eq!(fb.pixel(Point::new(1, 0)), Some(Gray4::new(7)));
    fb.set_pixel(Point::new(0, 0), Gray4::new(12));
    assert_eq!(fb.as_bytes()[0], 0xc7);
    fb.set_pixel(Point::new(1, 0), Gray4::new(2));
    assert_eq!(fb.as_bytes()[0], 0xc2);
    fb.set_pixel(Point::new(1279, 0), Gray4::new(1));
    fb.set_pixel(Point::new(0, 1), Gray4::new(14));
    fb.set_pixel(Point::new(1279, 719), Gray4::new(9));
    assert_eq!(fb.as_bytes()[639], 0x51);
    assert_eq!(fb.as_bytes()[640], 0xe7);
    assert_eq!(fb.as_bytes()[FRAME_BYTES - 1], 0x59);
}

#[test]
fn all_gray_levels_and_fill() {
    let mut bytes = vec![0; FRAME_BYTES];
    let mut fb = Framebuffer::new(&mut bytes).unwrap();
    for level in 0..16 {
        let color = Gray4::new(level);
        fb.fill(color);
        assert!(fb.as_bytes().iter().all(|&b| b == (level << 4) | level));
        assert_eq!(fb.pixel(Point::new(1279, 719)), Some(color));
    }
    fb.clear(Gray4::BLACK).unwrap();
    assert!(fb.as_bytes().iter().all(|&b| b == 0));
    fb.clear(Gray4::WHITE).unwrap();
    assert!(fb.as_bytes().iter().all(|&b| b == 0xff));
}

#[test]
fn drawing_clips_even_extreme_coordinates() {
    let mut bytes = vec![0xff; FRAME_BYTES];
    let mut fb = Framebuffer::new(&mut bytes).unwrap();
    let outside = [
        Point::new(-1, 0),
        Point::new(0, -1),
        Point::new(1280, 0),
        Point::new(0, 720),
        Point::new(i32::MIN, i32::MAX),
        Point::new(i32::MAX, i32::MIN),
    ];
    fb.draw_iter(outside.map(|p| Pixel(p, Gray4::BLACK)))
        .unwrap();
    for p in outside {
        assert_eq!(fb.pixel(p), None);
    }
    assert!(fb.as_bytes().iter().all(|&b| b == 0xff));
    fb.draw_iter([
        Pixel(Point::new(1, 0), Gray4::BLACK),
        Pixel(Point::new(1279, 719), Gray4::BLACK),
    ])
    .unwrap();
    assert_eq!(fb.as_bytes()[0], 0xf0);
    assert_eq!(fb.as_bytes()[FRAME_BYTES - 1], 0xf0);
}

#[test]
fn immutable_views_share_storage_without_copy() {
    let mut bytes = vec![0x19; FRAME_BYTES];
    let ptr = bytes.as_ptr();
    let direct = Frame::from_bytes(&bytes).unwrap();
    assert_eq!(direct.as_bytes().as_ptr(), ptr);
    assert_eq!(direct.pixel(Point::new(1, 0)), Some(Gray4::new(9)));
    let mut fb = Framebuffer::new(&mut bytes).unwrap();
    fb.as_bytes_mut()[0] = 0x23;
    let view = fb.as_frame();
    assert_eq!(view.as_bytes().as_ptr(), ptr);
    assert_eq!(view.pixel(Point::new(0, 0)), Some(Gray4::new(2)));
    fb.fill(Gray4::new(8));
    assert_eq!(fb.as_frame().as_bytes()[0], 0x88);
}
