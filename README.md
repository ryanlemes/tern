# Tern

**Every link, the right browser.**

A macOS browser router written in Rust. Tern lives in the menu bar, matches links
against TOML rules, and opens the selected browser. A GPUI status window provides
setup actions, configuration status, and errors.

## Build and install

Requires Apple Silicon macOS 13+, stable Rust (1.89 or newer), full Xcode with the
macOS SDK and Metal tools, and network access for the initial Cargo dependency
download. GPUI is pinned to `0.2.2`; it does not require cloning the Zed repository.

```sh
sh scripts/check.sh          # format, Clippy, tests, release build, app bundle
sh scripts/install-app.sh    # builds and copies into ~/Applications
open "$HOME/Applications/Tern.app"
```

The scripts select `/Applications/Xcode.app/Contents/Developer` for their own
processes when available. They do not change your global `xcode-select` setting.
If Xcode is elsewhere, set `DEVELOPER_DIR` before running them. Verify the Metal
component with `DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer xcrun metal --version`.
If it is missing, install it with:

```sh
DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer xcodebuild -downloadComponent MetalToolchain
```

`Cargo.lock` records the resolved dependencies and is kept alongside the source.
App builds use `--locked`. The bundle gets a local ad-hoc
signature. Distribution signing and notarization are separate from this build.

GPUI's legacy `block` dependency uses a small local compatibility patch to fix
an invalid FFI static declaration and deprecated implicit C ABI syntax. Cargo
applies it automatically; keep `vendor/block` with the source. See
[the patch notes](vendor/block/PATCH.md). The full check script also exercises
its Blocks runtime tests and rejects future-incompatibility warnings in that crate.

Open Tern's menu bar item and choose **Edit Configuration…**. Add destinations
under **Browser Targets**, then use **Rules** to decide which links go where.
With no configuration file, the draft starts with Safari as the fallback.
Use **Test a Link** to check the draft and **Save Changes** to activate it.
Then choose **Set as Default Browser** and accept the macOS prompt.
Registration is requested for HTTP and HTTPS; the status window shows both actual
handlers. It can also be set through System Settings → Desktop & Dock → Default
web browser.

Tern stays running when its window closes. Quit through the menu or press ⌘Q in
the status window. It launches on demand when macOS sends it a link after quitting;
there is no login item. To replace an installed build, quit Tern and replace the
app with `dist/Tern.app` in Finder. The install script refuses to overwrite an
existing app automatically.

## Configuration

The Configuration window supports every routing setting. Use **Move Up** and
**Move Down** to change rule priority. All conditions in a rule must match.
Browser targets can select an installed browser or use a bundle ID. Chrome
targets also have profile and incognito options. **Test a Link** previews the
matching rule and destination, including the fallback, without opening a browser.

Choose **Open TOML in Editor…** to edit the same file directly. The visual editor
preserves comments and formatting on untouched entries. If the file changes
while the window has a draft, saving asks you to reload the file first.

The default path is `~/.config/tern/config.toml`. See
[config.example.toml](config.example.toml) for a complete example.

```toml
fallback = "safari"

[targets.safari]
bundle_id = "com.apple.Safari"

[targets.work]
bundle_id = "com.google.Chrome"
profile = "Profile 1"

[targets.private]
bundle_id = "com.google.Chrome"
incognito = true

[[rules]]
name = "GitHub in work profile"
host = "github.com"
target = "work"

[[rules]]
name = "Work links from Slack"
host = "example.org"
include_subdomains = true
source_app = "com.tinyspeck.slackmacgap"
target = "work"
```

- Rules are evaluated top to bottom. The first match wins; otherwise `fallback`
  is used. Every supplied condition in a rule must match.
- `host` is exact by default. `include_subdomains = true` also matches real
  subdomains, never lookalike suffixes such as `notexample.org`.
- Hosts are case-insensitive and support international domain names and IP
  addresses. Write IPv6 addresses with brackets. IP rules cannot include subdomains.
- `url_pattern` matches the **entire original URL**, case-sensitively. `*` matches
  any sequence, `?` one character, and `\` escapes the next character. There are no
  character classes. Use TOML literal strings to escape a query delimiter:
  `url_pattern = 'https://example.org/search\?q=*'`.
- `source_app` uses the sender's bundle ID when macOS provides it. Intermediaries
  may appear as the sender; unknown sources skip source-dependent rules. Tern does
  not infer the source from the foreground app.
- Browser targets use bundle IDs. Only Google Chrome supports `profile` and
  `incognito` in v1. These fields can be combined.
- Chrome's `profile` is a **directory name**, not a display name or full path.
  Find it in `chrome://version` under **Profile Path**. The directory must exist
  under `~/Library/Application Support/Google/Chrome/`. Tern does not create profiles.

Configuration is checked before activation. Edits reload before the next link
when file metadata changes, or immediately using **Reload Configuration**. Invalid
edits retain the last valid configuration and show an error. With no valid
configuration at startup, Tern temporarily uses Safari.

## Command line

```sh
cargo run --no-default-features -- example-config
cargo run --no-default-features -- --config config.example.toml validate
cargo run --no-default-features -- --config config.example.toml explain https://github.com
cargo run --no-default-features -- explain https://docs.example.org --source com.tinyspeck.slackmacgap
```

`--no-default-features` builds the CLI without the desktop/Metal stack. Cargo still
needs registry metadata to resolve the dependency graph. The installed executable
is `~/Applications/Tern.app/Contents/MacOS/tern` and supports the same commands.
`tern status` starts the app with its window open when no instance is running;
use the menu bar item or `open -a Tern` to reopen an existing instance.

`--config <path>` overrides the configuration path. Validation and explanation
never change defaults or launch browsers. Validation checks configuration syntax
and references, not whether the configured apps are currently installed.

## Dispatch and privacy

Tern only accepts HTTP/HTTPS and preserves the original URL when dispatching.
Ordinary browsers open through explicit Launch Services destinations. Chrome
profiles/incognito use a fresh launch request so Chrome receives the arguments,
including when it forwards the request to an already-running process.

If an ordinary target fails, Tern tries Safari once. If a requested profile or
incognito context fails, the app reports the error instead of opening another
context. Missing profiles are caught before launching Chrome. A successful macOS
launch callback confirms dispatch, not page rendering or whether browser policies
permit incognito. Chrome behavior with existing processes requires the manual
checks below on each supported Chrome version.

Tern stores no URL history and writes no routine URL logs. Update checks send
the app version to GitHub, with no routing data or configuration. Errors stay in
the status window and can be dismissed.
The Tern menu bar item shows a warning icon when configuration or operational
errors need attention.
The instance lock lives in `~/Library/Caches/dev.tern.Tern/instance.lock`.

## Updates and releases

Status and `tern --version` show the version from `Cargo.toml`. Packaging uses
the same version for the app bundle. Tern checks the latest public stable
release of `ryanlemes/tern` at startup and every 24 hours while running.
Choose **Check for Updates…** in the menu for an immediate check.

A newer release opens a popup with **View Release** and **Later**. Download
the app archive from the release page, quit Tern, and replace the installed
app with the extracted copy. Your TOML configuration stays in its usual location.

Every pull request merged into `main` runs the
[release workflow](.github/workflows/release.yml) on Apple Silicon. It chooses
the next patch after the highest stable Git tag, using the version in
`Cargo.toml` as a minimum. It records the version in `Cargo.toml` and
`Cargo.lock` on a release commit based on that exact merge. The release tag
points to that commit, so releases can be reproduced without bot commits to
`main`.

The workflow runs the full checks, builds and verifies the app, uploads
`Tern-macos-arm64.zip`, and publishes a GitHub Release. Tern's update popup
uses the latest public stable release. A delayed run for older source can
publish its archive without replacing the latest release.

If a release run fails, re-run it from the Actions tab. A run that already
pushed its tag resumes with the same version. The workflow uses ad-hoc signing.
Developer ID signing and notarization need a separate release setup.

## Development and verification

```sh
cargo test --locked --no-default-features                # library and CLI tests without Xcode or Metal
cargo bench --locked --no-default-features --bench routing
sh scripts/check.sh                                      # check both builds and package the app
```

The single Cargo package contains a portable library and CLI. The macOS event
loop lives in `src/desktop.rs`, with AppKit integration and the status window
under `src/desktop/`.
Cargo discovers CLI integration tests in `tests/` and the routing benchmark in
`benches/`. The bundle template lives in `packaging/`, with build and install
scripts in `scripts/`.

Routing/configuration and dispatch policy are independent of Cocoa and GPUI.
The desktop uses one GPUI/AppKit event loop and an event-driven channel; there is
no idle polling, hidden rendering window, embedded web engine, or separate async
runtime. The status window is released when closed.

See [docs/verification.md](docs/verification.md) for the current verification
record, desktop smoke scenarios, and resource measurements still required.

V1 excludes visual rule editing, other browsers' profiles/private modes, Safari
private windows, URL rewriting, browser pickers, scripting, login-item management,
distribution signing, and automatic installation of updates.

