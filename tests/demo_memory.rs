// SPDX-License-Identifier: Apache-2.0
#[path = "../examples/demo/memory.rs"]
mod memory;

#[test]
fn detects_stale_and_aliased_groups() {
    let mut bytes = vec![0; 524_291];
    memory::probe(&mut bytes).unwrap();
    assert_eq!(&bytes[524288..], &[0xaa, 0xaa, 0xa8]);
    assert_eq!(memory::verify(&bytes, 0x55), Err((0, 0x55, 0xaa)));
    bytes.copy_within(0..3, 524288);
    assert_eq!(memory::verify(&bytes, 0xaa), Err((524290, 0xa8, 0xaa)));
}
