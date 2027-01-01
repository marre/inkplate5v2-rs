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

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(bytes);
    let mut crc = !0u32;
    for &b in kind.iter().chain(bytes) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xedb88320 } else { crc >> 1 };
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}

// Generate independent RFC 1950/1951 stored-block streams for testing ring wrap.
fn zlib_stored(bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let count = bytes.chunks(65535).len();
    for (i, block) in bytes.chunks(65535).enumerate() {
        out.push(u8::from(i + 1 == count));
        let n = block.len() as u16;
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&(!n).to_le_bytes());
        out.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in bytes {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

fn gray_png(w: u32, h: u32, compressed: &[u8]) -> Vec<u8> {
    let mut out = SIGNATURE.to_vec();
    png_chunk(&mut out, b"IHDR", &header(w, h, 8, 0));
    for part in compressed.chunks(257) {
        png_chunk(&mut out, b"IDAT", part);
    }
    png_chunk(&mut out, b"IEND", &[]);
    out
}

fn decode_png(data: &[u8], fragment: usize) -> Result<Vec<u8>, Error> {
    use inkpanel::{
        FRAME, ImageSink,
        image::{HEIGHT, WIDTH, MAX_SOURCE},
        png::{DecodeWorkspace, DecompressorOxide, Sink, WINDOW},
    };
    let mut frame_storage = vec![0; FRAME];
    let frame: &mut [u8; FRAME] = frame_storage.as_mut_slice().try_into().unwrap();
    let mut state = DecompressorOxide::new();
    let mut window_storage = vec![0; WINDOW];
    let window: &mut [u8; WINDOW] = window_storage.as_mut_slice().try_into().unwrap();
    let mut row = vec![0; MAX_SOURCE * 8];
    let mut prev = vec![0; MAX_SOURCE * 8];
    let mut metadata = [0; 768];
    let mut palette = [0; 768];
    let mut transparency = [0; 256];
    let mut input = vec![0; MAX_SOURCE];
    let mut current = vec![0; WIDTH];
    let mut previous = vec![0; WIDTH];
    let mut sums = vec![0; WIDTH];
    let mut sink = Sink::new(
        frame,
        DecodeWorkspace {
            state: &mut state, window, current: &mut row, previous: &mut prev,
            metadata: &mut metadata, palette: &mut palette, transparency: &mut transparency,
            render: Workspace {
                input: &mut input, current: &mut current, previous: &mut previous, sums: &mut sums,
            },
        },
        Fit::Stretch,
        Dither::None,
    );
    assert_eq!(FRAME, WIDTH * HEIGHT / 2);
    sink.check_length(data.len())?;
    for bytes in data.chunks(fragment) {
        sink.push(bytes)?;
    }
    Ok(sink.finish()?.to_vec())
}

#[test]
fn png_zlib_fragmentation_checksum_and_exact_rows() {
    let z = zlib_stored(&[0, 109]);
    let png = gray_png(1, 1, &z);
    assert!(decode_png(&png, 1).unwrap().iter().all(|&b| b == 0x66));
    assert!(decode_png(&png[..png.len()-1], 17).is_err());
    let mut corrupt = z.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    assert!(decode_png(&gray_png(1, 1, &corrupt), 17).is_err());
    let mut trailing = z.clone();
    trailing.push(0);
    assert!(decode_png(&gray_png(1, 1, &trailing), 17).is_err());
    assert!(decode_png(&gray_png(1, 1, &zlib_stored(&[0, 109, 0, 109])), 17).is_err());
    assert!(decode_png(&gray_png(1, 2, &z), 17).is_err());
}

#[test]
fn png_history_wrap_native_gray_preview() {
    let mut raw = Vec::new();
    for _ in 0..720 {
        raw.push(0);
        for _ in 0..160 {
            raw.extend_from_slice(&[0, 36, 73, 109, 146, 182, 219, 255]);
        }
    }
    let png = gray_png(1280, 720, &zlib_stored(&raw));
    let frame = decode_png(&png, 1024).unwrap();
    assert!(frame.chunks_exact(4).all(|c| c == [0x02, 0x46, 0x9b, 0xdf]));
}

fn jpeg_segment(out: &mut Vec<u8>, code: u8, data: &[u8]) {
    out.extend_from_slice(&[0xff, code]);
    out.extend_from_slice(&((data.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(data);
}

// Independent minimal baseline grayscale JPEG: DC=0, AC EOB, all-one padding.
// Quant table and one-symbol Huffman tables are defined by this fixture.
fn neutral_jpeg() -> Vec<u8> {
    let mut out = vec![0xff, 0xd8];
    let mut q = vec![0];
    q.extend_from_slice(&[1; 64]);
    jpeg_segment(&mut out, 0xdb, &q);
    jpeg_segment(&mut out, 0xc0, &[8, 0, 8, 0, 8, 1, 1, 0x11, 0]);
    for selector in [0x00, 0x10] {
        let mut table = vec![selector, 1];
        table.extend_from_slice(&[0; 15]);
        table.push(0);
        jpeg_segment(&mut out, 0xc4, &table);
    }
    jpeg_segment(&mut out, 0xda, &[1, 1, 0, 0, 63, 0]);
    out.extend_from_slice(&[0x3f, 0xff, 0xd9]);
    out
}

fn render_jpeg(data: &[u8], renderer: &mut Renderer<'_>) -> Result<(), Error> {
    use inkpanel::jpeg::baseline::{Jpeg, Work, BLOCKS, TILE_BYTES};
    let jpeg = Jpeg::parse(data)?;
    let mut band = [0; 8 * 8];
    let mut blocks = [[0; 64]; BLOCKS];
    let mut coefficients = [0; 64];
    let mut temporary = [0; 64];
    let mut tile = [0; TILE_BYTES];
    jpeg.render(
        renderer,
        Work { band: &mut band, blocks: &mut blocks, coefficients: &mut coefficients,
            temporary: &mut temporary, tile: &mut tile },
        || Ok(()),
    )
}

#[test]
fn jpeg_baseline_neutral_and_strict_eoi() {
    let jpeg = neutral_jpeg();
    let frame = with_renderer(8, 8, |renderer| render_jpeg(&jpeg, renderer).unwrap());
    assert_eq!(frame, [0x99; 32]);
    let mut trailing = jpeg.clone();
    trailing.push(0);
    with_renderer(8, 8, |renderer| {
        assert!(render_jpeg(&trailing, renderer).is_err());
    });
    with_renderer(8, 8, |renderer| {
        assert!(render_jpeg(&jpeg[..jpeg.len()-2], renderer).is_err());
    });
}
