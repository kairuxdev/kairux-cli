# kairux-cli

The Kairux project CLI: the `kairux` binary (`new` / `build` /
`run`). It is its own repository, separate from the `kairux`
library: it builds, tests and installs on its own.

To **use** it you don't need to clone any repo: install the binary
(below) and the CLI takes care of the library. The sibling-repo
layout is only for **developing** Kairux:

```text
../kairux/          library + platform hosts + Android pipeline
../kairux-cli/      this repo (CLI: binary, templates/ and tests/)
../kairux-ejemplos/ examples and test bench
../kairux-web/      official website (Vue): docs and generator
```

## Check the CLI version

Run `kairux version` (or `kairux --version`) from any directory to
print the installed CLI version, taken from the `kairux-cli` package
manifest (current baseline: `0.0.2`). `kairux help <command>` and
`kairux <command> --help` print per-command help.

There is no automatic self-update command: update deliberately —
either re-run the bootstrap installer / download the new
precompiled binary (Installation, Path A), or with Cargo:
`cargo install --git https://github.com/kairuxdev/kairux-cli.git
--locked --force`. Reinstalling the CLI never rewrites an existing
application's pinned framework dependency.

If an older framework tree installed a legacy `kairux` binary from
package `kairux` (version `0.1.0`), remove only that legacy install
first, then install the CLI package:

```bash
cargo uninstall kairux        # legacy framework-owned binary, if present
cargo install --git https://github.com/kairuxdev/kairux-cli.git --locked
kairux --version
```

This does not delete application projects, framework checkouts or
user configuration.

## Installation

You do **not** need Rust installed first. Two paths:

### Path A — precompiled binary (no Rust required)

Download the verified binary for your platform from
[GitHub Releases](https://github.com/kairuxdev/kairux-cli/releases),
or run the bootstrap installer (Linux/macOS):

```bash
curl -fsSL https://raw.githubusercontent.com/kairuxdev/kairux-cli/main/scripts/install.sh | bash
# specific version:
curl -fsSL https://raw.githubusercontent.com/kairuxdev/kairux-cli/main/scripts/install.sh | bash -s -- v0.0.2
```

Windows (PowerShell; run from a checkout of this repo, or
download `scripts/install.ps1` first):

```powershell
.\scripts\install.ps1
```

Manual install: download `kairux-<target>.tar.gz` (`.zip`
on Windows) plus its `.sha256`, verify the checksum, and
copy the `kairux` binary (`kairux.exe` on Windows) to a
directory on your PATH (the installer uses `~/.local/bin`
by default; set `KAIRUX_INSTALL_DIR` to override).

Then set up the Rust toolchain (see below):

```bash
kairux setup --yes   # or interactively: kairux setup
kairux doctor        # verify everything is ready
```

### Path B — Cargo (Rust already installed)

```bash
cargo install --git https://github.com/kairuxdev/kairux-cli.git --locked
kairux --help
```

Requires git on your PATH. The binary lands in
`~/.cargo/bin` (Linux/macOS) or `%USERPROFILE%\.cargo\bin`
(Windows).

### Doctor and setup

`kairux doctor` is read-only: it reports the host, rustc,
cargo (required >= 1.88), rustup, git and the native
linker, classified ready/missing/incompatible/broken/
optional. `--json` prints a stable machine-readable
report (exit 0 = ready, 1 = required component not ready).

`kairux setup` installs the official Rust toolchain when
it is missing: it downloads `rustup-init` for your host
target from `static.rust-lang.org`, verifies its SHA-256
against the official checksum file, and installs the
stable toolchain (minimal profile) into your user
`RUSTUP_HOME`/`CARGO_HOME`. Nothing is installed without
authorization (prompt, or `--yes` for CI). Existing
working toolchains are never replaced, and shell rc files
are not modified. `kairux doctor --fix` runs the same
repair. `kairux build/run/new/migrate` check the
environment first and offer this setup when Rust is
missing; declining exits cleanly with instructions.

Platform requirements:

- **Linux**: a C compiler/linker (`cc`), e.g.
  `build-essential` on Debian/Ubuntu. No sudo is ever run
  by the CLI; install prerequisites with your package
  manager.
- **Windows**: Visual Studio Build Tools ("Desktop
  development with C++") for the MSVC linker + Windows
  SDK. `doctor` reports this as not-auto-probed.
- **macOS**: Xcode Command Line Tools (`xcode-select
  --install`).
- **Android** (`--platform android`): diagnostics only —
  the CLI never accepts SDK licenses or installs SDK
  components. Install the Android SDK/NDK and a JDK from
  the official sources and set `ANDROID_HOME`,
  `ANDROID_NDK_HOME`, `JAVA_HOME`.

Offline: `setup` and first `new` need network access
(official installer + pinned framework fetch); ordinary
builds with a warm cache need none.

`kairux new` generates a portable dependency pinned to
the exact framework revision; Android build/run downloads
that revision's platform resources into a revision-specific
data cache on first use (see "`KAIRUX_ROOT`" below): no
cloning repos, no wiring paths by hand.

## Your first project, step by step

```bash
# 1. Create the project (name, identifier and platforms).
#    The first time, it downloads the Kairux library automatically.
kairux new mi-app --id com.ejemplo.mi_app --platforms android,linux

# 2. Go to its root: every command runs from there
cd mi-app

# 3. Run in development (hot reload on save; Ctrl+C to exit)
kairux run linux       # this host's desktop
kairux run android     # physical phone (live hot reload in app.rs)

# 4. Build release without touching the device
kairux build android   # signed APK at target/android/app.apk
```

With no arguments, `kairux new` opens an interactive terminal wizard
(name, identifier, description, version and platforms; Enter accepts
the defaults).

The [official website](../kairux-web/README.md) includes a web
generator with the same form: it validates exactly like the CLI and
produces this command ready to copy, plus a scaffold download.

## Commands

### `kairux new <path> [options]`

Creates the project with its editable `kairux.toml` card (schema 2)
and only the resources of the chosen platforms; it never overwrites
an existing project.

| Option | What it does |
|---|---|
| `--id <id>` | Package identifier (default: `org.kairux.<name>`). Two or more segments like `com.ejemplo.mi_app`. |
| `--platforms <list>` | Comma list: `android`, `linux`, `windows`, `macos`/`mac` (default: android + this host's desktop). |
| `--description <text>` | App description; stored in `kairux.toml`. |
| `--app-version <X.Y.Z>` | Initial version (default: `0.0.0`). |

What it generates (full detail in the `kairux` README, "What
`kairux new` generates"): `kairux.toml`, `Cargo.toml`, `lib/main.rs`,
`lib/src/app.rs` (from `templates/`), the `assets/` skeleton, and per
platform `android/AndroidManifest.xml` + icon. Desktop
windows need no configuration file: size and density are
resolved by the native host (KCP.01H).

### `kairux migrate [path]`

Explicitly pins an existing application's framework dependency to the
canonical `0.0.2` revision (see "Migrating projects" below). It never
runs implicitly during build/run.

### `kairux build <platform>`

Builds in release. On Android it leaves the signed APK at
`target/android/app.apk` without touching the phone; on desktop, the
binary at `target/release/<app>` (only on a host of that platform,
no cross-compilation yet). Before building it derives `Cargo.toml`
and the Android manifest from `kairux.toml`: edit only that file.

### `kairux run <platform> [--serial <serial>] [--once]`

Builds with the optimized development profile (`opt-level=2`, development assertions retained) and runs, with hot reload on save. Set `KAIRUX_DEV_OPT_LEVEL=1` for faster builds or `3` for a closer-to-release performance comparison. `build` remains the fully optimized release artifact.

| Option | What it does |
|---|---|
| `--serial <serial>` | ADB serial of the physical phone (Android only). Default: `$ANDROID_SERIAL` or the only authorized device. |
| `--once` | A single pass with no file watching. |

On Android it installs and opens the app on the phone and
live-patches reloadable changes saved in `app.rs` (declared regions
and `theme.text("…")` literals); other changes ask you to restart
the command. Mobile validation is on physical devices only, never
emulators (the library's `platforms/android/` scripts enforce it).

### Platforms

`android`, `linux`, `windows`, `macos` (alias `mac`). `ios` is
recognized as a name, but there is no iOS host yet: `build`/`run ios`
answer with an explicit error. `build`/`run` only accept the
platforms listed in `platforms` of `kairux.toml`; legacy projects
without that key are not restricted.

## `KAIRUX_ROOT`

Identifies the framework checkout used at runtime for the Android
pipeline and source watching. `kairux new` generates a portable
dependency using the exact framework revision for `0.0.2`; it uses a
local path only when `KAIRUX_ROOT` is explicitly set. Resolution:

1. `$KAIRUX_ROOT`, if set (exclusive explicit local mode: if it is
   invalid, the CLI reports it instead of downloading anything).
2. Otherwise, the revision-specific resource cache for the canonical
   framework revision (`kairux-<full revision>` under
   `~/.local/share/kairux` on Linux,
   `~/Library/Application Support/kairux` on macOS, or
   `%LOCALAPPDATA%\kairux` on Windows). On first use the CLI clones
   the framework repository there and checks out the exact revision,
   verifying `HEAD`; platform resources therefore always match the
   pinned library revision. Set `KAIRUX_ROOT` only to use your own
   checkout (e.g. the development layout) instead of the cache.
   Cache reuse additionally requires a clean working tree
   (no modified tracked files, no untracked inputs, no custom
   Git hooks, `build.sh` a regular file): a matching `HEAD`
   alone never makes modified cache content executable. On
   mismatch the CLI refuses with instructions to remove the
   cache directory (tool-owned, safe to re-download) or set
   `KAIRUX_ROOT`. Explicit `KAIRUX_ROOT` checkouts are trusted
   local development trees and are not integrity-checked.

Generated Android manifests ship secure defaults
(`allowBackup="false"` with `dataExtractionRules` excluding
all cloud/device transfer, `debuggable="false"`,
`usesCleartextTraffic="false"`, no permissions, launcher
activity `exported="true"` + `singleTask` as Android
requires). `kairux build/run` only synchronizes package,
version and label from `kairux.toml`; edit
`android/AndroidManifest.xml` (and
`android/res/xml/data_extraction_rules.xml`) directly for
application-specific needs. Debug `run` builds remain
debuggable via the build script's `--debug-mode`; release
defaults are never weakened by debug builds.

At compile time, the only library dependency is
`kairux::live_layout` (live patching in `kairux run android`),
declared by an exact Git revision so `cargo install --git` works
without a mutable branch. To develop against your local checkout,
override it in
`~/.cargo/config.toml`:

```toml
paths = ["/path/to/your/kairux"]
```

### Migrating projects generated before CLI `0.0.2`

Older projects may contain an absolute `path` dependency (including a
double-escaped Windows path) pointing at the checkout used during
generation. Pin one explicitly from the application root:

```bash
kairux migrate
cargo check
```

`kairux migrate` rewrites only the `kairux` dependency entries in
`Cargo.toml` and `kairux.toml` to:

```toml
kairux = { version = "0.0.2", git = "https://github.com/kairuxdev/kairux.git", rev = "31c1440c10a6d43626f122920443e26a5c7390d2" }
```

It preserves application sources and the application version,
validates the manifest with Cargo, restores the originals when
validation fails, and leaves `Cargo.lock` to Cargo's normal workflow
(run `cargo check` and commit the resulting lockfile). Manual edits
are equivalent if you prefer them.

Keep `KAIRUX_ROOT` and the `paths` override only for local framework
development. Updating or reinstalling the CLI does not rewrite an
existing application's manifest or lockfile.

The Android development signature manages itself (key and password
outside the repo, in `~/.config/kairux/`); you don't need to define
`KAIRUX_ANDROID_KEYSTORE_PASSWORD`.

## Development

```bash
cargo run -- --help     # full binary help
cargo test              # unit tests in src/main.rs + integration tests (tests/cli.rs)
```

Repo structure:

```text
src/main.rs       the whole CLI: new / build / run + hot reload
templates/        new-project templates (app.rs, main.rs,
                  Cargo.toml.in, AndroidManifest.xml, ic_launcher.xml)
tests/cli.rs      integration: new, sync from kairux.toml, run android
```

The library does not depend on this repo; the only coupling in code
is `kairux::live_layout` (see Dependencies below).

## Dependencies

This crate depends on `kairux` by an exact Git revision only for
`kairux::live_layout` (live patching in `kairux run android`). The
rest is the Rust standard library plus invocations of `cargo`,
`adb` and the `platforms/android/` scripts of the library checkout
(detected or downloaded at runtime, see "`KAIRUX_ROOT`").

The full documentation (`new` in detail, platforms, signing, hot
reload, limitations) lives in the `kairux` repo README
(`../kairux/README.md`), section "Creating an app with the CLI". The
project's official website ([kairux.dev](https://kairux.dev)) lives
in `../kairux-web`.
