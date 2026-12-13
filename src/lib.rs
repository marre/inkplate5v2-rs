// SPDX-License-Identifier: Apache-2.0
#![no_std]
#![forbid(unsafe_code)]

//! Inkplate 5 Gen 2 board support package.
//!
//! The portable image types are available on the host. Board initialization and
//! display refresh are not implemented yet.

pub mod framebuffer;

pub use framebuffer::{BufferError, FRAME_BYTES, Frame, Framebuffer, HEIGHT, ROW_BYTES, WIDTH};
