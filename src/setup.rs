//! Secure Rust environment setup (KCLI.1 §12-17) and the
//! command preflight shared by new/build/run/migrate (§23).
//!
//! Policy: official static.rust-lang.org sources only,
//! HTTPS, bounded downloads, SHA-256 verification against
//! the official per-target `.sha256` companion before any
//! execution, structured subprocess args (no shell
//! interpolation), no privilege elevation, no shell-config
//! modification (`--no-modify-path` when supported), and
//! cleanup of download temporaries on every path.

use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::doctor;
use crate::host::HostEnv;
use crate::probe::{self, ProbeStatus};

pub const EXIT_OK: u8 = 0;
pub const EXIT_USAGE: u8 = 2;
pub const EXIT_DECLINED: u8 = 3;
pub const EXIT_FAILED: u8 = 4;

const MAX_INSTALLER_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SHA_FILE_BYTES: u64 = 1024 * 1024;

/// Official rustup-init download URL for a host target.
pub fn installer_url(target: &str) -> String {
    let exe = target.contains("windows");
    format!(
        "https://static.rust-lang.org/rustup/dist/{target}/rustup-init{}",
        if exe { ".exe" } else { "" }
    )
}

pub fn installer_sha_url(target: &str) -> String {
    format!("{}.sha256", installer_url(target))
}

fn download_to(url: &str, dest: &Path, max_bytes: u64) -> Result<(), String> {
    // 1) curl (present on Linux/macOS and modern Windows).
    let curl = Command::new("curl")
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--max-redirs",
            "5",
            "--max-filesize",
            &max_bytes.to_string(),
            "--max-time",
            "600",
            "-o",
        ])
        .arg(dest)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .status();
    if let Ok(status) = curl {
        if status.success() {
            return Ok(());
        }
        return Err(format!("curl failed for {url} (status {status})"));
    }
    // No wget path (KRA.2 F-05): wget cannot enforce the
    // size bound during transfer on supported versions, so
    // it could write an unbounded file before any check.
    // curl (--max-filesize, enforced by the transfer) is
    // required; Windows PowerShell is the fallback below.
    // Windows PowerShell fallback (curl ships with
    // Windows 10+, so this is a belt-and-braces path).
    #[cfg(windows)]
    {
        // Bounded streaming (KRA.3 §9): byte cap enforced
        // DURING transfer; oversized partials are deleted.
        let dest_s = dest.display().to_string().replace('\'', "''");
        let url_s = url.replace('\'', "''");
        let script = format!(
            "$req=[System.Net.HttpWebRequest]::Create('{url_s}'); \
             $req.MaximumAutomaticRedirections=5; $req.Timeout=600000; $req.ReadWriteTimeout=600000; \
             $resp=$req.GetResponse(); $stream=$resp.GetResponseStream(); \
             $fs=[System.IO.File]::Create('{dest_s}'); \
             $buf=New-Object byte[] 8192; $total=0; \
             try {{ while (($n=$stream.Read($buf,0,8192)) -gt 0) {{ \
               $total+=$n; \
               if ($total -gt {max_bytes}) {{ $fs.Close(); Remove-Item -LiteralPath '{dest_s}' -Force; exit 3 }}; \
               $fs.Write($buf,0,$n) }} }} finally {{ $fs.Close(); $stream.Close(); $resp.Close() }}"
        );
        let ps = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdin(std::process::Stdio::null())
            .status();
        if let Ok(status) = ps {
            if status.success() {
                return Ok(());
            }
            return Err(format!("powershell download failed for {url}"));
        }
    }
    Err(format!(
        "no HTTPS downloader available (need curl) for {url}"
    ))
}

fn download_bounded(url: &str, dest: &Path, max_bytes: u64) -> Result<(), String> {
    download_to(url, dest, max_bytes)?;
    let size = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(u64::MAX);
    if size > max_bytes || size == 0 {
        let _ = std::fs::remove_file(dest);
        return Err(format!("download for {url} has invalid size {size}"));
    }
    Ok(())
}

fn fetch_expected_sha256(target: &str, dir: &Path) -> Result<String, String> {
    let sha_path = dir.join("rustup-init.sha256");
    download_bounded(&installer_sha_url(target), &sha_path, MAX_SHA_FILE_BYTES)?;
    let text = std::fs::read_to_string(&sha_path)
        .map_err(|e| format!("could not read checksum file: {e}"))?;
    crate::sha256::parse_sha256_file(&text)
        .ok_or_else(|| "official .sha256 file contains no 64-hex checksum".to_string())
}

/// Whether stdin is interactive (prompts allowed).
fn stdin_is_terminal() -> bool {
    io::stdin().is_terminal()
}

/// Authorization gate (§12/§14): `--yes` or an interactive
/// prompt. Without a terminal and without `--yes`, returns
/// false so callers fail with instructions, never block.
pub fn authorize(yes: bool, what: &str) -> bool {
    if yes {
        return true;
    }
    if !stdin_is_terminal() {
        eprintln!(
            "Refusing to install without authorization.\n\
             Re-run with `kairux setup --yes` to authorize: {what}"
        );
        return false;
    }
    print!("{what}\nProceed with installation? [y/N] ");
    let _ = io::stdout().flush();
    let mut line = String::new();
    match io::stdin().read_line(&mut line) {
        Ok(_) => {
            let answer = line.trim().to_ascii_lowercase();
            answer == "y" || answer == "yes"
        }
        Err(_) => false,
    }
}

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new() -> Result<Self, String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("kairux-setup-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        Ok(Self(dir))
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Downloads, verifies, and executes the official
/// rustup-init for `target` into the user's RUSTUP_HOME /
/// CARGO_HOME. Never modifies shell configuration beyond
/// what rustup-init itself does; `--no-modify-path` is
/// passed when the installer supports it (probed first).
fn install_rustup(host: &HostEnv, target: &str) -> Result<(), String> {
    let dir = TempDirGuard::new()?;
    let url = installer_url(target);
    println!("Downloading the official Rust installer for {target}...\n  {url}");
    let installer_name = if target.contains("windows") {
        "rustup-init.exe"
    } else {
        "rustup-init"
    };
    let installer = dir.path().join(installer_name);
    download_bounded(&url, &installer, MAX_INSTALLER_BYTES)?;
    let expected = fetch_expected_sha256(target, dir.path())?;
    let actual = crate::sha256::sha256_file_hex(&installer)
        .map_err(|e| format!("could not hash installer: {e}"))?;
    if actual != expected {
        return Err(format!(
            "installer checksum mismatch (expected {expected}, got {actual}); refusing to execute"
        ));
    }
    println!("Checksum verified (SHA-256 {actual}).");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&installer)
            .map_err(|e| e.to_string())?
            .permissions();
        perms.set_mode(perms.mode() | 0o111);
        std::fs::set_permissions(&installer, perms).map_err(|e| e.to_string())?;
    }
    // Probe installer flags once (bounded): --no-modify-path
    // keeps shell rc files untouched; our own PATH
    // resolution covers the current process.
    let supports_no_modify_path = {
        let mut cmd = Command::new(&installer);
        cmd.arg("--help");
        probe::run_bounded(&mut cmd, Duration::from_secs(10))
            .map(|(text, _)| text.contains("--no-modify-path"))
            .unwrap_or(false)
    };
    let mut cmd = Command::new(&installer);
    cmd.args([
        "-y",
        "--default-toolchain",
        "stable",
        "--profile",
        "minimal",
    ]);
    if supports_no_modify_path {
        cmd.arg("--no-modify-path");
    }
    cmd.env("RUSTUP_HOME", &host.rustup_home)
        .env("CARGO_HOME", &host.cargo_home);
    let status = cmd
        .status()
        .map_err(|e| format!("could not run installer: {e}"))?;
    if !status.success() {
        return Err(format!("rustup-init exited with {status}"));
    }
    Ok(())
}

fn install_toolchain_via_rustup(host: &HostEnv, rustup_path: &Path) -> Result<(), String> {
    println!("Installing the stable toolchain via rustup (default toolchain unchanged)...");
    let status = Command::new(rustup_path)
        .args(["toolchain", "install", "stable", "--profile", "minimal"])
        .env("RUSTUP_HOME", &host.rustup_home)
        .env("CARGO_HOME", &host.cargo_home)
        .status()
        .map_err(|e| format!("could not run rustup: {e}"))?;
    if !status.success() {
        return Err(format!("rustup toolchain install exited with {status}"));
    }
    Ok(())
}

fn probe_dirs(host: &HostEnv) -> Vec<PathBuf> {
    let mut dirs = probe::path_dirs(&host.path_var);
    dirs.extend(host.cargo_bin_dirs());
    dirs.extend(host.rustup_toolchain_bins());
    dirs
}

fn verify_ready(host: &HostEnv) -> bool {
    let sources: Vec<(&'static str, Vec<std::path::PathBuf>)> = vec![
        ("cargo-home shims", host.cargo_bin_dirs()),
        ("path", probe::path_dirs(&host.path_var)),
    ];
    let mut sources = sources;
    for bin in host.rustup_toolchain_bins() {
        sources.push(("toolchain", vec![bin]));
    }
    let pair = probe::probe_coherent_pair(&sources, Duration::from_secs(15));
    let (rustc, cargo) = (pair.rustc, pair.cargo);
    if let Some(path) = &cargo.path {
        probe::set_cargo_program(path.clone());
    }
    rustc.status == ProbeStatus::Ok
        && rustc.compatible()
        && cargo.status == ProbeStatus::Ok
        && cargo.version.is_some()
}

/// Android diagnostics (§22): detection + official
/// instructions only — no license acceptance, no installs.
pub fn android_diagnostics(host: &HostEnv) -> u8 {
    android_report(host)
}

fn android_report(host: &HostEnv) -> u8 {
    let has = |key: &str| std::env::var_os(key).is_some_and(|v| !v.is_empty());
    let sdk = has("ANDROID_HOME") || has("ANDROID_SDK_ROOT");
    let ndk = has("ANDROID_NDK_HOME") || has("NDK_HOME");
    let jdk = has("JAVA_HOME");
    let dirs = probe::path_dirs(&host.path_var);
    let adb = probe::resolve_in_dirs("adb", &dirs).is_some();
    println!("Android environment (diagnostics only; nothing is installed):");
    for (name, ok) in [
        ("ANDROID_HOME / Android SDK", sdk),
        ("Android NDK (ANDROID_NDK_HOME)", ndk),
        ("JAVA_HOME / JDK", jdk),
        ("adb on PATH", adb),
    ] {
        println!("  [{}] {name}", if ok { "found" } else { "MISSING" });
    }
    if sdk && ndk && jdk && adb {
        0
    } else {
        println!(
            "Install the missing components from the official sources:\n\
             - Android SDK/NDK: https://developer.android.com/studio (accept licenses there)\n\
             - JDK: https://adoptium.net/\n\
             Then set ANDROID_HOME, ANDROID_NDK_HOME and JAVA_HOME, and re-run `kairux doctor`."
        );
        EXIT_FAILED
    }
}

pub struct SetupOptions {
    pub yes: bool,
    pub platform: Option<String>,
}

/// `kairux setup [--yes] [--platform <name>]`.
pub fn run_setup(options: SetupOptions) -> u8 {
    let host = HostEnv::detect();
    // Platform validation (§21).
    if let Some(platform) = &options.platform {
        if !crate::host::platform_supported(platform) {
            eprintln!(
                "Unsupported setup platform '{platform}' (supported: linux, windows, macos, android; ios is not available yet)"
            );
            return EXIT_USAGE;
        }
        let desktop = ["linux", "windows", "macos"];
        if desktop.contains(&platform.as_str()) && platform != &host.os {
            eprintln!(
                "Cannot set up the '{platform}' desktop toolchain on a '{}' host (cross-compilation is not promised).",
                host.os
            );
            return EXIT_USAGE;
        }
        if platform == "android" {
            if !verify_ready(&host) {
                eprintln!("Rust is not ready yet; run `kairux setup --yes` first.");
                return EXIT_FAILED;
            }
            return android_report(&host);
        }
    }
    let Some(target) = host.target else {
        eprintln!(
            "Unsupported host: {}-{} (no official Rust installer target). Install Rust manually from https://rustup.rs",
            host.os, host.arch
        );
        return EXIT_FAILED;
    };
    let report = doctor::run_live(&host, Path::new("."));
    if report.rust_ready() {
        println!(
            "Rust {} is ready ({}). Nothing to install.",
            report.rustc.version.as_deref().unwrap_or(""),
            target
        );
        if let Some(path) = &report.cargo.path {
            probe::set_cargo_program(path.clone());
        }
        return EXIT_OK;
    }
    println!(
        "Rust is not ready (rustc: {:?}, cargo: {:?}).",
        report.rustc.status, report.cargo.status
    );
    let dirs = probe_dirs(&host);
    let rustup_probe = probe::probe_tool("rustup", &dirs, Duration::from_secs(10));
    let what = format!(
        "Install the official Rust toolchain for {target} into:\n  RUSTUP_HOME={}\n  CARGO_HOME={}\nThis downloads rustup-init from static.rust-lang.org, verifies its SHA-256, and installs the 'stable' toolchain (minimal profile).",
        host.rustup_home.display(),
        host.cargo_home.display(),
    );
    if !authorize(options.yes, &what) {
        eprintln!(
            "Aborted. Install Rust manually from https://rustup.rs, then re-run `kairux doctor`."
        );
        return EXIT_DECLINED;
    }
    let result = if rustup_probe.status == ProbeStatus::Ok {
        match rustup_probe.path.clone() {
            Some(p) => install_toolchain_via_rustup(&host, &p),
            None => install_rustup(&host, target),
        }
    } else {
        install_rustup(&host, target)
    };
    if let Err(error) = result {
        eprintln!("Setup failed: {error}");
        return EXIT_FAILED;
    }
    if verify_ready(&host) {
        let dirs = probe_dirs(&host);
        let rustc = probe::probe_tool("rustc", &dirs, Duration::from_secs(15));
        println!(
            "Rust ready: {}. Future shells: add {} to PATH (or just use `kairux`, which resolves it).",
            rustc.version.as_deref().unwrap_or("installed"),
            host.cargo_home.join("bin").display()
        );
        EXIT_OK
    } else {
        eprintln!(
            "Installation finished but rustc/cargo verification failed. Run `kairux doctor` for details."
        );
        EXIT_FAILED
    }
}

/// Command preflight (§23): resolves cargo, offering the
/// supported setup path when Rust is missing. Returns
/// `Err(exit_code)` when the command must not proceed.
pub fn preflight_cargo(context: &str) -> Result<(), u8> {
    let host = HostEnv::detect();
    let report = doctor::run_live(&host, Path::new("."));
    if report.rust_ready() {
        if let Some(path) = &report.cargo.path {
            probe::set_cargo_program(path.clone());
        }
        return Ok(());
    }
    eprintln!("Kairux {context} needs a working Rust toolchain (rustc/cargo >= 1.88).");
    for check in report.checks.iter().filter(|c| c.required) {
        eprintln!(
            "  [{:<12}] {} — {}",
            check.status.as_str(),
            check.label,
            check.detail
        );
    }
    if !stdin_is_terminal() {
        eprintln!(
            "No interactive authorization available. Run `kairux setup --yes` (or install Rust from https://rustup.rs), then retry."
        );
        return Err(EXIT_DECLINED);
    }
    print!("Install the official Rust toolchain now? [y/N] ");
    let _ = io::stdout().flush();
    let mut line = String::new();
    if io::stdin().read_line(&mut line).is_err() {
        return Err(EXIT_DECLINED);
    }
    let answer = line.trim().to_ascii_lowercase();
    if answer != "y" && answer != "yes" {
        eprintln!("Skipped. Run `kairux setup --yes` when ready.");
        return Err(EXIT_DECLINED);
    }
    match run_setup(SetupOptions {
        yes: true,
        platform: None,
    }) {
        EXIT_OK => Ok(()),
        code => Err(code),
    }
}

/// Git is required to fetch the pinned framework on `new`;
/// never auto-installed (package managers need privilege).
pub fn preflight_git(context: &str) -> Result<(), u8> {
    let host = HostEnv::detect();
    let mut dirs = probe::path_dirs(&host.path_var);
    dirs.extend(host.cargo_bin_dirs());
    let git = probe::probe_tool("git", &dirs, Duration::from_secs(10));
    if git.status == ProbeStatus::Ok {
        return Ok(());
    }
    eprintln!(
        "Kairux {context} needs git to fetch the pinned framework. Install git with your system package manager, then retry."
    );
    Err(EXIT_DECLINED)
}

#[cfg(test)]
mod download_policy_tests {
    use super::*;

    #[test]
    fn non_https_urls_are_rejected() {
        // file:// must never be fetched (proto restriction
        // is enforced by curl flags; without curl the path
        // errors instead of fetching). Either way: Err.
        let dest = std::env::temp_dir().join(format!("kairux-dl-test-{}", std::process::id()));
        let result = download_to("file:///etc/hostname", &dest, 1024);
        assert!(result.is_err(), "file:// must be rejected: {result:?}");
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn installer_urls_are_official_https() {
        assert_eq!(
            installer_url("x86_64-unknown-linux-gnu"),
            "https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init"
        );
        assert_eq!(
            installer_url("aarch64-pc-windows-msvc"),
            "https://static.rust-lang.org/rustup/dist/aarch64-pc-windows-msvc/rustup-init.exe"
        );
        assert!(installer_sha_url("x86_64-apple-darwin").ends_with(".sha256"));
    }
}
