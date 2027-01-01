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
                    && trns
                        .chunks_exact(2)
                        .all(|s| u32::from(u16::from_be_bytes([s[0], s[1]])) <= max)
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
                [
                    rgb[0],
                    rgb[1],
                    rgb[2],
                    transparency.get(i).copied().unwrap_or(255),
                ]
            }
            4 => {
                let g = normalize(s(0));
                [g, g, g, normalize(s(1))]
            }
            6 => [
                normalize(s(0)),
                normalize(s(1)),
                normalize(s(2)),
                normalize(s(3)),
            ],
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

/// Metadata callbacks occur after CRC validation. IDAT bytes are provisional
/// until the entire PNG, zlib stream, and exact row count have been checked.
pub trait Chunks {
    fn header(&mut self, header: Header) -> Result<(), Error>;
    fn palette(&mut self, bytes: &[u8]) -> Result<(), Error>;
    fn transparency(&mut self, bytes: &[u8]) -> Result<(), Error>;
    fn idat(&mut self, bytes: &[u8]) -> Result<(), Error>;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Signature,
    Head,
    Data,
    Crc,
    Done,
}

/// Bounded incremental chunk framing; HTTP ingestion supplies the total
/// encoded-length bound. No complete IDAT or ancillary chunk is buffered.
pub struct Parser<'a, C> {
    consumer: C,
    metadata: &'a mut [u8; 768],
    state: State,
    small: [u8; 8],
    used: usize,
    remaining: usize,
    kind: [u8; 4],
    crc: u32,
    header: Option<Header>,
    palette: usize,
    transparency: bool,
    seen_idat: bool,
    ended_idat: bool,
    failed: bool,
}

impl<'a, C: Chunks> Parser<'a, C> {
    pub fn new(consumer: C, metadata: &'a mut [u8; 768]) -> Self {
        Self {
            consumer,
            metadata,
            state: State::Signature,
            small: [0; 8],
            used: 0,
            remaining: 0,
            kind: [0; 4],
            crc: 0,
            header: None,
            palette: 0,
            transparency: false,
            seen_idat: false,
            ended_idat: false,
            failed: false,
        }
    }

    pub fn push(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Image);
        }
        let result = self.feed(bytes);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn feed(&mut self, mut bytes: &[u8]) -> Result<(), Error> {
        while !bytes.is_empty() {
            if self.state == State::Done {
                return Err(Error::Image);
            }
            if self.state == State::Data {
                let n = self.remaining.min(bytes.len());
                let (part, rest) = bytes.split_at(n);
                if &self.kind == b"IDAT" {
                    self.consumer.idat(part)?;
                } else if matches!(&self.kind, b"IHDR" | b"PLTE" | b"tRNS") {
                    self.metadata[self.used..self.used + n].copy_from_slice(part);
                }
                self.crc = crc(self.crc, part);
                self.used += n;
                self.remaining -= n;
                bytes = rest;
                if self.remaining == 0 {
                    self.end_data();
                }
                continue;
            }
            let need = if self.state == State::Crc { 4 } else { 8 };
            let n = (need - self.used).min(bytes.len());
            self.small[self.used..self.used + n].copy_from_slice(&bytes[..n]);
            self.used += n;
            bytes = &bytes[n..];
            if self.used != need {
                continue;
            }
            self.used = 0;
            match self.state {
                State::Signature => {
                    if self.small != SIGNATURE {
                        return Err(Error::Image);
                    }
                    self.state = State::Head;
                }
                State::Head => self.start_chunk()?,
                State::Crc => {
                    let expected =
                        u32::from_be_bytes(self.small[..4].try_into().map_err(|_| Error::Image)?);
                    if expected != !self.crc {
                        return Err(Error::Image);
                    }
                    self.accept_chunk()?;
                }
                _ => return Err(Error::Image),
            }
        }
        Ok(())
    }

    fn start_chunk(&mut self) -> Result<(), Error> {
        let n = u32::from_be_bytes(self.small[..4].try_into().map_err(|_| Error::Image)?);
        if n > 0x7fff_ffff {
            return Err(Error::Image);
        }
        self.kind.copy_from_slice(&self.small[4..]);
        if !self.kind.iter().all(u8::is_ascii_alphabetic) || !self.kind[2].is_ascii_uppercase() {
            return Err(Error::Image);
        }
        let n = n as usize;
        if self.header.is_none() && &self.kind != b"IHDR" {
            return Err(Error::Image);
        }
        if self.seen_idat && &self.kind != b"IDAT" {
            self.ended_idat = true;
        }
        match &self.kind {
            b"IHDR" if self.header.is_none() && n == 13 => (),
            b"PLTE"
                if !self.seen_idat
                    && !self.transparency
                    && self.palette == 0
                    && n > 0
                    && n <= 768
                    && n % 3 == 0 =>
            {
                let h = self.header.ok_or(Error::Image)?;
                if matches!(h.color, 0 | 4) || (h.color == 3 && n / 3 > 1usize << h.depth) {
                    return Err(Error::Image);
                }
            }
            b"tRNS" if !self.seen_idat && !self.transparency => {
                let h = self.header.ok_or(Error::Image)?;
                let valid = match h.color {
                    0 => n == 2,
                    2 => n == 6,
                    3 => n > 0 && n <= self.palette,
                    _ => false,
                };
                if !valid {
                    return Err(Error::Image);
                }
            }
            b"IDAT" if !self.ended_idat => {
                if self.header.ok_or(Error::Image)?.color == 3 && self.palette == 0 {
                    return Err(Error::Image);
                }
                self.seen_idat = true;
            }
            b"IEND" if self.seen_idat && n == 0 => (),
            b"IHDR" | b"PLTE" | b"tRNS" | b"IDAT" | b"IEND" | b"acTL" | b"fcTL" | b"fdAT" => {
                return Err(Error::Image);
            }
            _ if self.kind[0].is_ascii_lowercase() => (),
            _ => return Err(Error::Image),
        }
        self.remaining = n;
        self.crc = crc(!0, &self.kind);
        self.state = State::Data;
        if n == 0 {
            self.end_data();
        }
        Ok(())
    }

    fn end_data(&mut self) {
        self.remaining = self.used;
        self.used = 0;
        self.state = State::Crc;
    }

    fn accept_chunk(&mut self) -> Result<(), Error> {
        let data = &self.metadata[..self.remaining.min(self.metadata.len())];
        match &self.kind {
            b"IHDR" => {
                let h = Header::parse(data)?;
                self.consumer.header(h)?;
                self.header = Some(h);
            }
            b"PLTE" => {
                self.consumer.palette(data)?;
                self.palette = data.len() / 3;
            }
            b"tRNS" => {
                let h = self.header.ok_or(Error::Image)?;
                if h.color != 3 {
                    let max = (1u32 << h.depth) - 1;
                    if data
                        .chunks_exact(2)
                        .any(|s| u32::from(u16::from_be_bytes([s[0], s[1]])) > max)
                    {
                        return Err(Error::Image);
                    }
                }
                self.consumer.transparency(data)?;
                self.transparency = true;
            }
            b"IEND" => {
                self.state = State::Done;
                return Ok(());
            }
            _ => (),
        }
        self.state = State::Head;
        Ok(())
    }

    pub fn finish(self) -> Result<C, Error> {
        if self.failed || self.state != State::Done {
            return Err(Error::Image);
        }
        Ok(self.consumer)
    }
}

fn crc(mut value: u32, bytes: &[u8]) -> u32 {
    for &b in bytes {
        value ^= u32::from(b);
        for _ in 0..8 {
            value = (value >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(value & 1));
        }
    }
    value
}

/// Maximum compressed HTTP body for the first PNG integration. The exact
/// decoded byte count is separately bounded by IHDR and the row consumer.
pub const MAX_ENCODED: usize = 16 * 1024 * 1024;
pub const WINDOW: usize = 32 * 1024;

pub use miniz_oxide::inflate::core::DecompressorOxide;
use miniz_oxide::inflate::{
    TINFLStatus,
    core::{
        decompress,
        inflate_flags::{TINFL_FLAG_HAS_MORE_INPUT, TINFL_FLAG_PARSE_ZLIB_HEADER},
    },
};

/// Wrap the low-level zlib decoder with a caller-owned history ring. Never
/// retain a complete encoded or decoded image. All output is provisional.
struct Inflate<'a> {
    state: &'a mut DecompressorOxide,
    window: &'a mut [u8; WINDOW],
    offset: usize,
    done: bool,
}

impl<'a> Inflate<'a> {
    fn new(state: &'a mut DecompressorOxide, window: &'a mut [u8; WINDOW]) -> Self {
        state.init();
        window.fill(0);
        Self {
            state,
            window,
            offset: 0,
            done: false,
        }
    }

    fn feed(
        &mut self,
        mut input: &[u8],
        more: bool,
        mut emit: impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if self.done {
            return if input.is_empty() {
                Ok(())
            } else {
                Err(Error::Image)
            };
        }
        let flags = TINFL_FLAG_PARSE_ZLIB_HEADER | if more { TINFL_FLAG_HAS_MORE_INPUT } else { 0 };
        loop {
            let (status, used, written) =
                decompress(self.state, input, self.window, self.offset, flags);
            input = input.get(used..).ok_or(Error::Image)?;
            let end = self.offset.checked_add(written).ok_or(Error::Image)?;
            let output = self.window.get(self.offset..end).ok_or(Error::Image)?;
            if !output.is_empty() {
                emit(output)?;
            }
            self.offset = end % WINDOW;
            match status {
                TINFLStatus::Done => {
                    if !input.is_empty()
                        || self.state.adler32().is_none()
                        || self.state.adler32() != self.state.adler32_header()
                    {
                        return Err(Error::Image);
                    }
                    self.done = true;
                    return Ok(());
                }
                TINFLStatus::NeedsMoreInput if more && input.is_empty() => return Ok(()),
                TINFLStatus::HasMoreOutput if used != 0 || written != 0 => (),
                _ => return Err(Error::Image),
            }
        }
    }
}

use crate::{
    FRAME, ImageSink,
    image::{Dither, Fit, HEIGHT, WIDTH, Workspace},
};

/// All large PNG work areas are supplied by the caller. The state must be
/// initialized before lending it; on device it belongs in aligned PSRAM.
pub struct DecodeWorkspace<'a> {
    pub state: &'a mut DecompressorOxide,
    pub window: &'a mut [u8; WINDOW],
    pub current: &'a mut [u8],
    pub previous: &'a mut [u8],
    pub metadata: &'a mut [u8; 768],
    pub palette: &'a mut [u8; 768],
    pub transparency: &'a mut [u8; 256],
    pub render: Workspace<'a>,
}

struct Target<'a> {
    frame: &'a mut [u8; FRAME],
    workspace: Workspace<'a>,
    fit: Fit,
    dither: Dither,
}

struct RowBuffers<'a> {
    current: &'a mut [u8],
    previous: &'a mut [u8],
    palette: &'a mut [u8; 768],
    transparency: &'a mut [u8; 256],
    palette_len: usize,
    transparency_len: usize,
}

struct Decode<'a> {
    target: Option<Target<'a>>,
    buffers: Option<RowBuffers<'a>>,
    header: Option<Header>,
    renderer: Option<Renderer<'a>>,
    rows: Option<Rows<'a>>,
    inflate: Inflate<'a>,
}

impl<'a> Chunks for Decode<'a> {
    fn header(&mut self, h: Header) -> Result<(), Error> {
        let target = self.target.take().ok_or(Error::Image)?;
        self.renderer = Some(Renderer::new(
            h.dimensions(),
            (WIDTH, HEIGHT),
            target.fit,
            target.dither,
            target.frame,
            target.workspace,
        )?);
        self.header = Some(h);
        Ok(())
    }

    fn palette(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let b = self.buffers.as_mut().ok_or(Error::Image)?;
        b.palette
            .get_mut(..bytes.len())
            .ok_or(Error::Image)?
            .copy_from_slice(bytes);
        b.palette_len = bytes.len();
        Ok(())
    }

    fn transparency(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let b = self.buffers.as_mut().ok_or(Error::Image)?;
        b.transparency
            .get_mut(..bytes.len())
            .ok_or(Error::Image)?
            .copy_from_slice(bytes);
        b.transparency_len = bytes.len();
        Ok(())
    }

    fn idat(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if let Some(b) = self.buffers.take() {
            self.rows = Some(Rows::new(
                self.header.ok_or(Error::Image)?,
                b.current,
                b.previous,
                &b.palette[..b.palette_len],
                &b.transparency[..b.transparency_len],
            )?);
        }
        let rows = self.rows.as_mut().ok_or(Error::Image)?;
        let renderer = self.renderer.as_mut().ok_or(Error::Image)?;
        self.inflate
            .feed(bytes, true, |data| rows.push(data, renderer))
    }
}

impl<'a> Decode<'a> {
    fn finish(mut self) -> Result<&'a mut [u8; FRAME], Error> {
        let mut rows = self.rows.take().ok_or(Error::Image)?;
        let mut renderer = self.renderer.take().ok_or(Error::Image)?;
        self.inflate
            .feed(&[], false, |data| rows.push(data, &mut renderer))?;
        if !self.inflate.done {
            return Err(Error::Image);
        }
        rows.finish()?;
        renderer.finish()?.try_into().map_err(|_| Error::Image)
    }
}

/// A complete incremental PNG sink for the shared HTTP Transport. Only
/// returns a frame after signature, chunks, CRCs, zlib and rows all validate.
/// The outer ingestion must still verify the exact HTTP message length.
pub struct Sink<'a>(Parser<'a, Decode<'a>>);

impl<'a> Sink<'a> {
    pub fn new(
        frame: &'a mut [u8; FRAME],
        work: DecodeWorkspace<'a>,
        fit: Fit,
        dither: Dither,
    ) -> Self {
        let consumer = Decode {
            target: Some(Target {
                frame,
                workspace: work.render,
                fit,
                dither,
            }),
            buffers: Some(RowBuffers {
                current: work.current,
                previous: work.previous,
                palette: work.palette,
                transparency: work.transparency,
                palette_len: 0,
                transparency_len: 0,
            }),
            header: None,
            renderer: None,
            rows: None,
            inflate: Inflate::new(work.state, work.window),
        };
        Self(Parser::new(consumer, work.metadata))
    }
}

impl<'a> ImageSink for Sink<'a> {
    type Output = &'a mut [u8; FRAME];
    const PUSH_LIMIT: usize = 256;

    fn check_length(&self, length: usize) -> Result<(), Error> {
        if (45..=MAX_ENCODED).contains(&length) {
            Ok(())
        } else {
            Err(Error::Length)
        }
    }

    fn push(&mut self, data: &[u8]) -> Result<(), Error> {
        self.0.push(data)
    }

    fn finish(self) -> Result<Self::Output, Error> {
        self.0.finish()?.finish()
    }
}
