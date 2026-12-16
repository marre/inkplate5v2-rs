// SPDX-License-Identifier: Apache-2.0
//! Experimental phase-major encoded image for diagnostic comparisons.
use crate::{
    Frame, HEIGHT, ROW_BYTES,
    scanline::{DMA_ROW_BYTES, pack_gray_row},
    waveform::{DRIVE_ROW_BYTES, GrayPhase, PHASES},
};
use core::convert::Infallible;
use embedded_graphics_core::{
    Pixel,
    draw_target::DrawTarget,
    geometry::{OriginDimensions, Size},
    pixelcolor::{Gray4, GrayColor},
};

pub const ENCODED_BYTES: usize = (PHASES - 1) * HEIGHT * DMA_ROW_BYTES;

/// Encode the eight image-dependent phases. The constant final phase is omitted.
pub fn encode(frame: Frame<'_>, output: &mut [u8]) -> bool {
    if output.len() != ENCODED_BYTES {
        return false;
    }
    let mut logical = [0; DRIVE_ROW_BYTES];
    for (index, phase_bytes) in output.chunks_exact_mut(HEIGHT * DMA_ROW_BYTES).enumerate() {
        let phase = GrayPhase::new(index).expect("fixed phase");
        for (row, dest) in frame
            .as_bytes()
            .as_chunks::<ROW_BYTES>()
            .0
            .iter()
            .zip(phase_bytes.as_chunks_mut::<DMA_ROW_BYTES>().0)
        {
            phase.encode(row, &mut logical);
            pack_gray_row(&logical, dest);
        }
    }
    true
}

/// Experimental draw target; initialize with clear before drawing.
pub struct EncodedFramebuffer<'a> {
    bytes: &'a mut [u8],
    codes: [[u8; 16]; PHASES - 1],
}

impl<'a> EncodedFramebuffer<'a> {
    pub fn new(bytes: &'a mut [u8]) -> Option<Self> {
        if bytes.len() != ENCODED_BYTES {
            return None;
        }
        let codes = core::array::from_fn(|phase| {
            core::array::from_fn(|shade| crate::waveform::pixel_code(phase, shade))
        });
        Some(Self { bytes, codes })
    }

    pub fn set_pixel(&mut self, x: usize, y: usize, shade: Gray4) {
        if x >= crate::WIDTH || y >= HEIGHT {
            return;
        }
        let wire = crate::WIDTH - 1 - x;
        let offset = y * DMA_ROW_BYTES + ((wire / 4) ^ 2);
        let shift = 6 - 2 * (wire % 4);
        for (phase, codes) in self.codes.iter().enumerate() {
            let byte = &mut self.bytes[phase * HEIGHT * DMA_ROW_BYTES + offset];
            *byte = (*byte & !(3 << shift)) | (codes[usize::from(shade.luma())] << shift);
        }
    }
}

impl OriginDimensions for EncodedFramebuffer<'_> {
    fn size(&self) -> Size {
        Size::new(crate::WIDTH as u32, HEIGHT as u32)
    }
}

impl DrawTarget for EncodedFramebuffer<'_> {
    type Color = Gray4;
    type Error = Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<Gray4>>>(
        &mut self,
        pixels: I,
    ) -> Result<(), Infallible> {
        for Pixel(point, shade) in pixels {
            if let (Ok(x), Ok(y)) = (usize::try_from(point.x), usize::try_from(point.y)) {
                self.set_pixel(x, y, shade);
            }
        }
        Ok(())
    }

    fn clear(&mut self, shade: Gray4) -> Result<(), Infallible> {
        for (phase, codes) in self.codes.iter().enumerate() {
            let value = codes[usize::from(shade.luma())] * 0x55;
            for row in self.bytes
                [phase * HEIGHT * DMA_ROW_BYTES..(phase + 1) * HEIGHT * DMA_ROW_BYTES]
                .chunks_exact_mut(DMA_ROW_BYTES)
            {
                row[..DRIVE_ROW_BYTES].fill(value);
                row[DRIVE_ROW_BYTES..].fill(0);
            }
        }
        Ok(())
    }
}

/// Immutable diagnostic image, checked against the ordinary framebuffer.
/// No arbitrary external drive data may enter the powered refresh path.
#[derive(Clone, Copy)]
pub struct EncodedFrame<'a> {
    bytes: &'a [u8],
}

impl<'a> EncodedFrame<'a> {
    pub fn checked_against(bytes: &'a [u8], frame: Frame<'_>) -> Option<Self> {
        if bytes.len() != ENCODED_BYTES {
            return None;
        }
        let mut logical = [0; DRIVE_ROW_BYTES];
        let mut packed = [0; DMA_ROW_BYTES];
        for (index, phase_bytes) in bytes.chunks_exact(HEIGHT * DMA_ROW_BYTES).enumerate() {
            let phase = GrayPhase::new(index)?;
            for (row, actual) in frame
                .as_bytes()
                .as_chunks::<ROW_BYTES>()
                .0
                .iter()
                .zip(phase_bytes.chunks_exact(DMA_ROW_BYTES))
            {
                phase.encode(row, &mut logical);
                pack_gray_row(&logical, &mut packed);
                if actual != packed {
                    return None;
                }
            }
        }
        Some(Self { bytes })
    }

    pub(crate) fn row(self, phase: usize, y: usize) -> Option<&'a [u8; DMA_ROW_BYTES]> {
        if phase >= PHASES - 1 || y >= HEIGHT {
            return None;
        }
        let offset = (phase * HEIGHT + y) * DMA_ROW_BYTES;
        self.bytes[offset..offset + DMA_ROW_BYTES].try_into().ok()
    }
}

/// Diagnostic traversal strategies; all produce the same phase-major layout.
#[derive(Clone, Copy, Debug)]
pub enum Traversal {
    PhaseMajor,
    RowMajor,
    CachedRow,
    RepeatedRow,
}

/// Compare source locality and adjacent-row reuse without changing the format.
pub fn encode_traversal(frame: Frame<'_>, output: &mut [u8], mode: Traversal) -> bool {
    if output.len() != ENCODED_BYTES {
        return false;
    }
    let mut logical = [0; DRIVE_ROW_BYTES];
    let rows = frame.as_bytes().as_chunks::<ROW_BYTES>().0;
    match mode {
        Traversal::PhaseMajor => return encode(frame, output),
        Traversal::RepeatedRow => {
            for (index, phase_bytes) in output.chunks_exact_mut(HEIGHT * DMA_ROW_BYTES).enumerate()
            {
                let phase = GrayPhase::new(index).expect("fixed phase");
                let mut packed = [0; DMA_ROW_BYTES];
                let mut previous = None;
                for (row, dest) in rows
                    .iter()
                    .zip(phase_bytes.as_chunks_mut::<DMA_ROW_BYTES>().0)
                {
                    if previous != Some(row) {
                        phase.encode(row, &mut logical);
                        pack_gray_row(&logical, &mut packed);
                    }
                    dest.copy_from_slice(&packed);
                    previous = Some(row);
                }
            }
        }
        Traversal::RowMajor | Traversal::CachedRow => {
            let phases: [GrayPhase; PHASES - 1] =
                core::array::from_fn(|i| GrayPhase::new(i).expect("fixed phase"));
            let mut cached = [0; ROW_BYTES];
            for (y, row) in rows.iter().enumerate() {
                let source = if matches!(mode, Traversal::CachedRow) {
                    cached.copy_from_slice(row);
                    &cached
                } else {
                    row
                };
                for (index, phase) in phases.iter().enumerate() {
                    let offset = (index * HEIGHT + y) * DMA_ROW_BYTES;
                    let dest = (&mut output[offset..offset + DMA_ROW_BYTES])
                        .try_into()
                        .expect("fixed encoded length");
                    phase.encode(source, &mut logical);
                    pack_gray_row(&logical, dest);
                }
            }
        }
    }
    true
}

/// Generate each native Gray4 row once, without a full source framebuffer.
/// The callback must initialize every byte of the row.
pub fn encode_rows(output: &mut [u8], mut draw: impl FnMut(usize, &mut [u8; ROW_BYTES])) -> bool {
    if output.len() != ENCODED_BYTES {
        return false;
    }
    let phases: [GrayPhase; PHASES - 1] =
        core::array::from_fn(|i| GrayPhase::new(i).expect("fixed phase"));
    let mut row = [0; ROW_BYTES];
    let mut logical = [0; DRIVE_ROW_BYTES];
    for y in 0..HEIGHT {
        draw(y, &mut row);
        for (index, phase) in phases.iter().enumerate() {
            let offset = (index * HEIGHT + y) * DMA_ROW_BYTES;
            let dest = (&mut output[offset..offset + DMA_ROW_BYTES])
                .try_into()
                .expect("fixed encoded length");
            phase.encode(&row, &mut logical);
            pack_gray_row(&logical, dest);
        }
    }
    true
}
