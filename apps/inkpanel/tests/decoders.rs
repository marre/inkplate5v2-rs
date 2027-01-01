// SPDX-License-Identifier: Apache-2.0
use inkpanel::{
    Error,
    image::{Dither, Fit, Renderer, Workspace},
    jpeg::Band,
    png::{Chunks, Header, Parser, Rows, SIGNATURE, unfilter},
};

fn header(width: u32, height: u32, depth: u8, color: u8) -> [u8; 13] {
    let mut b = [0; 13];
    b[..4].copy_from_slice(&width.to_be_bytes());
    b[4..8].copy_from_slice(&height.to_be_bytes());
    b[8] = depth;
    b[9] = color;
    b
}

fn with_renderer(width: usize, height: usize, f: impl FnOnce(&mut Renderer<'_>)) -> Vec<u8> {
    let mut frame = vec![0; width * height / 2];
    let mut input = vec![0; width];
    let mut current = vec![0; width];
    let mut previous = vec![0; width];
    let mut sums = vec![0; width];
    let mut renderer = Renderer::new(
        (width, height),
        (width, height),
        Fit::Stretch,
        Dither::None,
        &mut frame,
        Workspace {
            input: &mut input,
            current: &mut current,
            previous: &mut previous,
            sums: &mut sums,
        },
    )
    .unwrap();
    f(&mut renderer);
    renderer.finish().unwrap().to_vec()
}

#[test]
fn png_filters_and_header_bounds() {
    let h = Header::parse(&header(3, 1, 8, 0)).unwrap();
    let prev = [10, 20, 30];
    for (filter, encoded) in [
        (0, [20, 40, 60]),
        (1, [20, 20, 20]),
        (2, [10, 20, 30]),
        (3, [15, 20, 25]),
        (4, [10, 20, 20]),
    ] {
        let mut row = encoded;
        unfilter(h, filter, &mut row, &prev).unwrap();
        assert_eq!(row, [20, 40, 60]);
    }
    assert!(Header::parse(&header(4097, 1, 8, 0)).is_err());
    assert!(Header::parse(&header(2, 1, 4, 6)).is_err());
    let mut interlaced = header(2, 1, 8, 0);
    interlaced[12] = 1;
    assert!(Header::parse(&interlaced).is_err());
}

#[test]
fn png_packed_indexed_transparency_and_16_bit_key() {
    let out = with_renderer(4, 1, |renderer| {
        let h = Header::parse(&header(4, 1, 2, 3)).unwrap();
        let mut current = [0; 1];
        let mut previous = [0; 1];
        let palette = [0, 0, 0, 36, 36, 36, 73, 73, 73, 109, 109, 109];
        let mut rows = Rows::new(h, &mut current, &mut previous, &palette, &[255, 0]).unwrap();
        rows.push(&[0], renderer).unwrap();
        rows.push(&[0b0001_1011], renderer).unwrap();
        rows.finish().unwrap();
    });
    assert_eq!(out, [0x0f, 0x46]);

    let out = with_renderer(2, 1, |renderer| {
        let h = Header::parse(&header(2, 1, 16, 0)).unwrap();
        let mut current = [0; 4];
        let mut previous = [0; 4];
        let mut rows = Rows::new(h, &mut current, &mut previous, &[], &[0, 1]).unwrap();
        rows.push(&[0, 0, 1, 0, 2], renderer).unwrap();
        rows.finish().unwrap();
    });
    assert_eq!(out, [0xf0]);
}

#[test]
fn png_rows_reject_incomplete_and_extra() {
    with_renderer(2, 1, |renderer| {
        let h = Header::parse(&header(2, 1, 8, 0)).unwrap();
        let mut current = [0; 2];
        let mut previous = [0; 2];
        let mut rows = Rows::new(h, &mut current, &mut previous, &[], &[]).unwrap();
        rows.push(&[0, 0], renderer).unwrap();
        assert!(rows.finish().is_err());
        let mut rows = Rows::new(h, &mut current, &mut previous, &[], &[]).unwrap();
        assert_eq!(rows.push(&[0, 0, 255, 0], renderer), Err(Error::Image));
        assert!(rows.finish().is_err());
    });
}

#[derive(Default)]
struct Capture {
    h: Option<Header>,
    bytes: Vec<u8>,
}

impl Chunks for Capture {
    fn header(&mut self, h: Header) -> Result<(), Error> {
        self.h = Some(h);
        Ok(())
    }

    fn palette(&mut self, _: &[u8]) -> Result<(), Error> {
        Ok(())
    }

    fn transparency(&mut self, _: &[u8]) -> Result<(), Error> {
        Ok(())
    }

    fn idat(&mut self, data: &[u8]) -> Result<(), Error> {
        self.bytes.extend_from_slice(data);
        Ok(())
    }
}

// Independently generated PNG framing fixture. Its IDAT payload is deliberately
// not zlib: this test is for framing only, not for successful image decode.
fn fixture() -> Vec<u8> {
    let mut png = SIGNATURE.to_vec();
    png.extend_from_slice(&[
        0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1, 8, 0, 0, 0, 0, 0xd1, 0x49, 0x20, 0x56,
    ]);
    png.extend_from_slice(&[0, 0, 0, 3, 73, 68, 65, 84, 1, 2, 3, 0x53, 0x37, 0x17, 0xad]);
    png.extend_from_slice(&[0, 0, 0, 0, 73, 69, 78, 68, 0xae, 0x42, 0x60, 0x82]);
    png
}

#[test]
fn png_chunk_framing_fragmentation_and_crc() {
    let bytes = fixture();
    let mut metadata = [0; 768];
    let mut parser = Parser::new(Capture::default(), &mut metadata);
    for b in &bytes {
        parser.push(core::slice::from_ref(b)).unwrap();
    }
    let result = parser.finish().unwrap();
    assert_eq!(result.h.unwrap().dimensions(), (2, 1));
    assert_eq!(result.bytes, [1, 2, 3]);

    for n in 0..bytes.len() {
        let mut parser = Parser::new(Capture::default(), &mut metadata);
        parser.push(&bytes[..n]).unwrap();
        assert!(parser.finish().is_err());
    }
    let mut damaged = bytes.clone();
    damaged[42] ^= 1;
    let mut parser = Parser::new(Capture::default(), &mut metadata);
    assert!(parser.push(&damaged).is_err());
    assert!(parser.finish().is_err());
}

#[test]
fn jpeg_mcu_band_raster_order_and_short_final_band() {
    let out = with_renderer(4, 3, |renderer| {
        let mut memory = [0; 8];
        let mut band = Band::new(4, 3, 2, &mut memory).unwrap();
        band.push_rgb(renderer, (0, 0, 2, 2), &[0; 12]).unwrap();
        band.push_rgb(renderer, (2, 0, 2, 2), &[255; 12]).unwrap();
        band.push_rgb(renderer, (0, 2, 4, 1), &[109; 12]).unwrap();
        band.finish().unwrap();
    });
    assert_eq!(out, [0x00, 0xff, 0x00, 0xff, 0x66, 0x66]);
}
