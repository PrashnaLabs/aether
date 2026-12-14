# Contributing to Aether

Thanks for helping. Bug reports, fixes, docs, and features are all welcome.

## Before you start

- **Bugs**: search [existing issues](https://github.com/PrashnaLabs/aether/issues)
  first, then open one with steps to reproduce.
- **Features or large changes**: open an issue to discuss the idea before
  writing code, so we can agree on the approach.
- **Security problems**: do not open a public issue. Follow [SECURITY.md](SECURITY.md).

Everyone taking part is expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Set up

Install [Rust with rustup](https://rustup.rs/). The repository pins its compiler in
`rust-toolchain.toml`; rustup installs it when you run Cargo. Packaging runs on
[uv](https://docs.astral.sh/uv/), which uses the Python pinned in `.python-version`.

On macOS, install the Xcode command line tools and CMake, which whisper.cpp needs:

```sh
xcode-select --install
brew install cmake
```

On Ubuntu 24.04 or Debian 13, install the native build dependencies:

```sh
sudo bash scripts/setup-linux.sh
```

Linux uses GTK 3 and WebKitGTK 4.1 for the browser panel, plus a Vulkan driver
for GPUI. See the upstream [GPUI dependency list](https://github.com/longbridge/gpui-component/blob/main/script/install-linux.sh)
and [Wry Linux requirements](https://github.com/tauri-apps/wry#linux).
Other distributions need equivalent development packages.

On Windows, install the Visual Studio Build Tools with the C++ workload, CMake,
and LLVM, and set `LIBCLANG_PATH` to LLVM's `bin` folder.

Then run the app from the checkout:

```sh
cargo run --locked -p aether
```

Configure providers in the app's settings. Development builds can also read a
local `.env`. Packaging never copies `.env` or credentials. Install external
agent CLIs, Git, and any project tools separately and make them available on
the app's PATH. Finder launches inherit the desktop environment's PATH.
Lead-chat orchestration (spawning child agents via MCP) is documented in
[docs/orchestration.md](docs/orchestration.md).

The `Makefile` wraps the common commands and packaging: `make build`, `run`,
`test`, `test-packaging`, `lint`, `fmt`, `fmt-check`, `package`, `pacman`, `app`,
`clean`, and on macOS `install`, which puts a release `Aether.app` in
`/Applications`. `make test` skips the flaky `hackernews::client` tests on macOS.

The [development guide](https://aether.prashnalabs.com/docs/contributing/development/)
on the site explains the crate layout.

## Before you open a pull request

```sh
make fmt        # cargo fmt --all
make lint       # cargo clippy --locked --workspace --all-targets
make test       # cargo test --locked --workspace
```

If you changed `scripts/` or `packaging/`, also run `make test-packaging`.
CI runs formatting, tests, and packaging on macOS and Linux.

## Conventions

- Unit tests for `crates/<crate>/src/<path>.rs` live in
  `crates/<crate>/tests/unit/<path>.rs`, never inline. See **Unit test file**
  in [GLOSSARY.md](GLOSSARY.md).
- `unsafe` code is denied workspace-wide.
- Use the terms in [GLOSSARY.md](GLOSSARY.md) in code and docs.
- UI changes should pass the checks in [docs/ux-rubric.md](docs/ux-rubric.md)
  in both light and dark themes. Include screenshots in the pull request.
- Larger designs go in `docs/superpowers/specs/`; lasting decisions go in
  `docs/adr/`.
- Commit messages use a type prefix: `feat:`, `fix:`, `docs:`, `refactor:`,
  `test:`, `ci:`, `chore:`.
- Keep pull requests focused on one change.

## Build installers

Run on the OS and CPU architecture you are packaging for:

```sh
uv run scripts/build.py
```

This builds with the locked dependencies and release profile, then writes
artifacts and SHA-256 checksum files to `dist/`.

| Host | Default output | Other formats |
| --- | --- | --- |
| macOS, Apple Silicon or Intel | `Aether-<version>-macos-<arch>.dmg` | `--format app`, `--format tar` |
| Linux, x86_64 or aarch64, glibc | `Aether-<version>-linux-<arch>.tar.gz` | `--format deb` |
| Windows, x86_64 | `Aether-<version>-windows-<arch>.zip` | |

The DMG includes an Applications shortcut. Drag Aether into Applications.
`--format app` writes `dist/Aether.app`, which can be launched with
`open dist/Aether.app`. The bundle includes its icon and version metadata.
macOS builds target macOS 12 or newer. Set `MACOSX_DEPLOYMENT_TARGET` before
building to choose a higher minimum version.

For Debian and Ubuntu:

```sh
uv run scripts/build.py --format deb
sudo apt install ./dist/Aether-*.deb
```

The Debian package derives shared library dependencies from the built binary.
Build on the oldest distribution you intend to support. Packages and archives
depend on compatible host libraries, including WebKitGTK. They are not
self-contained Linux binaries. The [Build workflow](.github/workflows/build.yml)
produces the same artifacts on GitHub Actions.

To install a Linux archive under `/usr/local`, extract it and copy its `usr/`
contents there. For example, from the repository root after building:

```sh
mkdir -p /tmp/aether-install
tar -xzf dist/Aether-0.1.0-linux-x86_64.tar.gz -C /tmp/aether-install
sudo cp -R /tmp/aether-install/Aether-0.1.0-linux-x86_64/usr/. /usr/local/
sudo update-desktop-database /usr/local/share/applications
sudo gtk-update-icon-cache -f -t /usr/local/share/icons/hicolor
```

Adjust the version and architecture to match your archive. The desktop entry,
Wayland app ID, X11 window identity, and installed icon use `dev.aether.Aether`.

### macOS signing

Local builds use an ad-hoc signature. Distribution outside your own machine
requires your Apple Developer ID certificate and notarization credentials.
Store a keychain profile using `xcrun notarytool store-credentials`, then run:

```sh
uv run scripts/build.py \
  --sign-identity 'Developer ID Application: Your Name (TEAMID)' \
  --notary-profile aether-notary
```

The build signs the app with the hardened runtime, creates and signs the DMG,
submits it for notarization, then staples and validates the ticket. You can
also set `APPLE_SIGNING_IDENTITY` and `APPLE_NOTARY_PROFILE` in the environment.
The Build workflow uses ad-hoc signatures and runs on the
[GitHub macOS and Linux runners](https://docs.github.com/en/actions/reference/runners/github-hosted-runners).

## Icons

The official icon is the `岚` character on the app's amber-to-pink brand gradient,
matching the sidebar's `BrandMark`. Its source is
`crates/app/assets/app-icons/aether.svg`. The glyph is stored as vector outlines
so builds do not depend on an installed CJK font. PNG sizes and the
macOS ICNS are checked in so normal builds need no image tools. After editing
the SVG, install ImageMagick and regenerate:

```sh
bash scripts/generate-icons.sh
```

Third-party icon packs and their licenses are listed under
[Credits](README.md#credits) in the README.

## License

Aether is released under the [MIT License](LICENSE). By contributing, you
agree that your contributions are licensed under the same terms.
