// SPDX-License-Identifier: Apache-2.0
//! Bounded raster adapter for JPEG decoders producing MCU tiles.
use crate::{
    Error,
    image::{MAX_SOURCE, Renderer, gray},
};

pub mod baseline;

pub const MAX_COMPRESSED: usize = 1024 * 1024;
pub const MAX_BAND_HEIGHT: usize = 16;
pub const MAX_BAND_BYTES: usize = MAX_SOURCE * MAX_BAND_HEIGHT;

/// A decoder supplies raster-order RGB888 rectangles with no padding.
/// Fixed-height MCU bands (clipped at the right/bottom edges) are accumulated
/// in caller-owned grayscale storage; arbitrary tiles are rejected.
pub struct Band<'a> {
    bytes: &'a mut [u8],
    width: usize,
    height: usize,
    band_height: usize,
    x: usize,
    y: usize,
    failed: bool,
}

impl<'a> Band<'a> {
    pub fn new(
        width: usize,
        height: usize,
        band_height: usize,
        bytes: &'a mut [u8],
    ) -> Result<Self, Error> {
        if !(1..=MAX_SOURCE).contains(&width)
            || !(1..=MAX_SOURCE).contains(&height)
            || !(1..=MAX_BAND_HEIGHT).contains(&band_height)
            || bytes.len() < width * band_height
        {
            return Err(Error::Image);
        }
        Ok(Self {
            bytes,
            width,
            height,
            band_height,
            x: 0,
            y: 0,
            failed: false,
        })
    }

    pub fn push_rgb(
        &mut self,
        renderer: &mut Renderer<'_>,
        rect: (usize, usize, usize, usize),
        rgb: &[u8],
    ) -> Result<(), Error> {
        let result = self.push_inner(renderer, rect, rgb);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn push_inner(
        &mut self,
        renderer: &mut Renderer<'_>,
        rect: (usize, usize, usize, usize),
        rgb: &[u8],
    ) -> Result<(), Error> {
        let (x, y, w, h) = rect;
        if self.failed
            || y != self.y
            || x != self.x
            || y >= self.height
            || w == 0
            || w > self.width - x
            || h != self.band_height.min(self.height - y)
            || rgb.len() != w * h * 3
        {
            return Err(Error::Image);
        }
        for (dy, row) in rgb.chunks_exact(w * 3).enumerate() {
            let start = dy * self.width + x;
            for (out, pixel) in self.bytes[start..start + w]
                .iter_mut()
                .zip(row.chunks_exact(3))
            {
                *out = gray(pixel[0], pixel[1], pixel[2], 255);
            }
        }
        self.x += w;
        if self.x == self.width {
            for dy in 0..h {
                let start = dy * self.width;
                renderer.push_gray(0, y + dy, &self.bytes[start..start + self.width])?;
            }
            self.x = 0;
            self.y += h;
        }
        Ok(())
    }

    pub fn finish(self) -> Result<(), Error> {
        if self.failed || self.x != 0 || self.y != self.height {
            return Err(Error::Image);
        }
        Ok(())
    }
}
