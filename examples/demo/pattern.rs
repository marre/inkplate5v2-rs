// SPDX-License-Identifier: Apache-2.0

//! Native test pattern. The same generator is compiled in host tests.

use inkplate5v2::{Framebuffer, HEIGHT, WIDTH};

pub fn shade(x: usize, y: usize) -> u8 {
    // White margin, black border, asymmetric corners.
    if !(12..WIDTH - 12).contains(&x) || !(12..HEIGHT - 12).contains(&y) {
        return 15;
    }
    if !(16..WIDTH - 16).contains(&x) || !(16..HEIGHT - 16).contains(&y) {
        return 0;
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
    for (index, byte) in frame.as_bytes_mut().iter_mut().enumerate() {
        let y = index / (WIDTH / 2);
        let x = index % (WIDTH / 2) * 2;
        let value = shade(x, y) << 4 | shade(x + 1, y);
        *byte = if inverted { !value } else { value };
    }
}
