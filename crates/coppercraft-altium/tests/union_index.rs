//! Track and arc union accessors are inherent, so callers need not bring the trait into scope.

use coppercraft_altium::pcb::build;

#[test]
fn track_and_arc_union_accessors_work_without_importing_the_trait() {
    let mut t = build::track();
    let mut a = build::arc();
    assert_eq!((t.union_index(), a.union_index()), (0, 0));
    assert!(t.set_union_index(7) && a.set_union_index(9));
    assert_eq!((t.union_index(), a.union_index()), (7, 9));
    // Older Altium writes u32::MAX for no union, and the raw accessors keep it.
    assert!(t.set_union_index(u32::MAX) && a.set_union_index(u32::MAX));
    assert_eq!((t.union_index(), a.union_index()), (u32::MAX, u32::MAX));
    assert!(t.set_union_index(0) && a.set_union_index(0));
    assert_eq!((t.union_index(), a.union_index()), (0, 0));
}
