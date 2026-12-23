// SPDX-License-Identifier: Apache-2.0

fn main() {
    // Only the application example links the defmt metadata. Libraries and
    // ordinary examples do not select a linker script or a global logger.
    if std::env::var_os("CARGO_FEATURE_DEFMT_DEMO").is_some()
        && std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("xtensa")
    {
        println!("cargo:rustc-link-arg-examples=-Wl,-Tdefmt.x");
    }
}
