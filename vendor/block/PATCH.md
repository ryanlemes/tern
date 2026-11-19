# Compatibility patch for block 0.1.6

Source: the published `block` 0.1.6 crate from crates.io, by Steven Sheldon,
licensed under MIT. README and library implementation are retained from that
archive, with the changes listed below. Tern's own native code uses `block2`;
GPUI 0.2.2 and its Cocoa/Metal dependencies still require this older API.

- Replace the uninhabited `enum Class {}` with a private `#[repr(C)]` struct
  holding 32 pointer-sized slots, matching Apple's Blocks runtime class storage.
  The external symbol and the block header's ISA pointer keep the same ABI.
- Take the runtime symbol's address with `ptr::addr_of!`, without creating a
  Rust reference to foreign runtime storage.
- Spell out `extern "C"` for FFI declarations, functions, and function pointers;
  the implicit C ABI syntax is deprecated in current Rust. The ABI is unchanged.
- Deny `uninhabited_static` so the original future-incompatible declaration
  cannot silently return.
- Remove the unavailable Objective-C test-helper dependency and its legacy test
  modules. The published archive does not contain that helper package. Replace
  them with integration tests for invocation, heap copying, retaining, and
  releasing captured Rust values through the actual Blocks runtime.

The root `[patch.crates-io]` entry applies this fix to every transitive use of
`block`. Remove the patch when GPUI and its dependencies migrate to a compatible
maintained version; do not edit Cargo's global registry cache.

Run `cargo test --locked -p block` on macOS to exercise the patch's regression
tests and documentation examples.

