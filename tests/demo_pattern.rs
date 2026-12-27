// SPDX-License-Identifier: Apache-2.0

#[path = "../examples/demo/pattern.rs"]
mod pattern;

use inkplate5v2::{FRAME_BYTES, Framebuffer, HEIGHT, WIDTH};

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
    // Distinct single-pixel edge features on all four sides.
    assert_eq!(pixel(&image, 32, 18), 0);
    assert_eq!(pixel(&image, 48, 18), 15);
    assert_eq!(pixel(&image, 32, HEIGHT - 18), 0);
    assert_eq!(pixel(&image, 40, HEIGHT - 18), 15);
    assert_eq!(pixel(&image, 18, 288), 0);
    assert_eq!(pixel(&image, 18, 300), 15);
    assert_eq!(pixel(&image, WIDTH - 18, 280), 0);
    assert_eq!(pixel(&image, WIDTH - 18, 290), 15);
    // Fine text line: first glyph 'I' has a solid top row at (544,646),
    // and the inter-glyph gap is white.
    assert_eq!(pixel(&image, 544, 646), 0);
    assert_eq!(pixel(&image, 554, 646), 15);
    assert_eq!(pixel(&image, 550, 695), 0);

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

#[test]
fn row_chunks_match_full_chart_draw() {
    let mut expected = vec![0; FRAME_BYTES];
    let mut chunked = vec![0; FRAME_BYTES];
    for inverted in [false, true] {
        expected.fill(0);
        chunked.fill(0);
        pattern::draw(&mut Framebuffer::new(&mut expected).unwrap(), inverted);
        let mut frame = Framebuffer::new(&mut chunked).unwrap();
        for y_start in (0..HEIGHT).step_by(10) {
            pattern::draw_rows(&mut frame, inverted, y_start, y_start + 10);
        }
        assert_eq!(chunked, expected);
    }
}
