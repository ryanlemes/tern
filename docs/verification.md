# Verification record

## Current environment

- Apple Silicon, macOS 27.2.1; Rust 1.96.0; Xcode 27.2 installed.
- Cargo dependencies and Xcode's Metal Toolchain were downloaded successfully by
  the user. Cargo.lock now records the resolved dependency graph.
- Full desktop compilation and app packaging completed. In the execution sandbox,
  Metal's asset-discovery service was unavailable, so an ignored, build-local
  `xcrun` adapter selected the installed compiler and a writable module cache.
  Normal local builds use the standard Xcode tool discovery.
- The verified artifact is `dist/Tern.app`, an approximately 5.5 MB arm64 bundle
  with a local ad-hoc signature. Minimum supported macOS/Rust versions have not
  been independently tested; the versions above are the verified environment.

## Automated checks

Completed in this environment:

- Rust formatting and Clippy for all targets with warnings denied.
- All 16 automated tests: 14 library tests and two CLI integration tests, both
  with the desktop feature enabled and in the CLI-only build.
- Release compilation with thin LTO, app packaging, strict signature verification,
  and Info.plist validation.
- Validation, route explanation, and version reporting using the bundled release
  executable. Its dynamic dependencies reference system libraries/frameworks.
- Shell and Python syntax checks and example TOML parsing.
- The local `block` compatibility patch passes three runtime ABI regression tests
  and two documentation tests. The crate also compiles with
  `-D future-incompatible`; the new desktop and release builds no longer report
  the `block 0.1.6` future-Rust incompatibility warning. The full check script
  passed again with this patch on Rust 1.96.0.

Desktop verification identified and fixed early NSApplication initialization,
GPUI's reset of the Dock activation policy, and missing keyboard focus for status
window shortcuts. Release build tools are left unstripped to avoid an unloadable
proc-macro library on this Xcode version; the shipped executable remains stripped.

The compatibility patch replaces an uninhabited external static with the correct
Blocks runtime storage representation, forms its address without a Rust
reference, and uses explicit C ABIs. Cargo.lock resolves all legacy `block`
dependents to the local patch. Details and provenance are in
[`vendor/block/PATCH.md`](../vendor/block/PATCH.md). Tern's declared minimum Rust
version remains unchanged. These checks cover the dependency change; the live
desktop observations below remain from the earlier manual verification.

`cargo test --locked --no-default-features` covers routing, dispatch policy,
TOML and URL parsing, configuration reload, and the validation and explanation
commands. It uses the same tests as the desktop build and runs without Xcode or
Metal.

Run `sh scripts/check.sh` to repeat formatting checks, Clippy, all tests, and a
release app build. Keep Cargo.lock with the source. Automated tests alone do not
establish desktop correctness.

## Desktop smoke checks

During the structure cleanup, the standalone release started and rejected a
second instance. Direct execution inside both the original and rebuilt signed
bundles stopped at the macOS HIServices connection in the execution sandbox.
The rebuilt bundle passed automated checks, signature verification, and bundled
CLI checks. The interactive desktop observations below are from the earlier run.

The agent directly observed startup and the status window, verified that closing
Status leaves Tern resident with its instance lock held, and verified quitting
releases that lock.

The user then completed the supplied eight-step manual workflow and reported
that **all steps worked as expected**. This confirms, by user report:

- Configuration creation/editing and reload.
- Safari fallback, the configured Chrome work profile, and Chrome incognito.
- Status closing/reopening while Tern remains in the menu bar.
- Invalid TOML preserving the last valid rules and recovery after fixing it.
- A nonexistent Chrome profile producing an error without opening another browser
  tab; restoring the original profile afterward.
- Default-browser registration, links from another app, and cold startup from a
  link with the status window remaining closed.
- Restoring Finicky as the default browser at the end of testing.

### Additional scenarios not yet recorded

The broader checklist below remains available for further verification. The
successful manual workflow does not establish every variant in this list,
including source-app matching, bursts of links, Chrome initially closed, declining
registration, partial registration, or browser policies disabling incognito.

Use harmless test URLs and existing Chrome profiles. The tester explicitly chooses
when to set Tern as the default browser.

1. Build and install Tern.app. Launch manually with no configuration; verify the
   setup window, menu bar item, and absence of a Dock icon. Open Edit Configuration
   and save the initial Safari fallback. Use the TOML editor and reload the file.
2. Request default-browser registration and check HTTP and HTTPS independently.
   Also test declining the system prompt and partially successful registration.
3. Close the status window and confirm the process remains resident. Reopen it
   repeatedly; check ⌘W, ⌘Q, reload, default registration, error dismissal, and quit.
4. Click unmatched links from Mail, Slack, and another app; verify Safari opens
   once per link. Test a source-specific rule and an unknown/intermediary source.
5. Quit Tern, then click a link. Check the first link is delivered once, with no
   setup window. Send a burst of links during cold launch and during browser launch.
6. Test Chrome default profile and an existing named profile, both normal and
   incognito, with Chrome closed and already running. Check the actual destination
   profile and window mode, not just a successful launch callback. Verify query
   strings, escaped paths, and fragments survive dispatch.
7. Test missing Chrome/profile, unavailable ordinary targets, and launch errors.
   Ordinary targets may fall back to Safari once; explicit context failures must
   remain errors. Check self-target validation. Check incognito-disabled policies.
8. Introduce invalid TOML, unknown fields, and invalid target references; confirm
   the last valid rules remain active. Delete and recreate configuration. Verify
   a cold launch with invalid configuration uses Safari and shows the error in Status.
9. Open a second binary instance and confirm it exits without creating another
   menu bar item. Reopening the bundled app should use the existing instance.

### Visual configuration checks

Use a temporary TOML path with `tern --config <path> status` while no other Tern
instance is running. Create a Chrome target, add two rules for the same domain,
and move one rule above the other. Confirm **Test a Link** reports the new winner
before saving and produces the same result as `tern --config <path> explain` after
saving. Test with and without a source app and with an unmatched domain.

Use Tab to navigate, paste a test URL with ⌘V, and save with ⌘S. Use ⌘Q with
an unsaved edit and confirm Tern prompts before quitting. Reopen the editor and verify the
same rule order, profile, and incognito settings. Rename a target and confirm
that its rule and fallback references follow it. Attempt to delete a referenced
target. Edit the file externally while a draft is open, try to save, and check
that both the draft and the disk changes survive. Verify **Reload from Disk**
asks before discarding the draft. Introduce invalid TOML and check that the
Configuration window points to the error and lets you reopen TOML and recover.

### Update checks

With a public stable GitHub release available, run a build with a lower version
and choose **Check for Updates…**. Verify the popup shows both versions,
**View Release** opens the matching GitHub release, and **Later** closes the
popup while links continue to route. Relaunch the older build to exercise the
automatic check. Run the same manual check with a build matching the release
version and verify it reports Tern is up to date. With networking unavailable,
verify a manual check reports the failure and automatic checks stay quiet.

## Performance

Run the release app with no status window, wait for it to settle, then collect
several samples with `ps -p <pid> -o pid,%cpu,rss,etime`. RSS is reported in KiB.
Repeat with Status open and after closing it, and compare process memory using
Activity Monitor or Instruments. No continuous timer/render activity is expected
when idle; no numerical memory/CPU claim is made before measurement.

`cargo bench --locked --no-default-features --bench routing` measures rule matching with 50
rules, matching the last rule. It excludes URL parsing, configuration checks,
GPUI, native dispatch, and browser startup. Do not report this as end-to-end latency.

For dispatch latency, instrument monotonic timestamps at URL-event receipt and
immediately before the Launch Services request, without recording the URL. Capture
cold and warm runs separately and report medians and p95 values. Measure launch
completion and actual browser readiness separately. Remove temporary timing
instrumentation after measuring.

