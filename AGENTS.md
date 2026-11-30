# Tern contributor instructions

Follow these conventions for changes anywhere in this repository.

## Branches and pull requests

- Create a branch before committing changes. Open a pull request to bring
  changes into `main`. Never commit or push directly to `main`, including for
  release version bumps.

## Project structure

- Keep Tern as one Cargo package. Keep CLI argument parsing and command dispatch
  in `src/main.rs`. Keep configuration, routing, and dispatch policy in the
  portable library so they work with `--no-default-features`.
- Keep the desktop controller in `src/desktop.rs`, native AppKit and Launch
  Services integration in `src/desktop/macos.rs`, and status window rendering in
  `src/desktop/status.rs`. Keep macOS dependencies gated behind `desktop`.
- Put unit tests next to the code they cover, CLI integration tests in `tests/`,
  and benchmarks in `benches/`. Use Cargo to run them. Keep app packaging under
  `packaging/` and its build and install entry points under `scripts/`.

## Keep it simple

- Reuse existing modules and entry points. Add a dependency, abstraction, or
  module only when it solves a concrete problem in the current change. Remove
  obsolete code and duplicate paths when you replace them.
- Keep fields and helpers private unless another module needs them. Borrow
  values while the owner is in scope and take ownership at boundaries that need
  it, such as asynchronous callbacks.
- Validate incoming URLs at the routing boundary and preserve the original URL
  for dispatch. Keep URL history and full URLs out of diagnostics. Preserve
  first-match rule order, the last valid configuration after a failed reload,
  and the rule that a requested profile or incognito launch cannot fall back to
  Safari.
- Keep one GPUI/AppKit event loop and use event-driven callbacks. Prefer typed
  AppKit bindings and document the safety assumptions of any remaining
  `unsafe` code.
- Preserve the Rust version declared in `Cargo.toml`. Keep `Cargo.lock` with the
  source and use `--locked` for builds and verification.

## Verify changes

For Rust changes, run these checks from the repository root.

```sh
cargo fmt --all -- --check
cargo clippy --locked --no-default-features --all-targets -- -D warnings
cargo test --locked --no-default-features
```

For desktop or packaging changes, also run `sh scripts/check.sh` on macOS with
Xcode and Metal available. Follow the relevant scenarios in
`docs/verification.md` for changes to native behavior. Report which checks ran
and describe any environment limits that prevented verification.
