// SPDX-License-Identifier: Apache-2.0
#[path = "../examples/demo/memory.rs"]
mod memory;

#[test]
fn detects_stale_and_aliased_groups() {
    let mut bytes = vec![0; 524_291];
    let mut passes = vec![];
    for mask in [0x55, 0xaa] {
        memory::fill(&mut bytes, mask);
        memory::verify(&bytes, mask).unwrap();
        let data = &bytes;
        passes.push((mask, data[32], data[1023]));
    }
    assert_eq!(passes, [(0x55, 0x5d, 0x55), (0xaa, 0xa2, 0xaa)]);
    assert_eq!(&bytes[524288..], &[0xaa, 0xaa, 0xa8]);
    assert_eq!(memory::verify(&bytes, 0x55), Err((0, 0x55, 0xaa)));
    bytes.copy_within(0..3, 524288);
    assert_eq!(memory::verify(&bytes, 0xaa), Err((524290, 0xa8, 0xaa)));
}

#[path = "../examples/demo/shared.rs"]
mod shared;

fn required_psram() -> usize {
    128 * 1024
}

#[test]
fn app_accepts_first_generation_and_rejects_stale_second_without_returning_storage() {
    let bytes = Box::leak(vec![0; required_psram()].into_boxed_slice());
    let app = std::thread::spawn(shared::startup);
    assert!(shared::ready());
    memory::fill(bytes, 0x55);
    let bytes = shared::publish(bytes, 0x55).expect("first acknowledgement");
    assert!(shared::publish(bytes, 0xaa).is_none());
    app.join().unwrap();
}
