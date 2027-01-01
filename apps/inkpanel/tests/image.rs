// SPDX-License-Identifier: Apache-2.0
use inkpanel::{Error, image::*};

fn render(source: (usize, usize), target: (usize, usize), fit: Fit, pixels: &[u8]) -> Vec<u8> {
    let mut output = vec![0; target.0 * target.1 / 2];
    let mut input = vec![0; source.0];
    let mut current = vec![0; target.0];
    let mut previous = current.clone();
    let mut sums = vec![0; target.0];
    let mut r = Renderer::new(
        source,
        target,
        fit,
        Dither::None,
        &mut output,
        Workspace {
            input: &mut input,
            current: &mut current,
            previous: &mut previous,
            sums: &mut sums,
        },
    )
    .unwrap();
    for (y, row) in pixels.chunks_exact(source.0).enumerate() {
        for (x, pixel) in row.iter().enumerate() {
            r.push_gray(x, y, core::slice::from_ref(pixel)).unwrap();
        }
    }
    r.finish().unwrap().to_vec()
}

#[test]
fn preview_levels_and_native_nibbles() {
    // Independently specified eight equally spaced preview levels.
    let pixels = [0, 36, 73, 109, 146, 182, 219, 255];
    assert_eq!(
        render((8, 1), (8, 1), Fit::Stretch, &pixels),
        [0x02, 0x46, 0x9b, 0xdf]
    );
    assert_eq!(gray(255, 0, 0, 255), 76);
    assert_eq!(gray(0, 255, 0, 255), 150);
    assert_eq!(gray(0, 0, 255, 255), 29);
    assert_eq!(gray(0, 0, 0, 128), 127);
    assert_eq!(gray(99, 20, 200, 0), 255);
    for v in 0..=255 {
        assert_eq!(gray(v, v, v, 255), v);
    }
}

#[test]
fn area_and_linear_both_axes() {
    assert_eq!(
        render(
            (4, 2),
            (2, 1),
            Fit::Stretch,
            &[0, 255, 255, 255, 0, 255, 255, 255]
        ),
        [0x9f]
    );
    assert_eq!(
        render(
            (3, 3),
            (2, 2),
            Fit::Stretch,
            &[0, 0, 255, 0, 0, 255, 0, 0, 255]
        ),
        [0x0b, 0x0b]
    );
    assert_eq!(
        render((2, 1), (4, 1), Fit::Stretch, &[0, 255]),
        [0x04, 0xbf]
    );
    assert_eq!(
        render((2, 2), (2, 4), Fit::Stretch, &[0, 0, 255, 255]),
        [0x00, 0x44, 0xbb, 0xff]
    );
    assert_eq!(render((1, 1), (4, 3), Fit::Stretch, &[109]), [0x66; 6]);
}

#[test]
fn fit_white_padding_and_center_crop() {
    assert_eq!(
        render((2, 1), (4, 4), Fit::Contain, &[0, 0]),
        [0xff, 0xff, 0, 0, 0, 0, 0xff, 0xff]
    );
    assert_eq!(
        render((1, 2), (4, 2), Fit::Contain, &[0, 0]),
        [0xf0, 0xff, 0xf0, 0xff]
    );
    assert_eq!(
        render(
            (4, 2),
            (2, 2),
            Fit::Cover,
            &[255, 0, 36, 255, 255, 73, 109, 255]
        ),
        [0x02, 0x46]
    );
}

#[test]
fn ordered_fragments_and_incomplete_rejected() {
    let mut output = [0; 2];
    let mut input = [0; 2];
    let mut current = [0; 2];
    let mut previous = [0; 2];
    let mut sums = [0; 2];
    for wrong in [false, true] {
        let mut r = Renderer::new(
            (2, 2),
            (2, 2),
            Fit::Stretch,
            Dither::None,
            &mut output,
            Workspace {
                input: &mut input,
                current: &mut current,
                previous: &mut previous,
                sums: &mut sums,
            },
        )
        .unwrap();
        r.push_rgba(0, 0, &[[0, 0, 0, 255], [0, 0, 0, 0]]).unwrap();
        if wrong {
            assert_eq!(r.push_gray(1, 1, &[0]), Err(Error::Image));
            assert_eq!(r.push_gray(0, 1, &[0, 0]), Err(Error::Image));
        }
        assert!(r.finish().is_err());
    }
}

#[test]
fn bayer_is_deterministic_and_preserves_endpoints() {
    let mut counts = [0; 16];
    for y in 0..4 {
        for x in 0..4 {
            assert_eq!(quantize(0, x, y, Dither::Bayer4), 0);
            assert_eq!(quantize(255, x, y, Dither::Bayer4), 15);
            counts[quantize(127, x, y, Dither::Bayer4) as usize] += 1;
        }
    }
    assert_eq!(counts[6], 8);
    assert_eq!(counts[9], 8);
}

#[test]
fn fractional_cover_linear_on_both_axes() {
    // Crop [0.5, 2.5] from three pixels. Output centers 1 and 2
    // lie halfway between pixel centers: both samples round to 128.
    assert_eq!(
        render((3, 2), (2, 2), Fit::Cover, &[0, 255, 0, 0, 255, 0]),
        [0x99, 0x99]
    );
    assert_eq!(
        render((2, 3), (2, 2), Fit::Cover, &[0, 0, 255, 255, 0, 0]),
        [0x99, 0x99]
    );
    // A subpixel viewport is centered between two rows, not forced
    // to a single whole source pixel.
    assert_eq!(
        render((1, 4), (4, 1), Fit::Cover, &[0, 0, 255, 255]),
        [0x99, 0x99]
    );
}

#[test]
fn fractional_cover_area_on_both_axes() {
    // Crop [0.5, 3.5] from four pixels, each output interval 1.5 wide.
    // Half a white cell and one black cell average to 85 (native level 4).
    assert_eq!(
        render(
            (4, 3),
            (2, 2),
            Fit::Cover,
            &[255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255]
        ),
        [0x44, 0x44]
    );
    assert_eq!(
        render(
            (3, 4),
            (2, 2),
            Fit::Cover,
            &[255, 255, 255, 0, 0, 0, 0, 0, 0, 255, 255, 255]
        ),
        [0x44, 0x44]
    );
}

#[test]
fn cover_extreme_aspect_ratio_and_native_identity() {
    let mut tall = vec![0; MAX_SOURCE];
    tall[MAX_SOURCE / 2..].fill(255);
    assert_eq!(
        render((1, MAX_SOURCE), (4, 1), Fit::Cover, &tall),
        [0x99, 0x99]
    );
    let pixels = [0, 36, 73, 109, 146, 182, 219, 255];
    for fit in [Fit::Cover, Fit::Contain, Fit::Stretch] {
        assert_eq!(
            render((4, 2), (4, 2), fit, &pixels),
            [0x02, 0x46, 0x9b, 0xdf]
        );
    }
}
