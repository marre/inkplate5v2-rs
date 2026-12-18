// SPDX-License-Identifier: Apache-2.0

#[path = "../examples/demo/pattern.rs"]
mod pattern;

use inkplate5v2::{FRAME_BYTES, Framebuffer, WIDTH};

fn pixel(bytes: &[u8], x: usize, y: usize) -> u8 {
    let byte = bytes[y * (WIDTH / 2) + x / 2];
    if x.is_multiple_of(2) {
        byte >> 4
    } else {
        byte & 15
    }
}

#[test]
fn chart_covers_all_shades_and_native_detail() {
    let mut image = vec![0; FRAME_BYTES];
    pattern::draw(&mut Framebuffer::new(&mut image).unwrap(), false);
    for level in 0..8 {
        assert_eq!(
            pixel(&image, 64 + level * 144 + 10, 160),
            (level * 2 + 1) as u8
        );
    }
    assert_eq!(pixel(&image, 64, 320), 0);
    assert_eq!(pixel(&image, 65, 320), 15);
    assert_eq!(pixel(&image, 464, 320), 0);
    assert_eq!(pixel(&image, 464, 321), 15);
    assert_eq!(pixel(&image, 0, 0), 15);
    assert_eq!(pixel(&image, 12, 12), 0);
    assert_eq!(pixel(&image, 32, 32), 0);
    assert_eq!(pixel(&image, 1200, 32), 15);

    let normal = image.clone();
    pattern::draw(&mut Framebuffer::new(&mut image).unwrap(), true);
    assert!(normal.iter().zip(&image).all(|(&a, &b)| a == !b));
}

#[test]
fn locality_inputs_have_changing_and_repeated_rows() {
    let mut image = vec![0; FRAME_BYTES];
    pattern::draw(&mut Framebuffer::new(&mut image).unwrap(), false);
    let rows = image.as_chunks::<{ WIDTH / 2 }>().0;
    assert!(rows[320..352].windows(2).all(|pair| pair[0] != pair[1]));
    assert!(rows[112..144].iter().all(|row| row == &rows[112]));
}
