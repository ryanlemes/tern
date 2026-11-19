extern crate block;

use block::{ConcreteBlock, RcBlock};
use std::{cell::Cell, rc::Rc};

#[test]
fn invokes_a_stack_block_with_arguments() {
    let block = ConcreteBlock::new(|a: i32, b: i32| a + b);
    // SAFETY: The block was constructed with exactly this signature and has no
    // mutable captured state or concurrent invocations.
    assert_eq!(unsafe { block.call((20, 22)) }, 42);
}

#[test]
fn copied_block_outlives_its_original_stack_frame() {
    fn make_block() -> RcBlock<(), usize> {
        let text = String::from("Tern");
        ConcreteBlock::new(move || text.len()).copy()
    }
    let block = make_block();
    // SAFETY: The runtime owns the copied block and its captured String. The
    // call matches its signature and the closure only reads captured state.
    assert_eq!(unsafe { block.call(()) }, 4);
}

struct Capture {
    drops: Rc<Cell<usize>>,
    value: i32,
}

impl Capture {
    fn add(&self, other: i32) -> i32 {
        self.value + other
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.drops.set(self.drops.get() + 1);
    }
}

#[test]
fn runtime_retain_and_release_drop_captured_state_exactly_once() {
    let drops = Rc::new(Cell::new(0));
    let capture = Capture {
        drops: drops.clone(),
        value: 40,
    };
    let first = ConcreteBlock::new(move |other: i32| capture.add(other)).copy();
    let second = first.clone();
    drop(first);
    assert_eq!(drops.get(), 0);
    // SAFETY: The retained block remains alive, the signature matches, and all
    // access to its captured Rc/Cell stays on this single test thread.
    assert_eq!(unsafe { second.call((2,)) }, 42);
    drop(second);
    assert_eq!(drops.get(), 1);
}
