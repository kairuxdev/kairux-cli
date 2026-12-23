use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    fs::{self, OpenOptions},
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    time::{Duration, SystemTime},
};

mod doctor;
mod host;
mod probe;
mod setup;
mod sha256;

const HELP: &str = "\
Kairux

  kairux new <path> [--id <package-id>] [--platforms <list>]
                   [--description <text>] [--app-version <X.Y.Z>]
  kairux new                   Create a project interactively.
  kairux version | --version   Show the installed CLI version.
  kairux migrate [path]        Pin an existing app to the canonical
                               framework revision.
  kairux build <platform>      Build a release without installing it.
  kairux run <platform>        Run the app in development mode.
  kairux doctor [--json] [--fix] [--platform <name>]
                               Diagnose the Rust environment (read-only).
  kairux setup [--yes] [--platform <name>]
                               Install/repair the Rust toolchain.

Platforms: android, linux, ios, windows, macos (alias: mac).

Run build and run from your app root. Add --once to run without watching
for changes. Desktop builds require a matching host. iOS is reserved for
future use.

  build android   Produces a signed APK at target/android/app.apk.
  run android     Installs and opens a development APK on a physical
                  device. Use --serial or ANDROID_SERIAL to select it.
                  Use --backend auto|cpu|gpu to select the renderer.
                  Saving compatible changes in app.rs updates the running app.
  run desktop     Rebuilds and reopens the app when source files change
                  (platform: linux, windows or macos).

Select platforms with --platforms android,linux when creating an app.
The choices are recorded in kairux.toml. Add any required platform files
before enabling another platform in that file.

Set KAIRUX_ROOT to use a local framework checkout. Android development
signing stores the key and password outside the repository in
~/.config/kairux/.";

const HELP_NEW: &str = "\
kairux new

  kairux new <path> [--id <package-id>] [--platforms <list>]
                   [--description <text>] [--app-version <X.Y.Z>]
  kairux new                   Create a project interactively.

Generated applications depend on the framework by exact Git revision
(package `kairux` 0.0.2). Set KAIRUX_ROOT only to generate against an
explicit local framework checkout for development.

The application version defaults to 0.0.0 and is independent of the
CLI and framework versions.";

const HELP_BUILD: &str = "\
kairux build

  kairux build <platform>

Builds a release from the application root. Android produces a signed
APK at target/android/app.apk. Desktop platforms build on a matching
host only. iOS is not available yet.";

const HELP_RUN: &str = "\
kairux run

  kairux run <platform> [--serial <adb-serial>] [--once] [--backend auto|cpu|gpu]

Runs the app from its root. Android installs and opens a development
build on a physical device; --serial or ANDROID_SERIAL selects it.
Desktop platforms rebuild and reopen on save unless --once is given.
iOS is not available yet.";

const HELP_VERSION: &str = "\
kairux version

  kairux version | --version | -V

Prints the installed CLI package version (for example: kairux 0.0.2).";

const HELP_DOCTOR: &str = "\
kairux doctor

  kairux doctor [--json] [--fix] [--platform <name>]

Reports the host, Rust compiler, Cargo, rustup, git and
platform prerequisites without changing anything. Exit code
0 means the required Rust environment is ready; 1 means a
required component is missing, incompatible or broken.
--json prints a stable machine-readable report. --fix runs
the same authorized setup used by `kairux setup` (Rust
toolchain repair only; Android components are diagnosed,
never auto-installed).";

const HELP_SETUP: &str = "\
kairux setup

  kairux setup [--yes] [--platform <name>]

Prepares the Rust development environment. When Rust is
missing it downloads the official rustup installer for
this host from static.rust-lang.org, verifies its SHA-256
against the official checksum file, and installs the
stable toolchain (minimal profile) user-wide. Nothing is
installed without authorization: answer the prompt, or
pass --yes for noninteractive use (CI). Existing working
toolchains are never replaced. --platform android only
reports Android SDK/NDK/JDK status with official install
instructions (licenses are never accepted silently).";

const HELP_MIGRATE: &str = "\
kairux migrate

  kairux migrate [path]

Pins an existing application's kairux dependency to the canonical
framework revision recorded by this CLI. Run it from the application
root, or pass that root as [path]. It rewrites only the framework
dependency entries in Cargo.toml and kairux.toml, validates the
manifest with Cargo metadata, and leaves application sources and the
application version unchanged.";

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("kairux: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[OsString]) -> io::Result<ExitCode> {
    match args {
        [] => println!("{HELP}"),
        [help] if help == "--help" || help == "-h" || help == "help" => println!("{HELP}"),
        [help, topic] if help == "help" => {
            let text = match topic.to_str() {
                Some("new") => HELP_NEW,
                Some("build") => HELP_BUILD,
                Some("run") => HELP_RUN,
                Some("version" | "--version") => HELP_VERSION,
                Some("migrate") => HELP_MIGRATE,
                Some("doctor") => HELP_DOCTOR,
                Some("setup") => HELP_SETUP,
                Some("help" | "--help" | "-h") => HELP,
                _ => {
                    return Err(invalid(format!(
                        "Unknown help topic: {}\n\n{HELP}",
                        topic.to_string_lossy()
                    )));
                }
            };
            println!("{text}");
        }
        [command]
            if command == "version"
                || command == "--version"
                || command == "-V"
                || command == "-v" =>
        {
            println!("kairux {}", env!("CARGO_PKG_VERSION"));
        }
        [command, topic] if command == "new" && is_help_topic(topic) => println!("{HELP_NEW}"),
        [command, topic] if command == "build" && is_help_topic(topic) => {
            println!("{HELP_BUILD}")
        }
        [command, topic] if command == "run" && is_help_topic(topic) => println!("{HELP_RUN}"),
        [command, topic]
            if (command == "version" || command == "--version") && is_help_topic(topic) =>
        {
            println!("{HELP_VERSION}")
        }
        [command, topic] if command == "migrate" && is_help_topic(topic) => {
            println!("{HELP_MIGRATE}")
        }
        [command, topic] if command == "doctor" && is_help_topic(topic) => {
            println!("{HELP_DOCTOR}")
        }
        [command, topic] if command == "setup" && is_help_topic(topic) => {
            println!("{HELP_SETUP}")
        }
        [command, rest @ ..] if command == "doctor" => {
            return Ok(ExitCode::from(parse_doctor_args(rest)?));
        }
        [command, rest @ ..] if command == "setup" => {
            return Ok(ExitCode::from(parse_setup_args(rest)?));
        }
        [command] if command == "migrate" => return migrate_project(Path::new(".")),
        [command, path] if command == "migrate" => return migrate_project(Path::new(path)),
        [command] if command == "new" => {
            return interactive_new();
        }
        [command, path, rest @ ..] if command == "new" => {
            let options = parse_new_args(rest)?;
            return new_project(Path::new(path), options);
        }
        [command, platform] if command == "build" => {
            let platform = Platform::parse(platform)?;
            return build_platform(platform);
        }
        [command, platform, rest @ ..] if command == "run" => {
            let platform = Platform::parse(platform)?;
            let (serial, once, backend) = parse_run_args(rest)?;
            return run_platform(platform, serial, once, backend);
        }
        _ => return Err(invalid(format!("Invalid command\n\n{HELP}"))),
    }
    Ok(ExitCode::SUCCESS)
}

fn is_help_topic(value: &OsString) -> bool {
    value == "--help" || value == "-h" || value == "help"
}

fn parse_doctor_args(args: &[OsString]) -> io::Result<u8> {
    let mut options = doctor::DoctorOptions {
        json: false,
        fix: false,
        platform: None,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("--json") => options.json = true,
            Some("--fix") => options.fix = true,
            Some("--platform") => {
                let value = iter
                    .next()
                    .ok_or_else(|| invalid("doctor --platform needs a value"))?;
                options.platform = Some(
                    value
                        .to_str()
                        .ok_or_else(|| invalid("doctor --platform value is not UTF-8"))?
                        .to_string(),
                );
            }
            _ => {
                return Err(invalid(format!(
                    "Unknown doctor argument{}\n\n{HELP_DOCTOR}",
                    arg.to_string_lossy()
                )));
            }
        }
    }
    Ok(doctor::command(options))
}

fn parse_setup_args(args: &[OsString]) -> io::Result<u8> {
    let mut options = setup::SetupOptions {
        yes: false,
        platform: None,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("--yes") | Some("-y") => options.yes = true,
            Some("--platform") => {
                let value = iter
                    .next()
                    .ok_or_else(|| invalid("setup --platform needs a value"))?;
                options.platform = Some(
                    value
                        .to_str()
                        .ok_or_else(|| invalid("setup --platform value is not UTF-8"))?
                        .to_string(),
                );
            }
            _ => {
                return Err(invalid(format!(
                    "Unknown setup argument{}\n\n{HELP_SETUP}",
                    arg.to_string_lossy()
                )));
            }
        }
    }
    Ok(setup::run_setup(options))
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

// Canonical release contract projection (M06.2.1). The authoritative
// record is `release.toml` in the framework repository; these fields
// must match it, and the Cargo.toml dependency below pins the same
// revision for reproducibility.
const SDK_REPO_URL: &str = "https://github.com/kairuxdev/kairux.git";
const SDK_VERSION: &str = "0.0.5";
const SDK_REV: &str = "fc5b7a79fa8b8e12b2bee28a6d829ff0c052e847";
const TEMPLATE_SCHEMA: u32 = 2;

fn is_sdk_root(root: &Path) -> bool {
    root.join("platforms/android/build.sh").is_file() && root.join("Cargo.toml").is_file()
}

/// Package version declared by a local framework checkout, used only
/// for explicit local-checkout generation. Falls back to the
/// canonical contract version when the manifest cannot be read.
fn sdk_package_version(root: &Path) -> String {
    let Ok(text) = fs::read_to_string(root.join("Cargo.toml")) else {
        return SDK_VERSION.to_string();
    };
    let mut in_package = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_package = trimmed.trim_matches(|c| c == '[' || c == ']') == "package";
            continue;
        }
        if in_package
            && let Some((key, value)) = trimmed.split_once('=')
            && key.trim() == "version"
            && let Some(version) = toml_basic_string_token(value.trim())
        {
            return version;
        }
    }
    SDK_VERSION.to_string()
}

// Per-OS data directory (XDG or ~/.local/share, macOS ~/Library/
// Application Support, Windows %LOCALAPPDATA%) holding downloaded
// framework resources.
fn sdk_data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    if let Some(local) = env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(local).join("kairux"));
    }
    if let Some(xdg) = env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("kairux"));
    }
    let home = PathBuf::from(env::var_os("HOME")?);
    #[cfg(target_os = "macos")]
    {
        Some(
            home.join("Library")
                .join("Application Support")
                .join("kairux"),
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        Some(home.join(".local").join("share").join("kairux"))
    }
}

/// Revision-specific resource cache. The full revision in the
/// directory name prevents mixing platform resources from one
/// framework revision with a library pinned to another.
fn sdk_cache_root(data_dir: Option<PathBuf>) -> Option<PathBuf> {
    data_dir.map(|dir| dir.join(format!("kairux-{SDK_REV}")))
}

fn git_head_revision(root: &Path) -> Option<String> {
    let output = Command::new("git")
        .args(["-C", root.to_str()?, "rev-parse", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let revision = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!revision.is_empty()).then_some(revision)
}

/// Reads one Git config value in `root` (hardened invocation:
/// fsmonitor/pager execution vectors disabled). `None` when
/// unset or unreadable.
fn git_config_get(root: &Path, key: &str) -> Option<String> {
    // `--local` reads only the repository's own config file:
    // command-line `-c` overrides must not leak into the
    // answer (querying `core.fsmonitor` that way would
    // always read back our own injected `false`).
    let output = Command::new("git")
        .args([
            "-c",
            "core.pager=cat",
            "-C",
            root.to_str()?,
            "config",
            "--local",
            "--get",
            key,
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!value.is_empty()).then_some(value)
}

/// Integrity contract for the managed framework cache
/// (H-05, M06.9E): a matching `HEAD` alone does not prove the
/// *working tree* that will execute `build.sh` is the pinned
/// content. The cache is tool-owned (created by this CLI by
/// cloning the pinned revision), so reuse additionally
/// requires: clean `git status --porcelain` (no modified
/// tracked files, type changes/symlink swaps, or untracked
/// non-ignored inputs), no custom Git hooks (no `core.hooksPath`,
/// no `core.fsmonitor`, `.git/hooks` holding only samples), a
/// real `.git` directory, and a regular (non-symlink)
/// `platforms/android/build.sh`. Explicit `KAIRUX_ROOT`
/// checkouts are trusted local development trees and are
/// deliberately NOT subject to this check. Residual limits:
/// verification-to-execution races by a same-user writer are
/// out of scope (such a writer already has user-level code
/// execution); ignored build residue without an execution
/// role (e.g. `target/`) is not flagged. Fails closed: any
/// git error reads as unclean.
fn cache_tree_is_clean(root: &Path) -> bool {
    let Some(root_str) = root.to_str() else {
        return false;
    };
    let status = Command::new("git")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.pager=cat",
            "-C",
            root_str,
            "status",
            "--porcelain",
        ])
        .output();
    let clean_status = matches!(status, Ok(out) if out.status.success()
        && String::from_utf8_lossy(&out.stdout).trim().is_empty());
    if !clean_status {
        return false;
    }
    if git_config_get(root, "core.hooksPath").is_some()
        || git_config_get(root, "core.fsmonitor").is_some()
    {
        return false;
    }
    let Ok(git_meta) = std::fs::symlink_metadata(root.join(".git")) else {
        return false;
    };
    if !git_meta.file_type().is_dir() {
        return false;
    }
    if let Ok(entries) = std::fs::read_dir(root.join(".git").join("hooks")) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name.to_string_lossy().ends_with(".sample") {
                return false;
            }
        }
    }
    let build_sh = root.join("platforms/android/build.sh");
    match std::fs::symlink_metadata(&build_sh) {
        Ok(meta) => meta.file_type().is_file(),
        Err(_) => false,
    }
}

fn run_git_download(args: &[&str]) -> io::Result<ExitCode> {
    let status = Command::new("git").args(args).status().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Git is required to download Kairux revision {SDK_REV} from {SDK_REPO_URL}: {error}. Install Git or set KAIRUX_ROOT to a local checkout."),
        )
    })?;
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Resolves framework platform resources. Explicit `KAIRUX_ROOT` is
/// the only local-checkout mode; otherwise resources come from the
/// revision-specific cache for the canonical framework revision.
fn sdk_root() -> io::Result<PathBuf> {
    let env_root = env::var_os("KAIRUX_ROOT").map(PathBuf::from);
    if let Some(root) = &env_root
        && is_sdk_root(root)
    {
        return root.canonicalize().map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Could not find Kairux at {}: {error}", root.display()),
            )
        });
    }
    // Explicit but invalid KAIRUX_ROOT: report it, download nothing.
    if let Some(root) = &env_root {
        return Err(match root.canonicalize() {
            Err(error) => io::Error::new(
                error.kind(),
                format!("Could not find Kairux at {}: {error}", root.display()),
            ),
            Ok(_) => invalid(format!(
                "KAIRUX_ROOT must point to a Kairux checkout: {}",
                root.display()
            )),
        });
    }
    let Some(cache) = sdk_cache_root(sdk_data_dir()) else {
        return Err(invalid(
            "No Kairux data directory found. Set KAIRUX_ROOT to a local checkout.",
        ));
    };
    if cache.exists() {
        if is_sdk_root(&cache) && git_head_revision(&cache).as_deref() == Some(SDK_REV) {
            if cache_tree_is_clean(&cache) {
                return cache.canonicalize().map_err(|error| {
                    io::Error::new(
                        error.kind(),
                        format!("Could not find Kairux at {}: {error}", cache.display()),
                    )
                });
            }
            return Err(invalid(format!(
                "The Kairux resource cache at {} matches revision {SDK_REV} at HEAD but its working tree was modified or contains unexpected files, so it will not be executed. Remove that directory to re-download it, or set KAIRUX_ROOT to a local checkout.",
                cache.display()
            )));
        }
        return Err(invalid(format!(
            "The Kairux resource cache at {} does not contain revision {SDK_REV}. Set KAIRUX_ROOT or remove that directory.",
            cache.display()
        )));
    }
    if let Some(parent) = cache.parent() {
        fs::create_dir_all(parent)?;
    }
    eprintln!(
        "kairux: Downloading Kairux framework revision {} to {}",
        &SDK_REV[..12],
        cache.display()
    );
    let cloned = run_git_download(&[
        "clone",
        "--no-checkout",
        SDK_REPO_URL,
        &cache.to_string_lossy(),
    ])?;
    let checked_out = if cloned == ExitCode::SUCCESS {
        run_git_download(&[
            "-C",
            &cache.to_string_lossy(),
            "checkout",
            "--detach",
            SDK_REV,
        ])?
    } else {
        ExitCode::FAILURE
    };
    if checked_out != ExitCode::SUCCESS {
        let _ = fs::remove_dir_all(&cache);
        return Err(invalid(format!(
            "Could not download Kairux revision {SDK_REV} from {SDK_REPO_URL}. Check your connection, verify that the revision is published, or set KAIRUX_ROOT to a local checkout."
        )));
    }
    if !is_sdk_root(&cache)
        || git_head_revision(&cache).as_deref() != Some(SDK_REV)
        || !cache_tree_is_clean(&cache)
    {
        return Err(invalid(format!(
            "The download at {} is not Kairux revision {SDK_REV}",
            cache.display()
        )));
    }
    cache.canonicalize().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Could not find Kairux at {}: {error}", cache.display()),
        )
    })
}

/// Framework tree watched by desktop hot reload. Only an explicit
/// local checkout is watched: a pinned Git dependency is immutable
/// for its revision, so desktop runs never need the resource tree.
fn watched_sdk_root() -> io::Result<Option<PathBuf>> {
    if env::var_os("KAIRUX_ROOT").is_some() {
        Ok(Some(sdk_root()?))
    } else {
        Ok(None)
    }
}

const PLATFORM_OPTIONS: [Platform; 5] = [
    Platform::Android,
    Platform::Linux,
    Platform::Ios,
    Platform::Windows,
    Platform::Macos,
];

fn prompt_line(label: &str) -> io::Result<String> {
    print!("{label}");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// Parses an interactive platform selection: list numbers (`1`),
/// names (`android`, alias `mac`) or a mix, separated by commas or
/// spaces. Empty means the defaults.
fn parse_platform_selection(input: &str, defaults: &[Platform]) -> io::Result<Vec<Platform>> {
    if input.trim().is_empty() {
        return Ok(defaults.to_vec());
    }
    let mut selected = Vec::new();
    for token in input.split(|c: char| c == ',' || c.is_whitespace()) {
        if token.is_empty() {
            continue;
        }
        let platform = if let Ok(number) = token.parse::<usize>() {
            PLATFORM_OPTIONS
                .get(number.wrapping_sub(1))
                .copied()
                .ok_or_else(|| {
                    invalid(format!(
                        "Platform number out of range: {number} (choose 1–{})",
                        PLATFORM_OPTIONS.len()
                    ))
                })?
        } else {
            Platform::parse(&OsString::from(token))?
        };
        if !selected.contains(&platform) {
            selected.push(platform);
        }
    }
    if selected.is_empty() {
        return Err(invalid("Select at least one platform by number or name"));
    }
    Ok(selected)
}

/// Project creation options (flags or interactive wizard).
struct NewOptions {
    id: Option<String>,
    platforms: Vec<Platform>,
    description: String,
    app_version: String,
}

/// `kairux new` without arguments: a clean interactive wizard. It
/// asks for the project name, package ID, description, version and
/// platforms; Enter accepts the default at each step and invalid
/// entries are asked again. Without a terminal (scripts/CI) it fails
/// with usage instead of waiting for input.
fn interactive_new() -> io::Result<ExitCode> {
    if !io::stdin().is_terminal() {
        return Err(invalid(
            "kairux new without arguments requires a terminal. \
             For scripts, use kairux new <path> [--id <package-id>] [--platforms <list>].",
        ));
    }

    println!("Create a Kairux project (Ctrl+C to cancel).\n");

    let name = loop {
        let input = prompt_line("Project name [my-app]: ")?;
        let candidate = if input.is_empty() {
            "my-app"
        } else {
            input.as_str()
        };
        if project_name_is_valid(candidate) {
            break candidate.to_string();
        }
        eprintln!(
            "kairux: Invalid project name '{candidate}'. Start with a lowercase ASCII letter and use only lowercase ASCII letters, digits, hyphens or underscores."
        );
    };

    let default_id = format!("org.kairux.{}", name.replace('-', "_"));
    let id = loop {
        let input = prompt_line(&format!("Package ID [{default_id}]: "))?;
        let candidate = if input.is_empty() {
            default_id.clone()
        } else {
            input
        };
        if package_id_is_valid(&candidate) {
            break candidate;
        }
        eprintln!(
            "kairux: Invalid package ID '{candidate}'. Use at least two segments, such as com.example.my_app."
        );
    };

    let description = prompt_line("Project description (Enter to skip): ")?;

    let app_version = loop {
        let input = prompt_line("App version [0.0.0]: ")?;
        let candidate = if input.is_empty() {
            "0.0.0"
        } else {
            input.as_str()
        };
        if app_version_is_valid(candidate) {
            break candidate.to_string();
        }
        eprintln!("kairux: Invalid version '{candidate}'. Use X.Y.Z, such as 0.0.0.");
    };

    let defaults = default_platforms();
    println!("\nAvailable platforms:");
    for (index, platform) in PLATFORM_OPTIONS.iter().enumerate() {
        let mark = if defaults.contains(platform) {
            " (default)"
        } else {
            ""
        };
        println!("  {}. {}{mark}", index + 1, platform.as_str());
    }
    let platforms = loop {
        let input = prompt_line(&format!(
            "\nSelect platforms (comma-separated numbers or names) [{}]: ",
            format_platform_list(&defaults)
        ))?;
        match parse_platform_selection(&input, &defaults) {
            Ok(platforms) => break platforms,
            Err(error) => eprintln!("kairux: {error}"),
        }
    };

    new_project(
        Path::new(&name),
        NewOptions {
            id: Some(id),
            platforms,
            description,
            app_version,
        },
    )
}

/// Parses `kairux new` options: `--id <package-id>`,
/// `--platforms <android,linux,...>` (repeatable),
/// `--description <text>` and `--app-version <X.Y.Z>`, in any order.
/// Without `--platforms`, the default is Android plus this host's
/// desktop platform; the default app version is `0.0.0` and the
/// description is empty.
fn parse_new_args(args: &[OsString]) -> io::Result<NewOptions> {
    let mut id = None;
    let mut platforms: Vec<Platform> = Vec::new();
    let mut description = String::new();
    let mut app_version = "0.0.0".to_string();
    let mut index = 0;
    while index < args.len() {
        let flag = &args[index];
        if flag == "--id" {
            let value = args
                .get(index + 1)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| invalid("--id requires a package ID"))?;
            id = Some(
                value
                    .to_str()
                    .ok_or_else(|| invalid("Invalid package ID"))?
                    .to_string(),
            );
            index += 2;
        } else if flag == "--platforms" {
            let value = args
                .get(index + 1)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| invalid("--platforms requires a list such as android,linux"))?;
            let value = value
                .to_str()
                .ok_or_else(|| invalid("Invalid platform list"))?;
            for platform in parse_platform_list(value)? {
                if !platforms.contains(&platform) {
                    platforms.push(platform);
                }
            }
            index += 2;
        } else if flag == "--description" {
            let value = args
                .get(index + 1)
                .ok_or_else(|| invalid("--description requires text"))?;
            description = value
                .to_str()
                .ok_or_else(|| invalid("Invalid description"))?
                .to_string();
            index += 2;
        } else if flag == "--app-version" {
            let value = args
                .get(index + 1)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| invalid("--app-version requires a version such as 0.0.0"))?;
            app_version = value
                .to_str()
                .ok_or_else(|| invalid("Invalid app version"))?
                .to_string();
            index += 2;
        } else {
            return Err(invalid(format!(
                "Unknown option for new: {}\n\n{HELP}",
                flag.to_string_lossy()
            )));
        }
    }
    if platforms.is_empty() {
        platforms = default_platforms();
    }
    Ok(NewOptions {
        id,
        platforms,
        description,
        app_version,
    })
}

/// App version `X.Y.Z` with numeric components (such as `0.0.0`).
fn app_version_is_valid(version: &str) -> bool {
    let mut parts = version.split('.');
    (0..3).all(|_| {
        parts
            .next()
            .is_some_and(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    }) && parts.next().is_none()
}

/// Decodes one TOML basic string token (`"..."`) at the start of
/// `value`, resolving the standard escapes exactly once. Returns
/// `None` for an unterminated or malformed token.
fn toml_basic_string_token(value: &str) -> Option<String> {
    let mut chars = value.trim_start().chars();
    if chars.next() != Some('"') {
        return None;
    }
    let mut decoded = String::new();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(decoded),
            '\\' => match chars.next()? {
                '"' => decoded.push('"'),
                '\\' => decoded.push('\\'),
                'n' => decoded.push('\n'),
                'r' => decoded.push('\r'),
                't' => decoded.push('\t'),
                'b' => decoded.push('\u{0008}'),
                'f' => decoded.push('\u{000C}'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    decoded.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                }
                'U' => {
                    let hex: String = chars.by_ref().take(8).collect();
                    decoded.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                }
                _ => return None,
            },
            ch => decoded.push(ch),
        }
    }
    None
}

/// Escapes text as a TOML basic string (`"..."`), exactly once.
fn toml_string(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    for ch in value.chars() {
        match ch {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            c if c.is_control() => escaped.push_str(&format!("\\u{:04X}", c as u32)),
            c => escaped.push(c),
        }
    }
    escaped.push('"');
    escaped
}

/// Convierte `android,linux,mac` en plataformas (alias admitidos,
/// duplicados eliminados, orden conservado).
fn parse_platform_list(value: &str) -> io::Result<Vec<Platform>> {
    let mut platforms = Vec::new();
    for part in value.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err(invalid(
                "Invalid platform list. Use android,linux with no empty entries.",
            ));
        }
        let platform = Platform::parse(&OsString::from(part))?;
        if !platforms.contains(&platform) {
            platforms.push(platform);
        }
    }
    if platforms.is_empty() {
        return Err(invalid(
            "Invalid platform list. Use a list such as android,linux.",
        ));
    }
    Ok(platforms)
}

/// Default platforms for a new project: Android plus this host's
/// desktop platform, if it has one.
fn default_platforms() -> Vec<Platform> {
    let mut platforms = vec![Platform::Android];
    if let Some(host) = Platform::host() {
        platforms.push(host);
    }
    platforms
}

fn format_platform_list(platforms: &[Platform]) -> String {
    platforms
        .iter()
        .map(|platform| platform.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The portable dependency written by generation and migration:
/// framework package version plus the exact canonical revision.
fn canonical_framework_dependency() -> String {
    format!(
        "kairux = {{ version = \"{SDK_VERSION}\", git = \"{SDK_REPO_URL}\", rev = \"{SDK_REV}\" }}"
    )
}

/// Serializes a filesystem path as a TOML basic string exactly once.
/// Windows extended-length prefixes produced by canonicalization are
/// removed first (`\\?\C:\...` becomes `C:\...`; `\\?\UNC\server\...`
/// becomes `\\server\...`) so Cargo receives an ordinary native path
/// with drive letters, spaces and Unicode intact.
fn toml_path_value(path: &Path) -> io::Result<String> {
    let text = path
        .to_str()
        .ok_or_else(|| invalid("The Kairux path must be valid UTF-8"))?;
    Ok(toml_string(&strip_windows_extended_prefix(text)))
}

fn strip_windows_extended_prefix(text: &str) -> String {
    for (prefix, replacement) in [
        (r"\\?\UNC\", r"\\"),
        (r"\\?\", ""),
        ("//?/UNC/", "//"),
        ("//?/", ""),
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            return format!("{replacement}{rest}");
        }
    }
    text.to_string()
}

/// Validates a generated or migrated manifest with Cargo itself.
/// `--no-deps --offline` parses the workspace manifest without
/// downloading the pinned framework tree; full dependency resolution
/// and template compilation are verified by `cargo check`.
fn validate_project_manifest(project: &Path) -> io::Result<()> {
    let output = Command::new(probe::cargo_program())
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .current_dir(project)
        .output()
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "Could not run Cargo to validate {}: {error}",
                    project.display()
                ),
            )
        })?;
    if output.status.success() {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "Cargo rejected the project manifest in {}: {}",
        project.display(),
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

fn new_project(path: &Path, options: NewOptions) -> io::Result<ExitCode> {
    // Environment preflight (KCLI.1 §23): cargo is needed
    // to validate the manifest, git to fetch the pinned
    // framework. Declining setup exits cleanly with code 3.
    if let Err(code) = setup::preflight_cargo("new") {
        return Ok(ExitCode::from(code));
    }
    if let Err(code) = setup::preflight_git("new") {
        return Ok(ExitCode::from(code));
    }
    let name = path.file_name().and_then(|part| part.to_str())
        .filter(|name| project_name_is_valid(name))
        .ok_or_else(|| invalid("Use a name such as my-app. Start with a lowercase ASCII letter and use only lowercase ASCII letters, digits, hyphens or underscores."))?;
    let default_id = format!("org.kairux.{}", name.replace('-', "_"));
    let id = options.id.as_deref().unwrap_or(&default_id);
    if !package_id_is_valid(id) {
        return Err(invalid(
            "The package ID needs at least two segments, such as com.example.my_app. Start each segment with an ASCII letter and use only letters, digits or underscores.",
        ));
    }
    if !app_version_is_valid(&options.app_version) {
        return Err(invalid(format!(
            "Invalid app version '{}'. Use X.Y.Z, such as 0.0.0.",
            options.app_version
        )));
    }
    let platforms = &options.platforms;
    let android_enabled = platforms.contains(&Platform::Android);
    let title = display_name(name);
    let local_dependency = env::var_os("KAIRUX_ROOT").map(PathBuf::from);
    let dependency = match local_dependency {
        Some(_) => {
            let sdk = sdk_root()?;
            format!(
                "kairux = {{ version = \"{}\", path = {} }}",
                sdk_package_version(&sdk),
                toml_path_value(&sdk)?
            )
        }
        None => canonical_framework_dependency(),
    };
    let cargo = include_str!("../templates/Cargo.toml.in")
        .replace("__NAME__", name)
        .replace("__VERSION__", &options.app_version)
        .replace("__KAIRUX_DEPENDENCY__", &dependency);
    // KCP.01H: generated applications carry preference-only
    // configuration; no desktop platform file is generated.
    // Native hosts resolve actual surface size and density.
    let app = include_str!("../templates/app.rs").replace("__TITLE__", &title);
    let app_rc = include_str!("../templates/app.rc").replace("__TITLE__", &title);
    let manifest = include_str!("../templates/AndroidManifest.xml")
        .replace("__ID__", id)
        .replace("__TITLE__", &title)
        .replace("__VERSION__", &options.app_version);
    // Base project configuration: application identity, enabled platforms,
    // package metadata and assets. `build`/`run` respect `platforms`.
    // Android packaging metadata is kept in the platform section.
    let android_section = if android_enabled {
        "\n[android]\nversion_code = 1\n"
    } else {
        ""
    };
    let platforms_toml = platforms
        .iter()
        .map(|platform| format!("\"{}\"", platform.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    let project_config = format!(
        "# Base project configuration generated by `kairux new`.\n\
         # Application data, enabled platforms, package metadata and assets.\n\
         # Edit this file; `kairux build/run <platform>` only accepts\n\
         # platforms listed in `platforms`.\n\
         schema = {template_schema}\n\
         platforms = [{platforms_toml}]\n\
         \n\
         [app]\n\
         name = {name_toml}\n\
         title = {title_toml}\n\
         package = {package_toml}\n\
         version = {version_toml}\n\
         description = {description_toml}\n\
         {android_section}\
         [packages]\n\
         # Packages used by the project (the same dependency declared in\n\
         # Cargo.toml). The default is pinned to an exact Git revision;\n\
         # KAIRUX_ROOT enables explicit local-checkout mode only.\n\
          {dependency}\n\
         \n\
         [assets]\n\
         # Application assets: fonts, images, icons and logo.\n\
         # The project creates these directories for your files\n\
         # (for example, a font in `fonts/` or the logo at `icons/logo.svg`).\n\
         root = \"assets\"\n\
         fonts = \"assets/fonts\"\n\
         images = \"assets/images\"\n\
         icons = \"assets/icons\"\n\
         logo = \"assets/icons/logo.svg\"\n",
        name_toml = toml_string(name),
        title_toml = toml_string(&title),
        package_toml = toml_string(id),
        version_toml = toml_string(&options.app_version),
        description_toml = toml_string(&options.description),
        dependency = dependency,
        template_schema = TEMPLATE_SCHEMA,
    );

    // Only resources for enabled platforms are generated: drawing, logic
    // and the initial title live in code (lib/src/app.rs). Desktop
    // windows need no platform configuration file (KCP.01H).
    let mut files: Vec<(&str, String)> = vec![
        (".gitignore", "target/\n".to_string()),
        ("kairux.toml", project_config),
        ("Cargo.toml", cargo),
        (
            "lib/main.rs",
            include_str!("../templates/main.rs").to_string(),
        ),
        ("lib/src/app.rs", app),
        ("app.rc", app_rc),
        // Asset skeleton declared in kairux.toml (fonts, images, icons/logo).
        ("assets/fonts/.gitkeep", String::new()),
        ("assets/images/.gitkeep", String::new()),
        ("assets/icons/.gitkeep", String::new()),
    ];
    if android_enabled {
        files.push(("android/AndroidManifest.xml", manifest));
        files.push((
            "android/res/drawable/ic_launcher.xml",
            include_str!("../templates/ic_launcher.xml").to_string(),
        ));
        files.push((
            "android/res/xml/data_extraction_rules.xml",
            include_str!("../templates/data_extraction_rules.xml").to_string(),
        ));
    }

    fs::create_dir(path).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Could not create {}: {error}", path.display()),
        )
    })?;
    for (relative, content) in &files {
        let file = path.join(relative);
        fs::create_dir_all(file.parent().expect("file inside the project"))?;
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(file)?
            .write_all(content.as_bytes())?;
    }
    validate_project_manifest(path)?;
    println!("Project created at {}", path.display());
    println!("  name: {name}");
    println!("  package ID: {id}");
    println!("  version: {}", options.app_version);
    if !options.description.is_empty() {
        println!("  description: {}", options.description);
    }
    println!("  platforms: {}", format_platform_list(platforms));
    println!("  configuration: kairux.toml");
    Ok(ExitCode::SUCCESS)
}

fn project_name_is_valid(name: &str) -> bool {
    name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
}

fn package_id_is_valid(id: &str) -> bool {
    id.contains('.')
        && id.split('.').all(|part| {
            let mut bytes = part.bytes();
            bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
                && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
}

fn display_name(name: &str) -> String {
    name.split(['-', '_'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let (initial, rest) = word.split_at(1);
            format!("{}{rest}", initial.to_ascii_uppercase())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Pins an existing application's framework dependency to the
/// canonical revision. Only the `kairux` entries in `Cargo.toml` and
/// `kairux.toml` change; application sources, application version and
/// `Cargo.lock` are left for the developer's normal Cargo workflow.
/// Originals are restored if Cargo rejects the migrated manifest.
fn migrate_project(project: &Path) -> io::Result<ExitCode> {
    if let Err(code) = setup::preflight_cargo("migrate") {
        return Ok(ExitCode::from(code));
    }
    let cargo_path = project.join("Cargo.toml");
    if !cargo_path.is_file() {
        return Err(invalid(format!(
            "No Cargo.toml found in {}. Run `kairux migrate` from an application root or pass that root as an argument.",
            project.display()
        )));
    }
    let cargo_original = fs::read_to_string(&cargo_path)
        .map_err(|error| invalid(format!("Could not read {}: {error}", cargo_path.display())))?;
    let cargo_updated = replace_dependency_entry(&cargo_original, "dependencies", true);
    let config_path = project.join("kairux.toml");
    let config_original = if config_path.is_file() {
        Some(fs::read_to_string(&config_path).map_err(|error| {
            invalid(format!("Could not read {}: {error}", config_path.display()))
        })?)
    } else {
        None
    };
    let config_updated = config_original
        .as_ref()
        .map(|text| replace_dependency_entry(text, "packages", false));

    if cargo_updated == cargo_original && config_updated.as_ref() == config_original.as_ref() {
        validate_project_manifest(project)?;
        println!(
            "Framework dependency already pinned to kairux {SDK_VERSION} revision {}",
            &SDK_REV[..12]
        );
        return Ok(ExitCode::SUCCESS);
    }

    fs::write(&cargo_path, &cargo_updated)
        .map_err(|error| invalid(format!("Could not write {}: {error}", cargo_path.display())))?;
    if let (Some(path), Some(updated)) = (
        &config_path.is_file().then_some(&config_path),
        &config_updated,
    ) && Some(updated.as_str()) != config_original.as_deref()
    {
        fs::write(path, updated)
            .map_err(|error| invalid(format!("Could not write {}: {error}", path.display())))?;
    }
    if let Err(error) = validate_project_manifest(project) {
        let _ = fs::write(&cargo_path, &cargo_original);
        if let (Some(original), Some(path)) = (
            &config_original,
            config_path.is_file().then_some(&config_path),
        ) {
            let _ = fs::write(path, original);
        }
        return Err(invalid(format!(
            "Migration was rolled back. Cargo rejected the migrated manifest: {error}"
        )));
    }
    println!(
        "Migrated the kairux dependency to version {SDK_VERSION} at revision {}",
        &SDK_REV[..12]
    );
    println!("Run `cargo check` in the application and commit the resulting Cargo.lock.");
    Ok(ExitCode::SUCCESS)
}

/// Replaces (or inserts) the `kairux` entry inside one TOML section
/// with the canonical dependency, preserving any declared features.
fn replace_dependency_entry(text: &str, section_name: &str, create_section: bool) -> String {
    let mut section = String::new();
    let mut output: Vec<String> = Vec::new();
    let mut replaced = false;
    let mut section_header: Option<usize> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_string();
            if section == section_name {
                section_header = Some(output.len());
            }
            output.push(line.to_string());
            continue;
        }
        let key = trimmed.split_once('=').map(|(key, _)| key.trim());
        if section == section_name && key == Some("kairux") && !replaced {
            let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
            output.push(format!(
                "{indent}{}",
                dependency_with_existing_features(line, &canonical_framework_dependency())
            ));
            replaced = true;
        } else {
            output.push(line.to_string());
        }
    }
    if !replaced {
        let canonical = canonical_framework_dependency();
        match section_header {
            Some(header) => output.insert(header + 1, canonical),
            None if create_section => {
                output.push(format!("[{section_name}]"));
                output.push(canonical);
            }
            None => {}
        }
    }
    let mut updated = output.join("\n");
    if text.ends_with('\n') || !updated.is_empty() {
        updated.push('\n');
    }
    updated
}

fn dependency_with_existing_features(line: &str, canonical: &str) -> String {
    let Some(start) = line.find("features") else {
        return canonical.to_string();
    };
    let Some(eq) = line[start..].find('=') else {
        return canonical.to_string();
    };
    let value_start = start + eq + 1;
    let Some(close) = line[value_start..].find(']') else {
        return canonical.to_string();
    };
    let features = line[value_start..=value_start + close].trim();
    format!(
        "{}, features = {} }}",
        canonical.trim_end_matches('}').trim_end(),
        features
    )
}

/// Target platforms for `build`/`run`. Android uses its own host and
/// pipeline; linux/windows/macos use the desktop host compiled natively
/// on this host; ios has no host yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Platform {
    Android,
    Linux,
    Ios,
    Windows,
    Macos,
}

impl Platform {
    fn parse(value: &OsString) -> io::Result<Self> {
        match value.to_str() {
            Some("android") => Ok(Self::Android),
            Some("linux") => Ok(Self::Linux),
            Some("ios") => Ok(Self::Ios),
            Some("windows") => Ok(Self::Windows),
            Some("macos" | "mac") => Ok(Self::Macos),
            _ => Err(invalid(format!(
                "Unknown platform: '{}'. Available platforms: android, linux, ios, windows, macos (alias mac)",
                value.to_string_lossy()
            ))),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Linux => "linux",
            Self::Ios => "ios",
            Self::Windows => "windows",
            Self::Macos => "macos",
        }
    }

    /// Host platform where this CLI runs, if it has a desktop host or
    /// its own pipeline.
    fn host() -> Option<Self> {
        if cfg!(target_os = "linux") {
            Some(Self::Linux)
        } else if cfg!(target_os = "macos") {
            Some(Self::Macos)
        } else if cfg!(target_os = "windows") {
            Some(Self::Windows)
        } else {
            None
        }
    }

    fn host_name() -> String {
        Self::host()
            .map(|platform| platform.as_str().to_string())
            .unwrap_or_else(|| std::env::consts::OS.to_string())
    }
}

fn build_platform(platform: Platform) -> io::Result<ExitCode> {
    if let Err(code) = setup::preflight_cargo("build") {
        return Ok(ExitCode::from(code));
    }
    let project = env::current_dir()?;
    require_platform_enabled(&project, platform)?;
    validate_project(&project, platform)?;
    match platform {
        Platform::Android => {
            sync_from_config(&project, Platform::Android)?;
            let sdk = sdk_root()?;
            invoke_build(&sdk, &project, "project", None)
        }
        Platform::Ios => Err(invalid(
            "The ios platform is not available yet. The iOS host is pending (platforms/ios).",
        )),
        desktop => desktop_build(&project, desktop),
    }
}

fn run_platform(
    platform: Platform,
    serial: Option<OsString>,
    once: bool,
    backend: Option<String>,
) -> io::Result<ExitCode> {
    if let Err(code) = setup::preflight_cargo("run") {
        return Ok(ExitCode::from(code));
    }
    let project = env::current_dir()?;
    require_platform_enabled(&project, platform)?;
    validate_project(&project, platform)?;
    match platform {
        Platform::Android => {
            let serial = serial
                .or_else(|| env::var_os("ANDROID_SERIAL"))
                .unwrap_or_default();
            sync_from_config(&project, Platform::Android)?;
            let sdk = sdk_root()?;
            android_run(&sdk, &project, &serial, once, backend.as_deref())
        }
        Platform::Ios => Err(invalid(
            "The ios platform is not available yet. The iOS host is pending (platforms/ios).",
        )),
        desktop => {
            if serial.is_some() {
                return Err(invalid(
                    "--serial applies only to run android and selects a physical device",
                ));
            }
            if backend.is_some() {
                return Err(invalid("--backend applies only to run android"));
            }
            desktop_run(&project, desktop, once)
        }
    }
}

/// Parses `run <platform>` options: `--serial <serial>` (Android
/// only), `--once` and `--backend auto|cpu|gpu` (Android only), in
/// any order. Returns the serial only when passed explicitly with
/// `--serial`.
fn parse_run_args(args: &[OsString]) -> io::Result<(Option<OsString>, bool, Option<String>)> {
    let mut serial = None;
    let mut once = false;
    let mut backend = None;
    let mut index = 0;
    while index < args.len() {
        let flag = &args[index];
        if flag == "--serial" {
            let value = args
                .get(index + 1)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| invalid("--serial requires an ADB device serial"))?;
            serial = Some(value.clone());
            index += 2;
        } else if flag == "--once" {
            once = true;
            index += 1;
        } else if flag == "--backend" {
            let value = args
                .get(index + 1)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| invalid("--backend requires auto, cpu or gpu"))?;
            let value = value.to_string_lossy().into_owned();
            if !matches!(value.as_str(), "auto" | "cpu" | "gpu") {
                return Err(invalid(format!(
                    "--backend accepts auto, cpu or gpu (received: {value})"
                )));
            }
            backend = Some(value);
            index += 2;
        } else {
            return Err(invalid(format!(
                "Unknown option for run: {}\n\n{HELP}",
                flag.to_string_lossy()
            )));
        }
    }
    Ok((serial, once, backend))
}

/// Base project configuration (`kairux.toml`): project data
/// (identity, platforms, packages, assets) and per-platform packaging
/// (`[android] version_code`). It contains no rendering, drawing or
/// screen logic: that lives in application code (`lib/src/app.rs`).
/// The desktop window itself is resolved by the native host
/// from the actual surface (no platform window file, KCP.01H).
/// Derived packaging files (Cargo.toml,
/// Android manifest) are synchronized from here on each build/run.
#[derive(Debug, Default)]
struct ProjectConfig {
    platforms: Vec<Platform>,
    name: Option<String>,
    title: Option<String>,
    package: Option<String>,
    version: Option<String>,
    #[allow(dead_code)]
    description: Option<String>,
    kairux_path: Option<String>,
    android_version_code: Option<String>,
}

/// Reads `kairux.toml` when present (older projects without it yield
/// `None`, with no restriction or synchronization). Minimal parser,
/// no dependencies.
fn read_project_config(project: &Path) -> io::Result<Option<ProjectConfig>> {
    let path = project.join("kairux.toml");
    if !path.is_file() {
        return Ok(None);
    }
    let text = fs::read_to_string(&path)
        .map_err(|error| invalid(format!("Could not read {}: {error}", path.display())))?;
    let mut config = ProjectConfig::default();
    let mut section = String::new();
    let mut platforms_found = false;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            section = line
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_string();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match (section.as_str(), key) {
            (_, "platforms") => {
                let (Some(start), Some(end)) = (value.find('['), value.rfind(']')) else {
                    return Err(invalid(
                        "kairux.toml: platforms must be an array such as [\"android\", \"linux\"]",
                    ));
                };
                platforms_found = true;
                config.platforms.clear();
                for (index, token) in value[start + 1..end].split('"').enumerate() {
                    if index % 2 == 1 && !token.is_empty() {
                        let parsed = Platform::parse(&OsString::from(token)).map_err(|_| {
                            invalid(format!(
                                "kairux.toml: Invalid platform '{token}' in platforms (expected android, linux, ios, windows or macos)"
                            ))
                        })?;
                        if !config.platforms.contains(&parsed) {
                            config.platforms.push(parsed);
                        }
                    }
                }
            }
            ("app", "name") => config.name = Some(toml_unquote(value)),
            ("app", "title") => config.title = Some(toml_unquote(value)),
            ("app", "package") => config.package = Some(toml_unquote(value)),
            ("app", "version") => config.version = Some(toml_unquote(value)),
            ("app", "description") => config.description = Some(toml_unquote(value)),
            ("packages", "kairux") => config.kairux_path = quoted_after_key(value, "path"),
            ("android", "version_code") => config.android_version_code = Some(raw_value(value)),
            _ => {}
        }
    }
    if !platforms_found {
        return Err(invalid(
            "kairux.toml is missing the platforms key. For example, set platforms = [\"android\", \"linux\"]",
        ));
    }
    Ok(Some(config))
}

fn toml_unquote(raw: &str) -> String {
    let raw = raw.trim();
    if let Some(quoted) = raw.strip_prefix('"') {
        let mut value = String::new();
        let mut chars = quoted.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '"' => break,
                '\\' => match chars.next() {
                    Some('n') => value.push('\n'),
                    Some('t') => value.push('\t'),
                    Some(other) => value.push(other),
                    None => break,
                },
                other => value.push(other),
            }
        }
        value
    } else {
        raw_value(raw)
    }
}

fn raw_value(raw: &str) -> String {
    raw.split('#').next().unwrap_or(raw).trim().to_string()
}

/// Reads a TOML basic-string value after `key`, decoding escapes
/// exactly once (so a legacy `"C:\\Users\\sdk"` yields `C:\Users\sdk`
/// and is re-encoded once when synchronized back).
fn quoted_after_key(value: &str, key: &str) -> Option<String> {
    let start = value.find(key)?;
    let rest = value[start..].split_once('=')?.1;
    toml_basic_string_token(rest)
}

fn require_platform_enabled(project: &Path, platform: Platform) -> io::Result<()> {
    let Some(config) = read_project_config(project)? else {
        return Ok(());
    };
    if config.platforms.contains(&platform) {
        return Ok(());
    }
    let list = if config.platforms.is_empty() {
        "none".to_string()
    } else {
        format_platform_list(&config.platforms)
    };
    Err(invalid(format!(
        "Platform {} is not enabled for this project (enabled in kairux.toml: {list}). Add its platform files and list it in kairux.toml.",
        platform.as_str()
    )))
}

/// Derives configuration files from `kairux.toml` before building:
/// `Cargo.toml` (name, version, binary and the `kairux` dependency)
/// and, on Android, the manifest (package, `versionName`, label). The
/// developer edits only `kairux.toml`; these files are derived.
fn sync_from_config(project: &Path, platform: Platform) -> io::Result<()> {
    let Some(config) = read_project_config(project)? else {
        return Ok(());
    };
    if let Some(name) = &config.name
        && !project_name_is_valid(name)
    {
        return Err(invalid(format!(
            "kairux.toml: Invalid app name '{name}' in [app] name (use lowercase letters, digits, hyphens or underscores)"
        )));
    }
    if let Some(version) = &config.version
        && !app_version_is_valid(version)
    {
        return Err(invalid(format!(
            "kairux.toml: Invalid version '{version}' in [app] version (use X.Y.Z, such as 0.0.0)"
        )));
    }
    if let Some(package) = &config.package
        && !package_id_is_valid(package)
    {
        return Err(invalid(format!(
            "kairux.toml: Invalid package ID '{package}' in [app] package (use a value such as com.example.my_app)"
        )));
    }
    if let Some(code) = &config.android_version_code
        && !matches!(code.parse::<u32>(), Ok(code) if code > 0)
    {
        return Err(invalid(format!(
            "kairux.toml: Invalid version_code '{code}' in [android] version_code (expected a positive integer)"
        )));
    }
    sync_cargo_toml(project, &config)?;
    if platform == Platform::Android {
        sync_android_manifest(project, &config)?;
    }
    Ok(())
}

fn sync_cargo_toml(project: &Path, config: &ProjectConfig) -> io::Result<()> {
    let path = project.join("Cargo.toml");
    if !path.is_file() {
        return Ok(());
    }
    let original = fs::read_to_string(&path)
        .map_err(|error| invalid(format!("Could not read {}: {error}", path.display())))?;
    let mut section = String::new();
    let mut output: Vec<String> = Vec::new();
    for line in original.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_string();
            output.push(line.to_string());
            continue;
        }
        let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
        let key = trimmed
            .split_once('=')
            .map(|(key, _)| key.trim())
            .unwrap_or("");
        let replacement = match (section.as_str(), key) {
            ("package", "name") => config
                .name
                .as_ref()
                .map(|name| format!("{indent}name = {}", toml_string(name))),
            ("package", "version") => config
                .version
                .as_ref()
                .map(|version| format!("{indent}version = {}", toml_string(version))),
            ("bin", "name") => config
                .name
                .as_ref()
                .map(|name| format!("{indent}name = {}", toml_string(name))),
            ("dependencies", "kairux") => config
                .kairux_path
                .as_ref()
                .map(|path| replace_toml_path_value(line, path)),
            _ => None,
        };
        output.push(replacement.unwrap_or_else(|| line.to_string()));
    }
    let mut updated = output.join("\n");
    if original.ends_with('\n') {
        updated.push('\n');
    }
    if updated != original {
        fs::write(&path, updated)
            .map_err(|error| invalid(format!("Could not write {}: {error}", path.display())))?;
    }
    Ok(())
}

fn replace_toml_path_value(line: &str, new_path: &str) -> String {
    if let Some(path_pos) = line.find("path")
        && let Some(eq) = line[path_pos..].find('=')
        && let Some(open) = line[path_pos + eq + 1..].find('"')
    {
        let start = path_pos + eq + 1 + open;
        if let Some(close) = line[start + 1..].find('"') {
            let end = start + 1 + close;
            return format!(
                "{}{}{}",
                &line[..start],
                toml_string(new_path),
                &line[end + 1..]
            );
        }
    }
    let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
    format!("{indent}kairux = {{ path = {} }}", toml_string(new_path))
}

fn sync_android_manifest(project: &Path, config: &ProjectConfig) -> io::Result<()> {
    let path = project.join("android/AndroidManifest.xml");
    if !path.is_file() {
        return Ok(());
    }
    let original = fs::read_to_string(&path)
        .map_err(|error| invalid(format!("Could not read {}: {error}", path.display())))?;
    let mut updated = original.clone();
    if let Some(package) = &config.package {
        updated = replace_xml_attr(&updated, "package", package);
    }
    if let Some(version) = &config.version {
        updated = replace_xml_attr(&updated, "android:versionName", version);
    }
    if let Some(code) = &config.android_version_code {
        updated = replace_xml_attr(&updated, "android:versionCode", code);
    }
    if let Some(label) = config.title.as_ref().or(config.name.as_ref()) {
        updated = replace_xml_attr(&updated, "android:label", label);
    }
    if updated != original {
        fs::write(&path, updated)
            .map_err(|error| invalid(format!("Could not write {}: {error}", path.display())))?;
    }
    Ok(())
}

fn replace_xml_attr(text: &str, attr: &str, value: &str) -> String {
    let needle = format!("{attr}=\"");
    let Some(start) = text.find(&needle) else {
        return text.to_string();
    };
    let value_start = start + needle.len();
    let Some(end) = text[value_start..].find('"') else {
        return text.to_string();
    };
    let value_end = value_start + end;
    format!(
        "{}{}{}",
        &text[..value_start],
        xml_escape_attr(value),
        &text[value_end..]
    )
}

fn xml_escape_attr(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}

fn validate_project(project: &Path, platform: Platform) -> io::Result<()> {
    let mut required = vec!["Cargo.toml", "lib/src/app.rs"];
    if platform == Platform::Android {
        required.push("android/AndroidManifest.xml");
    }
    for required in required {
        if !project.join(required).is_file() {
            return Err(invalid(format!(
                "Missing {required}. Run this command from the app root."
            )));
        }
    }
    Ok(())
}

/// Invokes `platforms/android/build.sh` in `project` mode (release,
/// without installing) or `run` mode (optimized development + install/open) and
/// propagates its exit code.
fn invoke_build(
    sdk: &Path,
    project: &Path,
    mode: &str,
    serial: Option<&OsString>,
) -> io::Result<ExitCode> {
    let mut builder = Command::new("bash");
    // Bash accepts forward-slash paths on every host, including
    // Windows drive-letter paths produced by canonicalization.
    builder
        .arg(
            sdk.join("platforms/android/build.sh")
                .to_string_lossy()
                .replace('\\', "/"),
        )
        .arg(mode)
        .current_dir(project);
    // Process-local PATH augmentation (KCLI.1 §9): the
    // Android build script invokes cargo internally.
    let cargo_path = probe::cargo_program();
    if let Some(bin) = cargo_path.parent().filter(|b| b.is_absolute()) {
        let current = env::var_os("PATH").unwrap_or_default();
        builder.env("PATH", probe::augmented_path(&current, Some(bin)));
    }
    if let Some(serial) = serial {
        builder.arg(serial);
    }
    let status = builder.status()?;
    Ok(status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .map_or(ExitCode::FAILURE, ExitCode::from))
}

fn set_backend_property(serial: &OsString, backend: &str) -> io::Result<()> {
    let status = Command::new("adb")
        .arg("-s")
        .arg(serial)
        .args(["shell", "setprop", "debug.kairux.backend", backend])
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "Could not set debug.kairux.backend={backend} on the device"
        )));
    }
    Ok(())
}

fn android_run(
    sdk: &Path,
    project: &Path,
    serial: &OsString,
    once: bool,
    backend: Option<&str>,
) -> io::Result<ExitCode> {
    if once {
        if let Some(backend) = backend {
            // Resolve the physical device first so the
            // property lands on the same phone the APK opens.
            let device = Command::new("bash")
                .arg(sdk.join("platforms/android/install.sh"))
                .arg("--select")
                .arg(serial)
                .output()?;
            if !device.status.success() {
                return Err(io::Error::other(
                    String::from_utf8_lossy(&device.stderr).trim(),
                ));
            }
            let resolved = OsString::from(String::from_utf8_lossy(&device.stdout).trim());
            set_backend_property(&resolved, backend)?;
        }
        return invoke_build(sdk, project, "run", Some(serial));
    }

    let device = Command::new("bash")
        .arg(sdk.join("platforms/android/install.sh"))
        .arg("--select")
        .arg(serial)
        .output()?;
    if !device.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&device.stderr).trim(),
        ));
    }
    let serial = OsString::from(String::from_utf8_lossy(&device.stdout).trim());
    if let Some(backend) = backend {
        set_backend_property(&serial, backend)?;
    }
    let package = read_project_config(project)?
        .and_then(|config| config.package)
        .or_else(|| {
            let manifest = fs::read_to_string(project.join("android/AndroidManifest.xml")).ok()?;
            Some(
                manifest
                    .split_once("package=\"")?
                    .1
                    .split_once('"')?
                    .0
                    .to_owned(),
            )
        })
        .filter(|package| package_id_is_valid(package))
        .ok_or_else(|| invalid("Could not determine the Android package ID"))?;
    let app = project.join("lib/src/app.rs");
    let mut applied = fs::read_to_string(&app)?;
    let mut baseline = snapshot_sources(project, Some(sdk));
    let status = invoke_build(sdk, project, "run", Some(&serial))?;
    if status != ExitCode::SUCCESS {
        return Ok(status);
    }
    println!("kairux run: Save app.rs to update compatible widget regions. Press Ctrl+C to exit.");
    loop {
        let previous = baseline.clone();
        wait_for_source_change_at(
            project,
            Some(sdk),
            &mut baseline,
            Duration::from_millis(150),
        );
        let layouts = project.join("lib/src");
        for (path, stamp) in &baseline {
            if previous.get(path) == Some(stamp)
                || path.parent() != Some(&layouts)
                || path.extension().and_then(|ext| ext.to_str()) != Some("kui")
            {
                continue;
            }
            let Some(region) = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .filter(|stem| {
                    !stem.is_empty()
                        && stem
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                })
            else {
                eprintln!("kairux run: Invalid region name in {}", path.display());
                continue;
            };
            let result = fs::read_to_string(path).and_then(|source| {
                send_live_patch(&serial, &package, &format!("layout\t{region}\n{source}"))
            });
            match result {
                Ok(()) => println!("kairux run: Updated region {region} in the running app."),
                Err(error) => eprintln!("kairux run: {error}"),
            }
        }
        if previous.iter().any(|(path, stamp)| {
            path != &app
                && baseline.get(path) != Some(stamp)
                && !(baseline.contains_key(path)
                    && path.parent() == Some(&layouts)
                    && path.extension().is_some_and(|ext| ext == "kui"))
        }) || baseline.keys().any(|path| {
            path != &app
                && !previous.contains_key(path)
                && !(path.parent() == Some(&layouts)
                    && path.extension().is_some_and(|ext| ext == "kui"))
        }) {
            eprintln!(
                "kairux run: Changed a file outside app.rs. Restart this command to rebuild."
            );
            continue;
        }
        let current = fs::read_to_string(&app)?;
        if applied == current {
            continue;
        }
        use kairux::live_layout::{inline_changes, rust_widget_changes, scaffold_changes};
        let patches = rust_widget_changes(&applied, &current)
            .and_then(|changes| {
                if changes.is_some() {
                    Ok(changes)
                } else {
                    inline_changes(&applied, &current)
                }
            })
            .and_then(|changes| {
                if changes.is_some() {
                    Ok(changes)
                } else {
                    scaffold_changes(&applied, &current)
                }
            });
        match patches {
            Ok(Some(patches)) => {
                let result = patches.iter().try_for_each(|(region, source)| {
                    send_live_patch(&serial, &package, &format!("layout\t{region}\n{source}"))?;
                    println!("kairux run: Updated region {region} in the running app.");
                    Ok::<(), io::Error>(())
                });
                match result {
                    Ok(()) => applied = current,
                    Err(error) => eprintln!("kairux run: {error}"),
                }
                continue;
            }
            Ok(None) => {}
            Err(error) => {
                eprintln!("kairux run: {error}");
                continue;
            }
        }
        let Some((before, after)) = live_text_change(&applied, &current) else {
            eprintln!(
                "kairux run: Edit a reloadable region or a theme.text(\"…\") literal. Rebuild for other changes."
            );
            continue;
        };
        match send_live_patch(&serial, &package, &format!("{before}\t{after}")) {
            Ok(()) => {
                applied = current;
                println!("kairux run: Updated text in the running app.");
            }
            Err(error) => eprintln!("kairux run: {error}"),
        }
    }
}

fn live_text_change<'a>(before: &'a str, after: &'a str) -> Option<(&'a str, &'a str)> {
    if before.lines().count() != after.lines().count() {
        return None;
    }
    let mut changed = before
        .lines()
        .zip(after.lines())
        .filter(|(old, new)| old != new);
    let (old, new) = changed.next()?;
    if changed.next().is_some() {
        return None;
    }
    // Both the legacy `theme.text("…")` form and the context form
    // `ctx.theme().text("…")` carry a reloadable literal.
    fn split_theme_text(line: &str) -> Option<(&str, &str)> {
        line.split_once("theme.text(\"")
            .or_else(|| line.split_once("theme().text(\""))
    }
    let (old_prefix, old_rest) = split_theme_text(old)?;
    let (new_prefix, new_rest) = split_theme_text(new)?;
    let (old_text, old_suffix) = old_rest.split_once("\")")?;
    let (new_text, new_suffix) = new_rest.split_once("\")")?;
    let plain = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|ch| !ch.is_control() && ch != '\\' && ch != '"')
    };
    (old_prefix == new_prefix
        && old_suffix == new_suffix
        && old_text != new_text
        && plain(old_text)
        && plain(new_text))
    .then_some((old_text, new_text))
}

fn send_live_patch(serial: &OsString, package: &str, patch: &str) -> io::Result<()> {
    let upload = format!(
        "run-as {package} sh -c 'rm -f files/kairux-live-text.ack && cat > files/kairux-live-text.upload && mv files/kairux-live-text.upload files/kairux-live-text'"
    );
    let mut adb = Command::new("adb")
        .args(["-s"])
        .arg(serial)
        .args(["shell", "-T", &upload])
        .stdin(Stdio::piped())
        .spawn()?;
    let written = adb
        .stdin
        .take()
        .expect("ADB stdin")
        .write_all(patch.as_bytes());
    let status = adb.wait()?;
    written?;
    if !status.success() {
        return Err(io::Error::other("Could not send the update to the device"));
    }
    for _ in 0..15 {
        std::thread::sleep(Duration::from_millis(120));
        let ack = Command::new("adb")
            .args(["-s"])
            .arg(serial)
            .args([
                "shell",
                "run-as",
                package,
                "cat",
                "files/kairux-live-text.ack",
            ])
            .output()?;
        if ack.status.success() {
            return if ack.stdout == b"ok" {
                Ok(())
            } else {
                Err(io::Error::other(
                    String::from_utf8_lossy(&ack.stdout).into_owned(),
                ))
            };
        }
    }
    Err(io::Error::other(
        "The device did not acknowledge the view update",
    ))
}

fn require_desktop_host(platform: Platform) -> io::Result<()> {
    if Platform::host() == Some(platform) {
        return Ok(());
    }
    Err(invalid(format!(
        "build/run {} requires a {} host (current host: {}). Desktop cross-compilation is unavailable. Use the current platform or Android.",
        platform.as_str(),
        platform.as_str(),
        Platform::host_name()
    )))
}

fn cargo_build(project: &Path, release: bool) -> io::Result<ExitCode> {
    let mut command = Command::new(probe::cargo_program());
    command.arg("build");
    if release {
        command.arg("--release");
    } else {
        // Keep development assertions and hot reload, but avoid the
        // unoptimized opt-level=0 runtime used by Cargo's default dev
        // profile. This substantially narrows the run/package gap.
        let dev_opt_level = env::var("KAIRUX_DEV_OPT_LEVEL").unwrap_or_else(|_| "2".into());
        command
            .env("CARGO_PROFILE_DEV_OPT_LEVEL", dev_opt_level)
            .env("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "true");
    }
    command.current_dir(project);
    let status = command.status()?;
    Ok(status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .map_or(ExitCode::FAILURE, ExitCode::from))
}

/// Desktop binary name for the project: `[[bin]] name` when present,
/// otherwise the package `name`, otherwise the folder name.
fn desktop_binary_name(project: &Path) -> String {
    let manifest = fs::read_to_string(project.join("Cargo.toml")).unwrap_or_default();
    let (mut package, mut binary) = (None, None);
    let mut section = "";
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line.trim_matches(|c| c == '[' || c == ']');
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "name" {
            continue;
        }
        let name = value.trim().trim_matches('"').to_string();
        if section == "package" && package.is_none() {
            package = Some(name);
        } else if section == "bin" && binary.is_none() {
            binary = Some(name);
        }
    }
    binary.or(package).unwrap_or_else(|| {
        project
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "app".to_string())
    })
}

fn desktop_binary_path(project: &Path, release: bool) -> PathBuf {
    let profile = if release { "release" } else { "debug" };
    let name = desktop_binary_name(project);
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name
    };
    project.join("target").join(profile).join(file)
}

fn desktop_build(project: &Path, platform: Platform) -> io::Result<ExitCode> {
    require_desktop_host(platform)?;
    sync_from_config(project, platform)?;
    let code = cargo_build(project, true)?;
    if code == ExitCode::SUCCESS {
        println!(
            "kairux build {}: binary at {}",
            platform.as_str(),
            desktop_binary_path(project, true).display()
        );
    }
    Ok(code)
}

fn spawn_desktop_app(binary: &Path) -> io::Result<std::process::Child> {
    Command::new(binary)
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .spawn()
}

fn desktop_run(project: &Path, platform: Platform, once: bool) -> io::Result<ExitCode> {
    require_desktop_host(platform)?;

    if once {
        sync_from_config(project, platform)?;
        let binary = desktop_binary_path(project, false);
        let code = cargo_build(project, false)?;
        if code != ExitCode::SUCCESS {
            return Ok(code);
        }
        let status = spawn_desktop_app(&binary)?.wait()?;
        return Ok(status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .map_or(ExitCode::FAILURE, ExitCode::from));
    }

    let sdk = watched_sdk_root()?;
    println!(
        "kairux run {}: optimized development build with reload on save. Press Ctrl+C to exit.",
        platform.as_str()
    );
    println!("kairux run: Saving a change rebuilds and reopens the app. Close its window to exit.");
    let mut baseline = snapshot_sources(project, sdk.as_deref());
    loop {
        if let Err(error) = sync_from_config(project, platform) {
            eprintln!("kairux run: {error}");
            wait_for_source_change(project, sdk.as_deref(), &mut baseline);
            continue;
        }
        match cargo_build(project, false) {
            Ok(ExitCode::SUCCESS) => {}
            Ok(_) => {
                eprintln!("kairux run: Build failed. Fix the error and save to retry.");
                wait_for_source_change(project, sdk.as_deref(), &mut baseline);
                continue;
            }
            Err(error) => {
                eprintln!("kairux run: Could not run Cargo: {error}");
                wait_for_source_change(project, sdk.as_deref(), &mut baseline);
                continue;
            }
        }
        let binary = desktop_binary_path(project, false);
        let mut child = spawn_desktop_app(&binary)?;
        // While the app is open: exit when its window closes; reload
        // (stop + rebuild) when sources change.
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if let Some(status) = child.try_wait()? {
                return Ok(status
                    .code()
                    .and_then(|code| u8::try_from(code).ok())
                    .map_or(ExitCode::FAILURE, ExitCode::from));
            }
            if snapshot_sources(project, sdk.as_deref()) == baseline {
                continue;
            }
            std::thread::sleep(Duration::from_millis(400));
            let settled = snapshot_sources(project, sdk.as_deref());
            if settled != baseline {
                baseline = settled;
                println!("kairux run: Source changed. Rebuilding the development app…");
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }
}

/// Waits (with debounce) until watched sources differ from
/// a `baseline`, and settles the new snapshot as the next baseline.
fn wait_for_source_change(project: &Path, sdk: Option<&Path>, baseline: &mut SourceSnapshot) {
    wait_for_source_change_at(project, sdk, baseline, Duration::from_secs(1));
}

fn wait_for_source_change_at(
    project: &Path,
    sdk: Option<&Path>,
    baseline: &mut SourceSnapshot,
    interval: Duration,
) {
    loop {
        std::thread::sleep(interval);
        if snapshot_sources(project, sdk) == *baseline {
            continue;
        }
        std::thread::sleep(interval.min(Duration::from_millis(400)));
        let settled = snapshot_sources(project, sdk);
        if settled != *baseline {
            *baseline = settled;
            return;
        }
    }
}

/// Snapshot of watched sources: project (`lib/`, `android/`,
/// `Cargo.toml`) and framework (`lib/`, platforms, `Cargo.toml`),
/// ignoring any `target/` or `.git/` directory. No external
/// dependencies: polling by (size, mtime); this repository's trees are
/// small, and the per-second cost is negligible next to a build.
type SourceSnapshot = BTreeMap<PathBuf, (u64, SystemTime)>;

fn snapshot_sources(project: &Path, sdk: Option<&Path>) -> SourceSnapshot {
    let mut snapshot = SourceSnapshot::new();
    let mut roots = vec![
        project.join("lib"),
        project.join("android"),
        project.join("Cargo.toml"),
        project.join("kairux.toml"),
    ];
    if let Some(sdk) = sdk {
        roots.push(sdk.join("lib"));
        roots.push(sdk.join("platforms"));
        roots.push(sdk.join("Cargo.toml"));
    }
    for root in &roots {
        collect_sources(root, &mut snapshot);
    }
    snapshot
}

fn collect_sources(path: &Path, snapshot: &mut SourceSnapshot) {
    let Ok(metadata) = fs::metadata(path) else {
        return;
    };
    if metadata.is_dir() {
        let name = path.file_name().and_then(|part| part.to_str());
        if matches!(name, Some("target" | ".git")) {
            return;
        }
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            collect_sources(&entry.path(), snapshot);
        }
    } else if let Ok(modified) = metadata.modified() {
        snapshot.insert(path.to_path_buf(), (metadata.len(), modified));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_cache_repo(tag: &str) -> PathBuf {
        static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "kairux-cache-test-{}-{tag}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("platforms/android")).unwrap();
        fs::write(dir.join("platforms/android/build.sh"), "#!/bin/sh\n").unwrap();
        fs::write(dir.join("tracked.txt"), "base\n").unwrap();
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .args(["-C", dir.to_str().unwrap()])
                .args(args)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?} failed");
        };
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&[
            "-c",
            "user.email=cache-test@example.invalid",
            "-c",
            "user.name=cache-test",
            "commit",
            "-q",
            "-m",
            "init",
        ]);
        dir
    }

    #[test]
    fn cache_tree_cleanliness_detects_tampering() {
        // Clean pinned tree: reusable.
        let dir = temp_cache_repo("clean");
        assert!(cache_tree_is_clean(&dir));
        // Tracked modification: rejected (would execute
        // modified content despite matching HEAD).
        fs::write(dir.join("tracked.txt"), "tampered\n").unwrap();
        assert!(!cache_tree_is_clean(&dir));
        let _ = fs::remove_dir_all(&dir);

        // Untracked input: rejected.
        let dir = temp_cache_repo("untracked");
        fs::write(dir.join("extra.sh"), "echo hi\n").unwrap();
        assert!(!cache_tree_is_clean(&dir));
        let _ = fs::remove_dir_all(&dir);

        // Executable Git hook: rejected (execution vector
        // outside the tracked tree).
        let dir = temp_cache_repo("hook");
        fs::write(dir.join(".git/hooks/pre-commit"), "#!/bin/sh\n").unwrap();
        assert!(!cache_tree_is_clean(&dir));
        let _ = fs::remove_dir_all(&dir);

        // Redirected hooks path: rejected.
        let dir = temp_cache_repo("hookspath");
        let status = Command::new("git")
            .args([
                "-C",
                dir.to_str().unwrap(),
                "config",
                "core.hooksPath",
                "/tmp/hooks",
            ])
            .status()
            .unwrap();
        assert!(status.success());
        assert!(!cache_tree_is_clean(&dir));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sdk_cache_root_is_keyed_by_the_canonical_revision() {
        assert_eq!(
            sdk_cache_root(Some(PathBuf::from("/data/kairux"))),
            Some(PathBuf::from(format!("/data/kairux/kairux-{SDK_REV}"))),
        );
        assert_eq!(sdk_cache_root(None), None);
    }

    #[test]
    fn toml_paths_are_serialized_once_without_windows_prefixes() {
        // Extended-length drive path with a space: ordinary native path out.
        assert_eq!(
            toml_path_value(Path::new(r"\\?\C:\Users\A B\kairux")).unwrap(),
            r#""C:\\Users\\A B\\kairux""#
        );
        // Extended-length UNC path keeps its UNC form.
        assert_eq!(
            toml_path_value(Path::new(r"\\?\UNC\server\share\kairux")).unwrap(),
            r#""\\\\server\\share\\kairux""#
        );
        // Relative and POSIX paths are preserved (escaped once).
        assert_eq!(
            toml_path_value(Path::new("../kairux")).unwrap(),
            "\"../kairux\""
        );
        assert_eq!(
            toml_path_value(Path::new("/opt/my sdk/kairux")).unwrap(),
            "\"/opt/my sdk/kairux\""
        );
        // Reading back decodes escapes exactly once.
        assert_eq!(
            quoted_after_key(r#"path = "C:\\Users\\A B\\kairux""#, "path").unwrap(),
            r"C:\Users\A B\kairux"
        );
    }

    #[test]
    fn parse_run_args_accepts_serial_and_once_in_any_order() {
        let args: Vec<OsString> = ["--once", "--serial", "phone-1"]
            .into_iter()
            .map(OsString::from)
            .collect();
        let (serial, once, _backend) = parse_run_args(&args).unwrap();
        assert_eq!(serial, Some(OsString::from("phone-1")));
        assert!(once);

        let args: Vec<OsString> = ["--serial", "phone-2"]
            .into_iter()
            .map(OsString::from)
            .collect();
        let (serial, once, _backend) = parse_run_args(&args).unwrap();
        assert_eq!(serial, Some(OsString::from("phone-2")));
        assert!(!once);

        let (serial, once, backend) = parse_run_args(&[]).unwrap();
        assert_eq!(serial, None);
        assert!(!once);
        assert_eq!(backend, None);
    }

    #[test]
    fn parse_run_args_accepts_backend_values() {
        for value in ["auto", "cpu", "gpu"] {
            let args: Vec<OsString> = ["--backend", value]
                .into_iter()
                .map(OsString::from)
                .collect();
            let (_, _, backend) = parse_run_args(&args).unwrap();
            assert_eq!(backend, Some(value.to_string()));
        }
        for args in [
            vec![OsString::from("--backend")],
            vec![OsString::from("--backend"), OsString::from("metal")],
            vec![OsString::from("--backend"), OsString::new()],
        ] {
            assert!(parse_run_args(&args).is_err());
        }
    }

    #[test]
    fn platform_parse_accepts_names_and_mac_alias() {
        let parse = |name: &str| Platform::parse(&OsString::from(name)).unwrap();
        assert_eq!(parse("android"), Platform::Android);
        assert_eq!(parse("linux"), Platform::Linux);
        assert_eq!(parse("ios"), Platform::Ios);
        assert_eq!(parse("windows"), Platform::Windows);
        assert_eq!(parse("macos"), Platform::Macos);
        assert_eq!(parse("mac"), Platform::Macos);

        let error = Platform::parse(&OsString::from("plan9")).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("android, linux, ios, windows, macos")
        );
    }

    #[test]
    fn platform_selection_accepts_numbers_names_and_defaults() {
        let defaults = vec![Platform::Android, Platform::Linux];
        assert_eq!(parse_platform_selection("", &defaults).unwrap(), defaults);
        assert_eq!(
            parse_platform_selection("1", &defaults).unwrap(),
            [Platform::Android]
        );
        assert_eq!(
            parse_platform_selection("3, android 1", &defaults).unwrap(),
            [Platform::Ios, Platform::Android]
        );
        assert_eq!(
            parse_platform_selection("mac", &defaults).unwrap(),
            [Platform::Macos]
        );
        assert!(parse_platform_selection("9", &defaults).is_err());
        assert!(parse_platform_selection("plan9", &defaults).is_err());
    }

    #[test]
    fn app_version_and_toml_string_are_validated_and_escaped() {
        assert!(app_version_is_valid("0.0.0"));
        assert!(app_version_is_valid("1.23.456"));
        assert!(!app_version_is_valid("1.0"));
        assert!(!app_version_is_valid("1.0.0.0"));
        assert!(!app_version_is_valid("v1.0.0"));
        assert!(!app_version_is_valid("1..0"));
        assert_eq!(toml_string("hola"), "\"hola\"");
        assert_eq!(toml_string("a\"b\\c"), "\"a\\\"b\\\\c\"");
    }

    #[test]
    fn parse_run_args_rejects_unknown_options_and_empty_serial() {
        let args: Vec<OsString> = ["--nope"].into_iter().map(OsString::from).collect();
        assert!(parse_run_args(&args).is_err());
        let args: Vec<OsString> = ["--serial"].into_iter().map(OsString::from).collect();
        assert!(parse_run_args(&args).is_err());
    }
}
