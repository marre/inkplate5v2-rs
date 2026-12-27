// SPDX-License-Identifier: Apache-2.0

//! Native test pattern. The same generator is compiled in host tests.

use inkplate5v2::{Framebuffer, HEIGHT, ROW_BYTES, WIDTH};

const CELL_X: usize = 12;
const GLYPH_H: usize = 14;

fn glyph(ch: u8) -> Option<[u8; 7]> {
    Some(match ch {
        b' ' => [0, 0, 0, 0, 0, 0, 0],
        b'A' => [0x0e, 0x11, 0x11, 0x1f, 0x11, 0x11, 0x11],
        b'E' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x1f],
        b'G' => [0x0e, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0e],
        b'I' => [0x1f, 0x04, 0x04, 0x04, 0x04, 0x04, 0x1f],
        b'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        b'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1f],
        b'M' => [0x11, 0x1b, 0x15, 0x15, 0x15, 0x11, 0x11],
        b'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        b'O' => [0x0e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
        b'P' => [0x1e, 0x11, 0x11, 0x1e, 0x10, 0x10, 0x10],
        b'R' => [0x1e, 0x11, 0x11, 0x1e, 0x14, 0x12, 0x11],
        b'S' => [0x0f, 0x10, 0x10, 0x0e, 0x01, 0x01, 0x1e],
        b'T' => [0x1f, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        b'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0a, 0x04],
        b'Y' => [0x11, 0x11, 0x0a, 0x04, 0x04, 0x04, 0x04],
        b'0' => [0x0e, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0e],
        b'1' => [0x04, 0x0c, 0x04, 0x04, 0x04, 0x04, 0x0e],
        b'2' => [0x0e, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1f],
        b'3' => [0x1e, 0x01, 0x01, 0x0e, 0x01, 0x01, 0x1e],
        b'4' => [0x02, 0x06, 0x0a, 0x12, 0x1f, 0x02, 0x02],
        b'5' => [0x1f, 0x10, 0x1e, 0x01, 0x01, 0x11, 0x0e],
        b'6' => [0x06, 0x08, 0x10, 0x1e, 0x11, 0x11, 0x0e],
        b'7' => [0x1f, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        b'8' => [0x0e, 0x11, 0x11, 0x0e, 0x11, 0x11, 0x0e],
        b'9' => [0x0e, 0x11, 0x11, 0x0f, 0x01, 0x02, 0x0c],
        b'/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        _ => return None,
    })
}

fn text_pixel(x: usize, y: usize, x0: usize, y0: usize, text: &[u8]) -> Option<u8> {
    if !(x0..x0 + text.len() * CELL_X).contains(&x) || !(y0..y0 + GLYPH_H).contains(&y) {
        return None;
    }
    let dx = x - x0;
    let cell = dx / CELL_X;
    let column = dx % CELL_X;
    if cell >= text.len() || column >= 10 {
        return Some(15);
    }
    let row = (y - y0) / 2;
    let col = column / 2;
    let bits = glyph(text[cell])?;
    let on = bits[row] & (1 << (4 - col)) != 0;
    Some(if on { 0 } else { 15 })
}

const TEXT_LINES: [(&[u8], usize, usize); 3] = [
    (b"INKPLATE 5 GEN 2", 544, 646),
    (b"GRAY4 0123456789", 538, 666),
    (b"NORMAL / INVERT", 550, 686),
];

pub fn shade(x: usize, y: usize) -> u8 {
    // White margin, black border, asymmetric corners.
    if !(12..WIDTH - 12).contains(&x) || !(12..HEIGHT - 12).contains(&y) {
        return 15;
    }
    if !(16..WIDTH - 16).contains(&x) || !(16..HEIGHT - 16).contains(&y) {
        return 0;
    }
    // Single-pixel edge features have distinct periods on each side and avoid
    // the repeated-row locality window (rows 112..144).
    if y == 18 && (32..WIDTH - 32).contains(&x) {
        return if (x / 16).is_multiple_of(2) { 0 } else { 15 };
    }
    if y == HEIGHT - 18 && (32..WIDTH - 32).contains(&x) {
        return if (x / 8).is_multiple_of(2) { 0 } else { 15 };
    }
    if x == 18 && (280..600).contains(&y) {
        return if (y / 12).is_multiple_of(2) { 0 } else { 15 };
    }
    if x == WIDTH - 18 && (280..600).contains(&y) {
        return if (y / 10).is_multiple_of(2) { 0 } else { 15 };
    }
    for (text, x0, y0) in TEXT_LINES {
        if let Some(pixel) = text_pixel(x, y, x0, y0, text) {
            return pixel;
        }
    }
    if (32..80).contains(&x) && (32..80).contains(&y) {
        return 0;
    }
    if (1200..1248).contains(&x) && (32..80).contains(&y) {
        let dx = x.abs_diff(1224);
        let dy = y.abs_diff(56);
        return if dx * dx + dy * dy < 24 * 24 { 0 } else { 15 };
    }
    if (32..80).contains(&x) && (640..688).contains(&y) {
        return if x - 32 <= y - 640 { 0 } else { 15 };
    }
    if (1200..1248).contains(&x) && (640..688).contains(&y) {
        return if x.abs_diff(1224) < 3 || y.abs_diff(664) < 3 {
            0
        } else {
            15
        };
    }

    // Eight native grayscale levels, each a 144 x 160 rectangle.
    if (64..1216).contains(&x) && (112..272).contains(&y) {
        return ((x - 64) / 144 * 2 + 1) as u8;
    }

    // Native one-pixel patterns, not scaled images.
    if (64..416).contains(&x) && (320..544).contains(&y) {
        return if x.is_multiple_of(2) { 0 } else { 15 };
    }
    if (464..816).contains(&x) && (320..544).contains(&y) {
        return if y.is_multiple_of(2) { 0 } else { 15 };
    }
    if (864..1216).contains(&x) && (320..544).contains(&y) {
        return if (x / 8 + y / 8).is_multiple_of(2) {
            0
        } else {
            15
        };
    }
    if (112..624).contains(&x) && (592..640).contains(&y) {
        return 0;
    }
    if (656..1168).contains(&x) && (592..640).contains(&y) {
        return if x % 16 < 8 { 0 } else { 15 };
    }
    15
}

pub fn draw(frame: &mut Framebuffer<'_>, inverted: bool) {
    draw_rows(frame, inverted, 0, HEIGHT);
}

pub fn draw_rows(frame: &mut Framebuffer<'_>, inverted: bool, y_start: usize, y_end: usize) {
    for y in y_start..y_end {
        let row = &mut frame.as_bytes_mut()[y * ROW_BYTES..(y + 1) * ROW_BYTES];
        for (pair, byte) in row.iter_mut().enumerate() {
            let x = pair * 2;
            let value = shade(x, y) << 4 | shade(x + 1, y);
            *byte = if inverted { !value } else { value };
        }
    }
}
