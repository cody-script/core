//! A check's work is bounded by what it reports and the steps it counts,
//! never by the size of the value checked: an object with a hundred
//! thousand fields its type doesn't list costs what one with a hundred
//! does. Counted in allocations, which — unlike timings — are the same on
//! every machine.

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use codyscript_core::{Map, Value, value};
use common::*;

/// The system allocator, counting the allocations of the thread making
/// them (tests run side by side, on threads of their own).
struct Counting;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: every call is forwarded to `System` unchanged, with the arguments
// and contract our caller gave us; this only counts. (Each `unsafe` block
// below is that forwarding, and nothing else.)
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|n| n.set(n.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.with(|n| n.set(n.get() + 1));
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// What `f` returns, and how many allocations it made.
fn allocations<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = ALLOCATIONS.with(Cell::get);
    let out = f();
    (out, ALLOCATIONS.with(Cell::get) - before)
}

#[test]
fn a_check_stops_looking_at_unknown_fields_once_it_has_enough() {
    let program = engine()
        .compile(&value!({ "types": { "T": { "obj": { "a": "string" } } }, "do": [] }))
        .unwrap();
    let mut costs = Vec::new();
    for width in [1_000, 100_000] {
        let mut wide = Map::new();
        for i in 0..width {
            wide.insert(format!("k{i}"), Value::Bool(true));
        }
        let wide = Value::Object(wide);
        let (found, allocated) = allocations(|| program.problems(&wide, "T").unwrap());
        // The first 100 unknown fields, and no more.
        assert_eq!(found.len(), 100);
        assert_eq!(found[0].message, r#"Unknown field "k0""#);
        costs.push(allocated);
    }
    // A path and a message for each problem it reports, whatever the width:
    // not two for every field.
    assert!(costs[0] < 1_000, "{costs:?}");
    assert_eq!(costs[0], costs[1], "the wider object cost more: {costs:?}");
}
