#[path = "../examples/demo/stack.rs"]
mod stack;

#[test]
fn marker_scan_reports_lowest_overwritten_address() {
    let mut region = [0x11; 64];
    stack::paint_region(&mut region);
    assert_eq!(stack::high_water(&region), (0, 64));
    region[7] = 0x22;
    assert_eq!(stack::high_water(&region), (57, 7));
    region[63] = 0x22;
    assert_eq!(stack::high_water(&region), (57, 7));
    region[0] = 0x22;
    assert_eq!(stack::high_water(&region), (64, 0));
    region.fill(stack::MARKER);
    assert_eq!(stack::high_water(&region), (0, 64));
}
