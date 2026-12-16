// SPDX-License-Identifier: Apache-2.0
// Reuse the exact portable encoder and demo chart on the build host.
#![allow(dead_code)]
#[cfg(feature = "encoded-demo")]
extern crate self as inkplate5v2;
#[cfg(feature = "encoded-demo")]
#[path = "src/framebuffer.rs"]
mod framebuffer;
#[cfg(feature = "encoded-demo")]
pub use framebuffer::*;
#[cfg(feature = "encoded-demo")]
#[path = "src/encoded.rs"]
mod encoded;
#[cfg(feature = "encoded-demo")]
#[path = "examples/demo/pattern.rs"]
mod pattern;
#[cfg(feature = "encoded-demo")]
#[path = "src/scanline.rs"]
mod scanline;
#[cfg(feature = "encoded-demo")]
#[path = "src/waveform/mod.rs"]
mod waveform;

fn main() {
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=examples/demo/pattern.rs");
    #[cfg(feature = "encoded-demo")]
    {
        let mut pixels = vec![0; FRAME_BYTES];
        let mut frame = Framebuffer::new(&mut pixels).unwrap();
        pattern::draw(&mut frame, false);
        let mut bytes = vec![0; encoded::ENCODED_BYTES];
        assert!(encoded::encode(frame.as_frame(), &mut bytes));
        let path = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        std::fs::write(path.join("test-image.bin"), bytes).unwrap();
    }
}
