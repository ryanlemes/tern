# Tern

[![CI](https://github.com/ryanlemes/tern/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/ryanlemes/tern/actions/workflows/ci.yml)

Tern is a macOS menu bar app that chooses which browser opens a web link.
For example, open GitHub in a Chrome work profile and send everything else
to Safari.

![Tern's macOS configuration window showing a rule that opens GitHub in the work Chrome profile](docs/images/routing-rules.webp)

## Install Tern

Tern targets Apple Silicon Macs running macOS 13 or later. See the
[verification record](docs/verification.md) for the versions tested.

If you have access to the
[latest GitHub release](https://github.com/ryanlemes/tern/releases/latest),
download `Tern-macos-arm64.zip` from its assets, unzip it, and move `Tern.app`
to your Applications folder. Open the app and look for Tern in the menu bar.
Release builds are ad-hoc signed, so macOS may ask you to approve the app
before opening it.

If you already have the source or the archive is unavailable, follow
[Build from source](#build-from-source).

## Set up your first rule

1. Open the Tern menu and choose **Edit Configuration…**. A new configuration
   starts with Safari as the fallback.
2. In **Browser Targets**, click **Add Target**. Name it `work`, choose
   Google Chrome from the installed browsers, and click **Apply to Draft**.
   If you use another browser, choose it here instead.
3. In **Rules**, click **Add Rule**. Enter `github.com` in **Domain**, select
   `work` under **Open in**, and click **Apply to Draft**.
4. In **Test a Link**, enter `https://github.com/` and click **Test Link**.
   Check that it selects `work`, then click **Save Changes**.
5. Choose **Set as Default Browser…** from the Tern menu and confirm the macOS
   prompt. Click a link from another app to try it. Tern's status window shows
   the current HTTP and HTTPS handlers.

![Tern's Test a Link tab showing that github.com matches the work profile rule and would open in Chrome](docs/images/test-a-link.webp)

Rules run from top to bottom. The first rule whose conditions all match wins.
Use **Move Up** and **Move Down** to set priority. If no rule matches, Tern
uses the default target you chose as the fallback.

Closing the status window leaves Tern in the menu bar. Open the Tern menu to
return to the window or quit the app. While Tern is the default browser, macOS
can start it again when you click a link. To switch back to another browser,
choose it as your default in macOS System Settings.

## Configure browsers and rules

Choose **Open TOML in Editor…** to edit the same configuration file at
`~/.config/tern/config.toml`. Here is the TOML version of the setup above.
See [config.example.toml](config.example.toml) for more examples.

```toml
fallback = "safari"

[targets.safari]
bundle_id = "com.apple.Safari"

[targets.work]
bundle_id = "com.google.Chrome"

[[rules]]
name = "GitHub in Chrome"
host = "github.com"
target = "work"
```

- Use `host` for an exact domain. Add `include_subdomains = true` to match
  its subdomains as well.
- Use `source_app` to match the sending app's bundle ID. A source-specific rule
  requires macOS to report a matching sender.
- Use `url_pattern` to match the entire original URL. Patterns are
  case-sensitive. A `*` matches any sequence, a `?` matches one character,
  and a backslash escapes the next character. For example,
  `url_pattern = 'https://example.org/search\?q=*'` matches a search URL
  with a literal question mark.
- Google Chrome supports `profile` and `incognito = true` on a browser target.
  To find the profile directory name, open `chrome://version` in that profile
  and use the final part of **Profile Path**, such as `Profile 1`. The profile
  must already exist.

Tern reloads changed settings before routing the next link. Choose
**Reload Configuration** to apply an external edit immediately. If an edit
is invalid, Tern shows the error and keeps using the last valid settings.
If it starts without valid settings, it uses Safari.

If an ordinary browser fails to launch, Tern tries Safari once. If a target
specifies a profile or incognito mode and the launch fails, Tern reports the
error. Tern handles HTTP and HTTPS and keeps no URL history.

## Build from source

### Requirements

- An Apple Silicon Mac running macOS 13 or later.
- Git to clone the repository.
- Rust 1.89 or later and Cargo. `rustc --version` and `cargo --version`
  show your installed versions.
- Python 3 for the app packaging script. Check it with `python3 --version`.
- Full Xcode with the macOS SDK and Metal Toolchain.
- Internet access for the first Cargo dependency download.

With Xcode in the standard location, run this command to check for Metal.

```sh
DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer xcrun metal --version
```

If the Metal Toolchain is missing, install it with this command.

```sh
DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer xcodebuild -downloadComponent MetalToolchain
```

If Xcode is installed elsewhere, set `DEVELOPER_DIR` to the
`Contents/Developer` directory inside your Xcode app before running these
commands or the build scripts.

### Build and install

```sh
git clone https://github.com/ryanlemes/tern.git
cd tern
sh scripts/build-app.sh
```

The script uses the locked Cargo dependencies and builds an ad-hoc-signed
`dist/Tern.app`. Move that bundle to Applications and open it. For a fresh
install, `sh scripts/install-app.sh` builds and copies the app to
`~/Applications/Tern.app`. If a copy is already installed, quit Tern and
replace the old bundle in Finder.

## Use the command line

The portable CLI can validate a configuration or explain where a link would
go. Build it from the repository root with Rust and Cargo:

```sh
cargo build --locked --no-default-features
```

```sh
./target/debug/tern example-config
./target/debug/tern --config config.example.toml validate
./target/debug/tern --config config.example.toml explain 'https://github.com/'
./target/debug/tern --config config.example.toml explain 'https://docs.example.org/' --source com.tinyspeck.slackmacgap
```

With no `--config` option, `validate` and `explain` read your usual
configuration. Both commands leave your browser settings alone.
`validate` checks the file and its target references. `explain` shows the
selected rule and target without opening a browser.

The installed app includes the same CLI at
`Tern.app/Contents/MacOS/tern` inside your Applications folder.

## Updates and development

Choose **Check for Updates…** from the Tern menu to check GitHub for a new
release. To update, quit Tern and replace the installed app with the version
from the release. Your configuration stays at `~/.config/tern/config.toml`.

Run `cargo test --locked --no-default-features` for the portable tests.
On a Mac with Xcode and Metal, run `sh scripts/check.sh` for formatting,
linting, tests, and an app build. See [AGENTS.md](AGENTS.md) for the source
layout and [docs/verification.md](docs/verification.md) for desktop checks.

Tern is released under the [MIT License](LICENSE).
