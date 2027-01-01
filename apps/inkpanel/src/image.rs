// SPDX-License-Identifier: Apache-2.0
//! Bounded row-oriented image rendering. No allocator or decoder dependency.
use crate::Error;

pub const MAX_SOURCE: usize = 4096;
pub const WIDTH: usize = 1280;
pub const HEIGHT: usize = 720;
/// Input row + two scaled rows + vertical area accumulator.
pub const WORKSPACE_BYTES: usize = MAX_SOURCE + 2 * WIDTH + 4 * WIDTH;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Contain,
    Cover,
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dither {
    None,
    Bayer4,
}

/// BT.601 luma, rounded once after compositing on white in sample space.
/// Eight-bit normalized source samples; 16-bit decoder normalization is separate.
pub fn gray(r: u8, g: u8, b: u8, a: u8) -> u8 {
    let luma = 299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b);
    let alpha = u32::from(a);
    ((luma * alpha + 255_000 * (255 - alpha) + 127_500) / 255_000) as u8
}

const LEVELS: [u8; 8] = [0, 2, 4, 6, 9, 11, 13, 15];
const BAYER: [[u32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

pub fn quantize(value: u8, x: usize, y: usize, dither: Dither) -> u8 {
    let scaled = u32::from(value) * 7;
    let index = match dither {
        Dither::None => (scaled + 127) / 255,
        Dither::Bayer4 => (scaled * 32 + (2 * BAYER[y % 4][x % 4] + 1) * 255) / (255 * 32),
    };
    LEVELS[index as usize]
}

#[derive(Clone, Copy)]
struct Axis {
    src: usize,
    // Source cells, viewport origin and output pixel spacing expressed in
    // one common integer unit. No rounded source crop or accumulated drift.
    cell: usize,
    origin: usize,
    step: usize,
}

impl Axis {
    fn full(src: usize, dst: usize) -> Self {
        Self {
            src,
            cell: dst,
            origin: 0,
            step: src,
        }
    }

    /// The other axis fills the destination. Use its exact scale on this
    /// axis too, centering the viewport in source pixel-edge coordinates.
    fn cover(src: usize, dst: usize, other_src: usize, other_dst: usize) -> Self {
        Self {
            src,
            cell: 2 * other_dst,
            origin: src * other_dst - dst * other_src,
            step: 2 * other_src,
        }
    }

    fn identity(self) -> bool {
        self.origin == 0 && self.step == self.cell
    }

    fn shrinking(self) -> bool {
        self.step > self.cell
    }

    fn area_start(self, i: usize) -> usize {
        (self.origin + i * self.step) / self.cell
    }

    fn area_end(self, i: usize) -> usize {
        (self.origin + (i + 1) * self.step).div_ceil(self.cell) - 1
    }

    fn area(self, i: usize, s: usize) -> usize {
        let start = self.origin + i * self.step;
        let left = start.max(s * self.cell);
        let right = (start + self.step).min((s + 1) * self.cell);
        right.saturating_sub(left)
    }

    // Center-aligned linear sampling with clamped source-image edges.
    // Fractional viewport boundaries may interpolate neighboring pixels.
    fn linear(self, i: usize) -> (usize, usize, usize, usize) {
        let den = 2 * self.cell;
        let pos = (2 * self.origin + (2 * i + 1) * self.step)
            .saturating_sub(self.cell)
            .min((self.src - 1) * den);
        let low = pos / den;
        (low, (low + 1).min(self.src - 1), pos % den, den)
    }

    fn first_required(self) -> usize {
        if self.shrinking() {
            self.area_start(0)
        } else {
            self.linear(0).0
        }
    }
}

fn round_div(n: usize, d: usize) -> usize {
    (n + d / 2) / d
}

#[derive(Clone, Copy)]
struct Geometry {
    horizontal: Axis,
    vertical: Axis,
    dx: usize,
    dy: usize,
    dw: usize,
    dh: usize,
}

impl Geometry {
    fn new(sw: usize, sh: usize, dw: usize, dh: usize, fit: Fit) -> Self {
        let mut g = Self {
            horizontal: Axis::full(sw, dw),
            vertical: Axis::full(sh, dh),
            dx: 0,
            dy: 0,
            dw,
            dh,
        };
        match fit {
            Fit::Stretch => (),
            Fit::Contain => {
                if sw * dh > sh * dw {
                    g.dh = round_div(sh * dw, sw).max(1);
                    g.dy = (dh - g.dh) / 2;
                    g.vertical = Axis::full(sh, g.dh);
                } else {
                    g.dw = round_div(sw * dh, sh).max(1);
                    g.dx = (dw - g.dw) / 2;
                    g.horizontal = Axis::full(sw, g.dw);
                }
            }
            Fit::Cover => {
                if sw * dh > sh * dw {
                    g.horizontal = Axis::cover(sw, dw, sh, dh);
                } else {
                    g.vertical = Axis::cover(sh, dh, sw, dw);
                }
            }
        }
        g
    }
}

/// Caller-owned scratch; use PSRAM for these buffers on device.
/// The decoder may reuse its own scanline or MCU-band storage after each call.
pub struct Workspace<'a> {
    pub input: &'a mut [u8],
    pub current: &'a mut [u8],
    pub previous: &'a mut [u8],
    pub sums: &'a mut [u32],
}

pub struct Renderer<'a> {
    target: &'a mut [u8],
    work: Workspace<'a>,
    geometry: Geometry,
    source_width: usize,
    source_height: usize,
    target_width: usize,
    dither: Dither,
    x: usize,
    y: usize,
    output_y: usize,
    failed: bool,
}

impl<'a> Renderer<'a> {
    /// Target must have even width, top-down rows and high nibble first.
    /// All dimensions are validated before multiplication or indexing.
    pub fn new(
        source: (usize, usize),
        target_size: (usize, usize),
        fit: Fit,
        dither: Dither,
        target: &'a mut [u8],
        work: Workspace<'a>,
    ) -> Result<Self, Error> {
        let (sw, sh) = source;
        let (dw, dh) = target_size;
        if !(1..=MAX_SOURCE).contains(&sw)
            || !(1..=MAX_SOURCE).contains(&sh)
            || !(2..=WIDTH).contains(&dw)
            || dw % 2 != 0
            || !(1..=HEIGHT).contains(&dh)
            || target.len() != dw * dh / 2
            || work.input.len() < sw
            || work.current.len() < dw
            || work.previous.len() < dw
            || work.sums.len() < dw
        {
            return Err(Error::Image);
        }
        target.fill(0xff);
        work.sums[..dw].fill(0);
        Ok(Self {
            target,
            work,
            geometry: Geometry::new(sw, sh, dw, dh, fit),
            source_width: sw,
            source_height: sh,
            target_width: dw,
            dither,
            x: 0,
            y: 0,
            output_y: 0,
            failed: false,
        })
    }

    /// Ordered, nonempty fragments of one row (including cropped pixels).
    /// A JPEG MCU adapter may stage a bounded MCU-height band then submit rows.
    pub fn push_gray(&mut self, x: usize, y: usize, pixels: &[u8]) -> Result<(), Error> {
        self.check_fragment(x, y, pixels.len())?;
        self.work.input[x..x + pixels.len()].copy_from_slice(pixels);
        self.advance(pixels.len());
        Ok(())
    }

    pub fn push_rgba(&mut self, x: usize, y: usize, pixels: &[[u8; 4]]) -> Result<(), Error> {
        self.check_fragment(x, y, pixels.len())?;
        for (out, &[r, g, b, a]) in self.work.input[x..x + pixels.len()].iter_mut().zip(pixels) {
            *out = gray(r, g, b, a);
        }
        self.advance(pixels.len());
        Ok(())
    }

    fn check_fragment(&mut self, x: usize, y: usize, len: usize) -> Result<(), Error> {
        if self.failed
            || x != self.x
            || y != self.y
            || y >= self.source_height
            || len == 0
            || len > self.source_width - self.x
        {
            self.failed = true;
            return Err(Error::Image);
        }
        Ok(())
    }

    fn advance(&mut self, len: usize) {
        self.x += len;
        if self.x == self.source_width {
            let g = self.geometry;
            if self.output_y < g.dh && self.y >= g.vertical.first_required() {
                self.scale_row(self.y);
            }
            self.x = 0;
            self.y += 1;
        }
    }

    fn scale_row(&mut self, sy: usize) {
        let g = self.geometry;
        let axis = g.horizontal;
        let vertical = g.vertical;
        if axis.identity() && vertical.identity() {
            for i in 0..g.dw {
                self.write(i, self.work.input[i]);
            }
            self.output_y += 1;
            return;
        }

        let row = &self.work.input[..self.source_width];
        for (i, out) in self.work.current[..g.dw].iter_mut().enumerate() {
            let sample = if axis.shrinking() {
                let first = axis.area_start(i);
                let last = axis.area_end(i);
                let mut sum = 0;
                for (offset, &sample) in row[first..=last].iter().enumerate() {
                    sum += usize::from(sample) * axis.area(i, first + offset);
                }
                round_div(sum, axis.step)
            } else {
                let (lo, hi, f, den) = axis.linear(i);
                round_div(
                    usize::from(row[lo]) * (den - f) + usize::from(row[hi]) * f,
                    den,
                )
            };
            *out = sample as u8;
        }

        if vertical.shrinking() {
            while self.output_y < g.dh {
                let weight = vertical.area(self.output_y, sy);
                if weight == 0 {
                    break;
                }
                for i in 0..g.dw {
                    self.work.sums[i] += u32::from(self.work.current[i]) * weight as u32;
                }
                if sy != vertical.area_end(self.output_y) {
                    break;
                }
                for i in 0..g.dw {
                    let value = round_div(self.work.sums[i] as usize, vertical.step) as u8;
                    self.work.sums[i] = 0;
                    self.write(i, value);
                }
                self.output_y += 1;
            }
        } else {
            while self.output_y < g.dh {
                let (lo, hi, f, den) = vertical.linear(self.output_y);
                // An integer sample needs no future row.
                let required = if f == 0 { lo } else { hi };
                if required > sy {
                    break;
                }
                for i in 0..g.dw {
                    let current = usize::from(self.work.current[i]);
                    let value = if f == 0 || lo == hi {
                        current
                    } else {
                        round_div(
                            usize::from(self.work.previous[i]) * (den - f) + current * f,
                            den,
                        )
                    };
                    self.write(i, value as u8);
                }
                self.output_y += 1;
            }
            self.work.previous[..g.dw].copy_from_slice(&self.work.current[..g.dw]);
        }
    }

    fn write(&mut self, x: usize, value: u8) {
        let g = self.geometry;
        let x = x + g.dx;
        let y = self.output_y + g.dy;
        let index = (y * self.target_width + x) / 2;
        let level = quantize(value, x, y, self.dither);
        let byte = &mut self.target[index];
        *byte = if x % 2 == 0 {
            (*byte & 15) | (level << 4)
        } else {
            (*byte & 240) | level
        };
    }

    /// No partial image is eligible for final hashing or display.
    pub fn finish(self) -> Result<&'a mut [u8], Error> {
        if self.failed
            || self.x != 0
            || self.y != self.source_height
            || self.output_y != self.geometry.dh
        {
            return Err(Error::Image);
        }
        Ok(self.target)
    }
}
