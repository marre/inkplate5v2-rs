// SPDX-License-Identifier: Apache-2.0
//! Allocation-free PNG scanline reconstruction and sample conversion.
use crate::{
    Error,
    image::{MAX_SOURCE, Renderer},
};

pub const SIGNATURE: [u8; 8] = *b"\x89PNG\r\n\x1a\n";
pub const MAX_ROW: usize = MAX_SOURCE * 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    width: usize,
    height: usize,
    depth: u8,
    color: u8,
}

impl Header {
    pub fn parse(b: &[u8]) -> Result<Self, Error> {
        if b.len() != 13 || b[10..] != [0, 0, 0] {
            return Err(Error::Image);
        }
        let width = u32::from_be_bytes(b[..4].try_into().map_err(|_| Error::Image)?) as usize;
        let height = u32::from_be_bytes(b[4..8].try_into().map_err(|_| Error::Image)?) as usize;
        let (depth, color) = (b[8], b[9]);
        let legal = match color {
            0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
            3 => matches!(depth, 1 | 2 | 4 | 8),
            2 | 4 | 6 => matches!(depth, 8 | 16),
            _ => false,
        };
        if !legal || !(1..=MAX_SOURCE).contains(&width) || !(1..=MAX_SOURCE).contains(&height) {
            return Err(Error::Image);
        }
        Ok(Self {
            width,
            height,
            depth,
            color,
        })
    }

    pub fn dimensions(self) -> (usize, usize) {
        (self.width, self.height)
    }

    fn channels(self) -> usize {
        match self.color {
            0 | 3 => 1,
            2 => 3,
            4 => 2,
            _ => 4,
        }
    }

    pub fn row_bytes(self) -> usize {
        (self.width * self.channels() * usize::from(self.depth)).div_ceil(8)
    }

    fn filter_stride(self) -> usize {
        (self.channels() * usize::from(self.depth)).div_ceil(8)
    }

    /// Check palette and transparency metadata before starting the IDAT stream.
    pub fn validate_metadata(self, palette: &[u8], trns: &[u8]) -> Result<(), Error> {
        let entries = palette.len() / 3;
        let max = (1u32 << self.depth) - 1;
        if palette.len() % 3 != 0 || entries > 256 {
            return Err(Error::Image);
        }
        if matches!(self.color, 0 | 4) && entries != 0 {
            return Err(Error::Image);
        }
        if self.color == 3 && (entries == 0 || entries > 1usize << self.depth) {
            return Err(Error::Image);
        }
        if trns.is_empty() {
            return Ok(());
        }
        let valid = match self.color {
            0 | 2 => {
                let size = if self.color == 0 { 2 } else { 6 };
                trns.len() == size
                    && trns.chunks_exact(2).all(|s| {
                        u32::from(u16::from_be_bytes([s[0], s[1]])) <= max
                    })
            }
            3 => trns.len() <= entries,
            _ => false,
        };
        if valid { Ok(()) } else { Err(Error::Image) }
    }
}

/// Reconstruct one scanline in place from the prior reconstructed row.
pub fn unfilter(header: Header, filter: u8, row: &mut [u8], prev: &[u8]) -> Result<(), Error> {
    if row.len() != header.row_bytes() || prev.len() != row.len() || filter > 4 {
        return Err(Error::Image);
    }
    let stride = header.filter_stride();
    for i in 0..row.len() {
        let left = if i >= stride { row[i - stride] } else { 0 };
        let up = prev[i];
        let corner = if i >= stride { prev[i - stride] } else { 0 };
        let predictor = match filter {
            0 => 0,
            1 => left,
            2 => up,
            3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
            _ => paeth(left, up, corner),
        };
        row[i] = row[i].wrapping_add(predictor);
    }
    Ok(())
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (a, b, c) = (i16::from(a), i16::from(b), i16::from(c));
    let p = a + b - c;
    let (da, db, dc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
    if da <= db && da <= dc {
        a as u8
    } else if db <= dc {
        b as u8
    } else {
        c as u8
    }
}

fn sample(row: &[u8], index: usize, depth: u8) -> u16 {
    match depth {
        16 => u16::from_be_bytes([row[index * 2], row[index * 2 + 1]]),
        8 => u16::from(row[index]),
        _ => {
            let bit = index * usize::from(depth);
            let shift = 8 - usize::from(depth) - bit % 8;
            u16::from((row[bit / 8] >> shift) & ((1u8 << depth) - 1))
        }
    }
}

/// One reconstructed PNG row. tRNS compares original samples before
/// reducing 16-bit samples to eight bits.
fn render_row(
    h: Header,
    y: usize,
    row: &[u8],
    palette: &[u8],
    transparency: &[u8],
    renderer: &mut Renderer<'_>,
) -> Result<(), Error> {
    if y >= h.height || row.len() != h.row_bytes() {
        return Err(Error::Image);
    }
    let max = (1u32 << h.depth) - 1;
    let normalize = |v: u16| ((u32::from(v) * 255 + max / 2) / max) as u8;
    let key = |offset: usize| -> Option<u16> {
        let v = transparency.get(offset..offset + 2)?;
        Some(u16::from_be_bytes([v[0], v[1]]))
    };
    for x in 0..h.width {
        let s = |channel| sample(row, x * h.channels() + channel, h.depth);
        let rgba = match h.color {
            0 => {
                let g = normalize(s(0));
                [g, g, g, if key(0) == Some(s(0)) { 0 } else { 255 }]
            }
            2 => {
                let clear = key(0) == Some(s(0)) && key(2) == Some(s(1)) && key(4) == Some(s(2));
                [
                    normalize(s(0)),
                    normalize(s(1)),
                    normalize(s(2)),
                    if clear { 0 } else { 255 },
                ]
            }
            3 => {
                let i = usize::from(s(0));
                let rgb = palette.get(i * 3..i * 3 + 3).ok_or(Error::Image)?;
                [rgb[0], rgb[1], rgb[2], transparency.get(i).copied().unwrap_or(255)]
            }
            4 => {
                let g = normalize(s(0));
                [g, g, g, normalize(s(1))]
            }
            6 => [normalize(s(0)), normalize(s(1)), normalize(s(2)), normalize(s(3))],
            _ => return Err(Error::Image),
        };
        renderer.push_rgba(x, y, &[rgba])?;
    }
    Ok(())
}

/// Accept fragmented *inflated* PNG bytes, including per-row filter bytes.
/// The caller still must verify chunk CRCs, zlib Adler/end and HTTP completion.
pub struct Rows<'a> {
    header: Header,
    current: &'a mut [u8],
    previous: &'a mut [u8],
    palette: &'a [u8],
    transparency: &'a [u8],
    filter: Option<u8>,
    used: usize,
    y: usize,
    failed: bool,
}

impl<'a> Rows<'a> {
    pub fn new(
        header: Header,
        current: &'a mut [u8],
        previous: &'a mut [u8],
        palette: &'a [u8],
        transparency: &'a [u8],
    ) -> Result<Self, Error> {
        header.validate_metadata(palette, transparency)?;
        let n = header.row_bytes();
        let current = current.get_mut(..n).ok_or(Error::Image)?;
        let previous = previous.get_mut(..n).ok_or(Error::Image)?;
        previous.fill(0);
        Ok(Self {
            header,
            current,
            previous,
            palette,
            transparency,
            filter: None,
            used: 0,
            y: 0,
            failed: false,
        })
    }

    pub fn push(&mut self, data: &[u8], renderer: &mut Renderer<'_>) -> Result<(), Error> {
        let result = self.push_inner(data, renderer);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn push_inner(&mut self, mut data: &[u8], renderer: &mut Renderer<'_>) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Image);
        }
        while !data.is_empty() {
            if self.y == self.header.height {
                return Err(Error::Image);
            }
            if self.filter.is_none() {
                let f = data[0];
                if f > 4 {
                    return Err(Error::Image);
                }
                self.filter = Some(f);
                data = &data[1..];
            }
            let n = (self.current.len() - self.used).min(data.len());
            self.current[self.used..self.used + n].copy_from_slice(&data[..n]);
            self.used += n;
            data = &data[n..];
            if self.used == self.current.len() {
                let filter = self.filter.take().ok_or(Error::Image)?;
                unfilter(self.header, filter, self.current, self.previous)?;
                render_row(
                    self.header,
                    self.y,
                    self.current,
                    self.palette,
                    self.transparency,
                    renderer,
                )?;
                core::mem::swap(&mut self.current, &mut self.previous);
                self.used = 0;
                self.y += 1;
            }
        }
        Ok(())
    }

    pub fn finish(self) -> Result<(), Error> {
        if self.failed || self.y != self.header.height || self.filter.is_some() {
            return Err(Error::Image);
        }
        Ok(())
    }
}
