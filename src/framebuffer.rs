// SPDX-License-Identifier: Apache-2.0

//! Native landscape image storage, independent of the display hardware.
//!
//! Each byte contains two logical Gray4 pixels: the left pixel in its high
//! nibble, the right in its low nibble. Rows run from top to bottom without
//! padding. Black is 0 and white is 15. The initial display waveform maps
//! adjacent pairs of logical levels to the same physical shade.

use core::{convert::Infallible, fmt};

use embedded_graphics_core::{
    Pixel,
    draw_target::DrawTarget,
    geometry::{OriginDimensions, Point, Size},
    pixelcolor::{Gray4, GrayColor},
};

pub const WIDTH: usize = 1280;
pub const HEIGHT: usize = 720;
pub const ROW_BYTES: usize = WIDTH / 2;
pub const FRAME_BYTES: usize = ROW_BYTES * HEIGHT;

/// The supplied storage does not have exactly one native image's length.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct BufferError {
    pub actual: usize,
}

impl fmt::Display for BufferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "expected {FRAME_BYTES} framebuffer bytes, got {}",
            self.actual
        )
    }
}

impl core::error::Error for BufferError {}

fn check_length(len: usize) -> Result<(), BufferError> {
    if len == FRAME_BYTES {
        Ok(())
    } else {
        Err(BufferError { actual: len })
    }
}

/// A checked, immutable view of one packed image.
///
/// Construction does not allocate, copy or alter bytes. In particular, callers
/// can display correctly formatted image data directly from external storage.
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    bytes: &'a [u8],
}

impl<'a> Frame<'a> {
    pub fn from_bytes(bytes: &'a [u8]) -> Result<Self, BufferError> {
        check_length(bytes.len())?;
        Ok(Self { bytes })
    }

    pub fn as_bytes(&self) -> &'a [u8] {
        self.bytes
    }

    /// Returns None outside the image.
    pub fn pixel(&self, point: Point) -> Option<Gray4> {
        let (offset, shift) = pixel_location(point)?;
        Some(Gray4::new((self.bytes[offset] >> shift) & 0x0f))
    }
}

/// A caller-owned mutable image, suitable for drawing in PSRAM.
///
/// No hardware resources or heap allocation are required. The initial contents
/// are left unchanged; use `fill` or `DrawTarget::clear` to initialize pixels.
pub struct Framebuffer<'a> {
    bytes: &'a mut [u8],
}

impl<'a> Framebuffer<'a> {
    pub fn new(bytes: &'a mut [u8]) -> Result<Self, BufferError> {
        check_length(bytes.len())?;
        Ok(Self { bytes })
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.bytes
    }

    pub fn as_bytes_mut(&mut self) -> &mut [u8] {
        self.bytes
    }

    /// Borrows the current image without copying. Drawing cannot mutate the
    /// image for as long as this view is in use.
    pub fn as_frame(&self) -> Frame<'_> {
        Frame { bytes: self.bytes }
    }

    pub fn pixel(&self, point: Point) -> Option<Gray4> {
        self.as_frame().pixel(point)
    }

    /// Draws a pixel, clipping coordinates outside the image.
    pub fn set_pixel(&mut self, point: Point, color: Gray4) {
        if let Some((offset, shift)) = pixel_location(point) {
            let mask = 0x0f << shift;
            self.bytes[offset] = (self.bytes[offset] & !mask) | (color.luma() << shift);
        }
    }

    /// Fills the entire logical image without accessing any hardware.
    pub fn fill(&mut self, color: Gray4) {
        let level = color.luma();
        self.bytes.fill((level << 4) | level);
    }
}

fn pixel_location(point: Point) -> Option<(usize, u32)> {
    let x = usize::try_from(point.x).ok()?;
    let y = usize::try_from(point.y).ok()?;
    if x >= WIDTH || y >= HEIGHT {
        return None;
    }
    let shift = if x & 1 == 0 { 4 } else { 0 };
    Some((y * ROW_BYTES + x / 2, shift))
}

impl OriginDimensions for Framebuffer<'_> {
    fn size(&self) -> Size {
        Size::new(WIDTH as u32, HEIGHT as u32)
    }
}

impl DrawTarget for Framebuffer<'_> {
    type Color = Gray4;
    type Error = Infallible;

    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
    where
        I: IntoIterator<Item = Pixel<Self::Color>>,
    {
        for Pixel(point, color) in pixels {
            self.set_pixel(point, color);
        }
        Ok(())
    }

    fn clear(&mut self, color: Self::Color) -> Result<(), Self::Error> {
        self.fill(color);
        Ok(())
    }
}
