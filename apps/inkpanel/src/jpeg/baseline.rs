// SPDX-License-Identifier: Apache-2.0
//! Independent, deliberately narrow T.81 baseline JPEG decoder.
//! No third-party decoder source, allocator, FFI, or unsafe code.
#![forbid(unsafe_code)]

use super::{Band, MAX_COMPRESSED};
use crate::{Error, image::{MAX_SOURCE, Renderer}};

pub const BLOCKS: usize = 10;
pub const TILE_BYTES: usize = 32 * 16 * 3;

#[derive(Clone, Copy, Default)]
struct Component {
    id: u8,
    h: usize,
    v: usize,
    quant: usize,
    dc: usize,
    ac: usize,
    base: usize,
}

struct Frame {
    width: usize,
    height: usize,
    count: usize,
    components: [Component; 3],
    h: usize,
    v: usize,
}

fn be16(b: &[u8]) -> Result<u16, Error> {
    Ok(u16::from_be_bytes(b.get(..2).ok_or(Error::Image)?.try_into().map_err(|_| Error::Image)?))
}

impl Frame {
    fn parse(data: &[u8]) -> Result<Self, Error> {
        if data.len() < 6 || data[0] != 8 {
            return Err(Error::Image);
        }
        let height = usize::from(be16(&data[1..])?);
        let width = usize::from(be16(&data[3..])?);
        let count = usize::from(data[5]);
        if !matches!(count, 1 | 3) || data.len() != 6 + count * 3
            || !(1..=MAX_SOURCE).contains(&width) || !(1..=MAX_SOURCE).contains(&height)
        {
            return Err(Error::Image);
        }
        let mut components = [Component::default(); 3];
        let (mut h, mut v, mut base) = (0, 0, 0);
        for (i, c) in data[6..].chunks_exact(3).enumerate() {
            let ch = usize::from(c[1] >> 4);
            let cv = usize::from(c[1] & 15);
            if !matches!(ch, 1 | 2 | 4) || !matches!(cv, 1 | 2) || c[2] > 3
                || components[..i].iter().any(|previous| previous.id == c[0])
            {
                return Err(Error::Image);
            }
            components[i] = Component {
                id: c[0], h: ch, v: cv, quant: usize::from(c[2]), base,
                ..Component::default()
            };
            h = h.max(ch);
            v = v.max(cv);
            base += ch * cv;
        }
        if base > BLOCKS || (count == 1 && (h != 1 || v != 1))
            || components[..count].iter().any(|c| h % c.h != 0 || v % c.v != 0)
        {
            return Err(Error::Image);
        }
        Ok(Self { width, height, count, components, h, v })
    }

    fn scan(&mut self, data: &[u8]) -> Result<[usize; 3], Error> {
        if data.len() != 4 + 2 * self.count || usize::from(data[0]) != self.count
            || data[1 + 2 * self.count..] != [0, 63, 0]
        {
            return Err(Error::Image);
        }
        let mut order = [0; 3];
        let mut seen = 0u8;
        for (i, pair) in data[1..1 + 2 * self.count].chunks_exact(2).enumerate() {
            let index = self.components[..self.count].iter().position(|c| c.id == pair[0]).ok_or(Error::Image)?;
            let dc = usize::from(pair[1] >> 4);
            let ac = usize::from(pair[1] & 15);
            if seen & (1 << index) != 0 || dc > 3 || ac > 3 {
                return Err(Error::Image);
            }
            seen |= 1 << index;
            self.components[index].dc = dc;
            self.components[index].ac = ac;
            order[i] = index;
        }
        Ok(order)
    }

    fn rgb(&self, jfif: bool, adobe: Option<u8>) -> Result<bool, Error> {
        if self.count == 1 {
            return if adobe.is_none_or(|v| v == 0) { Ok(false) } else { Err(Error::Image) };
        }
        let ids = self.components.map(|c| c.id);
        let rgb = match (ids, adobe) {
            ([b'R', b'G', b'B'], None | Some(0)) if !jfif => true,
            ([1, 2, 3], Some(0)) if !jfif => true,
            ([1, 2, 3], None | Some(1)) => false,
            _ => return Err(Error::Image),
        };
        if rgb && (self.h != 1 || self.v != 1) {
            return Err(Error::Image);
        }
        if !rgb && (self.components[0].h != self.h || self.components[0].v != self.v
            || self.components[1..].iter().any(|c| c.h != 1 || c.v != 1))
        {
            return Err(Error::Image);
        }
        Ok(rgb)
    }
}

#[derive(Clone, Copy)]
struct Huffman<'a> {
    counts: &'a [u8],
    symbols: &'a [u8],
}

impl<'a> Huffman<'a> {
    fn new(counts: &'a [u8], symbols: &'a [u8], ac: bool) -> Result<Self, Error> {
        if counts.len() != 16 || symbols.is_empty() || symbols.len() > 256 {
            return Err(Error::Image);
        }
        let mut remaining = 1i32;
        for &n in counts {
            remaining = 2 * remaining - i32::from(n);
            // The all-ones code is reserved for entropy padding.
            if remaining <= 0 {
                return Err(Error::Image);
            }
        }
        for (i, &symbol) in symbols.iter().enumerate() {
            let size = symbol & 15;
            let valid = if ac {
                (1..=10).contains(&size) || matches!(symbol, 0 | 0xf0)
            } else {
                symbol <= 11
            };
            if !valid || symbols[..i].contains(&symbol) {
                return Err(Error::Image);
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(self, bits: &mut Bits<'_>) -> Result<u8, Error> {
        let (mut code, mut first, mut offset) = (0u32, 0u32, 0usize);
        for &count in self.counts {
            code = (code << 1) | u32::from(bits.bit()?);
            let n = u32::from(count);
            if code >= first && code - first < n {
                return self.symbols.get(offset + (code - first) as usize).copied().ok_or(Error::Image);
            }
            first = (first + n) << 1;
            offset += usize::from(count);
        }
        Err(Error::Image)
    }
}

#[derive(Default)]
struct Tables<'a> {
    quant: [Option<&'a [u8]>; 4],
    dc: [Option<Huffman<'a>>; 4],
    ac: [Option<Huffman<'a>>; 4],
}

impl<'a> Tables<'a> {
    fn quant(&mut self, mut data: &'a [u8]) -> Result<(), Error> {
        if data.is_empty() {
            return Err(Error::Image);
        }
        while !data.is_empty() {
            let index = usize::from(data[0]);
            let table = data.get(1..65).ok_or(Error::Image)?;
            if index > 3 || table.contains(&0) {
                return Err(Error::Image);
            }
            self.quant[index] = Some(table);
            data = &data[65..];
        }
        Ok(())
    }

    fn huffman(&mut self, mut data: &'a [u8]) -> Result<(), Error> {
        if data.is_empty() {
            return Err(Error::Image);
        }
        while !data.is_empty() {
            let class = data[0] >> 4;
            let id = usize::from(data[0] & 15);
            let counts = data.get(1..17).ok_or(Error::Image)?;
            let n: usize = counts.iter().map(|&v| usize::from(v)).sum();
            let symbols = data.get(17..17 + n).ok_or(Error::Image)?;
            if class > 1 || id > 3 {
                return Err(Error::Image);
            }
            let table = Huffman::new(counts, symbols, class == 1)?;
            if class == 0 {
                self.dc[id] = Some(table);
            } else {
                self.ac[id] = Some(table);
            }
            data = &data[17 + n..];
        }
        Ok(())
    }

    fn for_component(&self, c: Component) -> Result<BlockTables<'a>, Error> {
        Ok(BlockTables {
            quant: self.quant[c.quant].ok_or(Error::Image)?,
            dc: self.dc[c.dc].ok_or(Error::Image)?,
            ac: self.ac[c.ac].ok_or(Error::Image)?,
        })
    }
}

/// Read a marker including optional fill bytes, but never a stuffed entropy byte.
fn marker(data: &[u8], pos: &mut usize) -> Result<u8, Error> {
    if data.get(*pos) != Some(&255) {
        return Err(Error::Image);
    }
    while data.get(*pos) == Some(&255) {
        *pos += 1;
    }
    let code = *data.get(*pos).ok_or(Error::Image)?;
    *pos += 1;
    if code == 0 { Err(Error::Image) } else { Ok(code) }
}

/// Read IFD0 orientation, rejecting unsupported transforms rather than silently
/// displaying a rotated/mirrored image. Other EXIF fields are not interpreted.
fn exif_orientation(data: &[u8]) -> Result<(), Error> {
    let tiff = data.strip_prefix(b"Exif\0\0").ok_or(Error::Image)?;
    let little = match tiff.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return Err(Error::Image),
    };
    let u16_at = |offset: usize| -> Result<u16, Error> {
        let b: [u8; 2] = tiff.get(offset..offset.checked_add(2).ok_or(Error::Image)?)
            .ok_or(Error::Image)?.try_into().map_err(|_| Error::Image)?;
        Ok(if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
    };
    let u32_at = |offset: usize| -> Result<u32, Error> {
        let b: [u8; 4] = tiff.get(offset..offset.checked_add(4).ok_or(Error::Image)?)
            .ok_or(Error::Image)?.try_into().map_err(|_| Error::Image)?;
        Ok(if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    };
    if u16_at(2)? != 42 {
        return Err(Error::Image);
    }
    let offset = usize::try_from(u32_at(4)?).map_err(|_| Error::Image)?;
    if offset < 8 {
        return Err(Error::Image);
    }
    let count = usize::from(u16_at(offset)?);
    let start = offset.checked_add(2).ok_or(Error::Image)?;
    let end = start.checked_add(count * 12).ok_or(Error::Image)?;
    if end.checked_add(4).ok_or(Error::Image)? > tiff.len() {
        return Err(Error::Image);
    }
    let mut found = false;
    for entry in (start..end).step_by(12) {
        if u16_at(entry)? == 0x112 {
            if found || u16_at(entry + 2)? != 3 || u32_at(entry + 4)? != 1 || u16_at(entry + 8)? != 1 {
                return Err(Error::Image);
            }
            found = true;
        }
    }
    Ok(())
}

/// Parsed single-scan baseline JPEG; table slices borrow the staged input.
/// Successful parsing alone does not establish a complete image.
pub struct Jpeg<'a> {
    frame: Frame,
    tables: Tables<'a>,
    order: [usize; 3],
    entropy: &'a [u8],
    restart: usize,
    rgb: bool,
}

impl<'a> Jpeg<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, Error> {
        if data.len() > MAX_COMPRESSED || !data.starts_with(&[255, 216]) {
            return Err(Error::Image);
        }
        let (mut pos, mut frame, mut tables) = (2, None, Tables::default());
        let (mut restart, mut seen_dri, mut seen_exif, mut jfif, mut adobe) =
            (0, false, false, false, None);
        loop {
            let code = marker(data, &mut pos)?;
            let n = usize::from(be16(data.get(pos..).ok_or(Error::Image)?)?);
            if n < 2 {
                return Err(Error::Image);
            }
            let end = pos.checked_add(n).ok_or(Error::Image)?;
            let segment = data.get(pos + 2..end).ok_or(Error::Image)?;
            pos = end;
            match code {
                0xc0 if frame.is_none() => frame = Some(Frame::parse(segment)?),
                0xc4 => tables.huffman(segment)?,
                0xdb => tables.quant(segment)?,
                0xdd if !seen_dri && segment.len() == 2 => {
                    restart = usize::from(be16(segment)?);
                    seen_dri = true;
                }
                0xe0 if segment.starts_with(b"JFIF\0") => jfif = true,
                0xe1 if segment.starts_with(b"Exif\0\0") => {
                    if seen_exif {
                        return Err(Error::Image);
                    }
                    exif_orientation(segment)?;
                    seen_exif = true;
                }
                0xee if segment.starts_with(b"Adobe") => {
                    let transform = *segment.get(11).ok_or(Error::Image)?;
                    if adobe.replace(transform).is_some() {
                        return Err(Error::Image);
                    }
                }
                0xe0..=0xef | 0xfe => (),
                0xda => {
                    let mut frame = frame.ok_or(Error::Image)?;
                    let order = frame.scan(segment)?;
                    let rgb = frame.rgb(jfif, adobe)?;
                    for &c in &frame.components[..frame.count] {
                        tables.for_component(c)?;
                    }
                    return Ok(Self {
                        frame, tables, order, entropy: &data[pos..], restart, rgb,
                    });
                }
                _ => return Err(Error::Image),
            }
        }
    }

    pub fn dimensions(&self) -> (usize, usize) {
        (self.frame.width, self.frame.height)
    }

    /// Run only after transport/radio teardown. Progress is called before each
    /// MCU; the caller can enforce a deadline or cancel without committing.
    pub fn render(
        self,
        renderer: &mut Renderer<'_>,
        work: Work<'_>,
        mut progress: impl FnMut() -> Result<(), Error>,
    ) -> Result<(), Error> {
        let f = self.frame;
        let (mw, mh) = (f.h * 8, f.v * 8);
        let mut band = Band::new(f.width, f.height, mh, work.band)?;
        let mut bits = Bits::new(self.entropy);
        let mut predictors = [0i32; 3];
        let mut mcu = 0usize;
        let mut rst = 0u8;
        for y in (0..f.height).step_by(mh) {
            for x in (0..f.width).step_by(mw) {
                progress()?;
                if self.restart != 0 && mcu != 0 && mcu % self.restart == 0 {
                    bits.expect(0xd0 + rst)?;
                    rst = (rst + 1) % 8;
                    predictors.fill(0);
                }
                for &index in &self.order[..f.count] {
                    let c = f.components[index];
                    let tables = self.tables.for_component(c)?;
                    for block in &mut work.blocks[c.base..c.base + c.h * c.v] {
                        decode_block(
                            &mut bits, &mut predictors[index], tables,
                            work.coefficients, work.temporary, block,
                        )?;
                    }
                }
                let (w, h) = (mw.min(f.width - x), mh.min(f.height - y));
                for (i, rgb) in work.tile[..w * h * 3].chunks_exact_mut(3).enumerate() {
                    let sample = |c: Component| {
                        let sx = (i % w) * c.h / f.h;
                        let sy = (i / w) * c.v / f.v;
                        work.blocks[c.base + (sy / 8) * c.h + sx / 8][(sy % 8) * 8 + sx % 8]
                    };
                    let a = sample(f.components[0]);
                    let color = if f.count == 1 {
                        [a; 3]
                    } else {
                        let b = sample(f.components[1]);
                        let c = sample(f.components[2]);
                        if self.rgb { [a, b, c] } else { ycbcr(a, b, c) }
                    };
                    rgb.copy_from_slice(&color);
                }
                band.push_rgb(renderer, (x, y, w, h), &work.tile[..w * h * 3])?;
                mcu += 1;
            }
        }
        bits.expect(0xd9)?;
        if bits.pos != bits.data.len() {
            return Err(Error::Image);
        }
        band.finish()
    }
}

/// All scratch is caller-owned: bounded MCU storage, grayscale band and
/// transform buffers, not a decoded image. No hidden allocation.
pub struct Work<'a> {
    pub band: &'a mut [u8],
    pub blocks: &'a mut [[u8; 64]; BLOCKS],
    pub coefficients: &'a mut [i32; 64],
    pub temporary: &'a mut [i32; 64],
    pub tile: &'a mut [u8; TILE_BYTES],
}

pub const EXTRA_WORK_BYTES: usize = BLOCKS * 64 + 2 * 64 * 4 + TILE_BYTES;

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    byte: u8,
    remaining: u8,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, byte: 0, remaining: 0 }
    }

    fn bit(&mut self) -> Result<u8, Error> {
        if self.remaining == 0 {
            self.byte = *self.data.get(self.pos).ok_or(Error::Image)?;
            self.pos += 1;
            if self.byte == 255 {
                if self.data.get(self.pos) != Some(&0) {
                    return Err(Error::Image);
                }
                self.pos += 1;
            }
            self.remaining = 8;
        }
        self.remaining -= 1;
        Ok((self.byte >> self.remaining) & 1)
    }

    fn amplitude(&mut self, n: u8) -> Result<i32, Error> {
        if n == 0 {
            return Ok(0);
        }
        if n > 11 {
            return Err(Error::Image);
        }
        let mut value = 0i32;
        for _ in 0..n {
            value = (value << 1) | i32::from(self.bit()?);
        }
        if value < 1 << (n - 1) {
            value -= (1 << n) - 1;
        }
        Ok(value)
    }

    fn expect(&mut self, expected: u8) -> Result<(), Error> {
        let mask = ((1u16 << self.remaining) - 1) as u8;
        if self.byte & mask != mask {
            return Err(Error::Image);
        }
        self.remaining = 0;
        if marker(self.data, &mut self.pos)? != expected {
            return Err(Error::Image);
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct BlockTables<'a> {
    quant: &'a [u8],
    dc: Huffman<'a>,
    ac: Huffman<'a>,
}

// Zigzag order generated from the alternating diagonal coordinate traversal.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5,
    12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28,
    35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51,
    58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

fn decode_block(
    bits: &mut Bits<'_>,
    predictor: &mut i32,
    tables: BlockTables<'_>,
    coefficients: &mut [i32; 64],
    temporary: &mut [i32; 64],
    out: &mut [u8; 64],
) -> Result<(), Error> {
    coefficients.fill(0);
    let n = tables.dc.decode(bits)?;
    *predictor = predictor.checked_add(bits.amplitude(n)?).ok_or(Error::Image)?;
    // Bound the dequantized arithmetic independently of malformed DC runs.
    if !(-2048..=2047).contains(predictor) {
        return Err(Error::Image);
    }
    coefficients[0] = *predictor * i32::from(tables.quant[0]);
    let mut z = 1usize;
    while z < 64 {
        let symbol = tables.ac.decode(bits)?;
        match symbol {
            0 => break,
            0xf0 => {
                z += 16;
                if z > 64 {
                    return Err(Error::Image);
                }
            }
            _ => {
                z += usize::from(symbol >> 4);
                if z >= 64 {
                    return Err(Error::Image);
                }
                let v = bits.amplitude(symbol & 15)?;
                coefficients[ZIGZAG[z]] = v * i32::from(tables.quant[z]);
                z += 1;
            }
        }
    }
    idct(coefficients, temporary, out);
    Ok(())
}

// Q12 coefficients round(4096 * C(u) * cos((2*x+1)*u*pi/16)),
// with C(0) = 1/sqrt(2), C(u>0) = 1. Generated mathematically, not
// imported from a decoder. Two separable passes of the inverse DCT.
const BASIS: [[i32; 8]; 8] = [
    [2896, 4017, 3784, 3406, 2896, 2276, 1567, 799],
    [2896, 3406, 1567, -799, -2896, -4017, -3784, -2276],
    [2896, 2276, -1567, -4017, -2896, 799, 3784, 3406],
    [2896, 799, -3784, -2276, 2896, 3406, -1567, -4017],
    [2896, -799, -3784, 2276, 2896, -3406, -1567, 4017],
    [2896, -2276, -1567, 4017, -2896, -799, 3784, -3406],
    [2896, -3406, 1567, 799, -2896, 4017, -3784, 2276],
    [2896, -4017, 3784, -3406, 2896, -2276, 1567, -799],
];

fn rounded_shift(value: i64, shift: u32) -> i32 {
    let half = 1i64 << (shift - 1);
    if value < 0 {
        -(((-value + half) >> shift) as i32)
    } else {
        ((value + half) >> shift) as i32
    }
}

fn idct(coefficients: &[i32; 64], temporary: &mut [i32; 64], out: &mut [u8; 64]) {
    if coefficients[1..].iter().all(|&v| v == 0) {
        out.fill((128 + rounded_shift(i64::from(coefficients[0]), 3)).clamp(0, 255) as u8);
        return;
    }
    for (source, row) in coefficients.chunks_exact(8).zip(temporary.chunks_exact_mut(8)) {
        if source[1..].iter().all(|&v| v == 0) {
            row.fill(rounded_shift(i64::from(source[0]) * i64::from(BASIS[0][0]), 12));
        } else {
            for (dest, basis) in row.iter_mut().zip(BASIS) {
                let sum: i64 = source.iter().zip(basis).map(|(&c, b)| i64::from(c) * i64::from(b)).sum();
                *dest = rounded_shift(sum, 12);
            }
        }
    }
    for (row, basis) in out.chunks_exact_mut(8).zip(BASIS) {
        for (x, dest) in row.iter_mut().enumerate() {
            let sum: i64 = temporary.chunks_exact(8).zip(basis).map(|(r, b)| i64::from(r[x]) * i64::from(b)).sum();
            *dest = (128 + rounded_shift(sum, 14)).clamp(0, 255) as u8;
        }
    }
}

fn ycbcr(y: u8, cb: u8, cr: u8) -> [u8; 3] {
    let (y, cb, cr) = (i32::from(y), i32::from(cb) - 128, i32::from(cr) - 128);
    let r = y + ((91881 * cr + 32768) >> 16);
    let g = y - ((22554 * cb + 46802 * cr + 32768) >> 16);
    let b = y + ((116130 * cb + 32768) >> 16);
    [r.clamp(0, 255) as u8, g.clamp(0, 255) as u8, b.clamp(0, 255) as u8]
}
