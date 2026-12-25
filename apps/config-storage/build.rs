// SPDX-License-Identifier: Apache-2.0
use std::{env, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=proto/settings.proto");
    let mut generator = micropb_gen::Generator::new();
    generator.use_container_heapless();
    generator.configure(".", micropb_gen::Config::new().max_bytes(160));
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    generator
        .compile_protos(&["proto/settings.proto"], out.join("settings.rs"))
        .expect("generate private settings schema (install protoc)");
}
