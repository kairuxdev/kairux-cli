//! Host/platform detection for environment setup (KCLI.1).
//!
//! Pure mapping helpers are separated from live `std::env`
//! reads so host/target resolution is unit-testable without
//! touching the process environment.

use std::path::PathBuf;

/// Official Rust host target triple for an OS/arch pair.
/// `None` = unsupported host (fail explicitly, §6).
pub fn target_for(os: &str, arch: &str) -> Option<&'static str> {
    Some(match (os, arch) {
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("windows", "x86_64") => "x86_64-pc-windows-msvc",
        ("windows", "aarch64") => "aarch64-pc-windows-msvc",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        _ => return None,
    })
}

/// Whether a desktop platform name is accepted by setup's
/// `--platform` option (android is diagnosed, never
/// auto-provisioned; ios stays explicitly unsupported).
pub fn platform_supported(name: &str) -> bool {
    matches!(name, "linux" | "windows" | "macos" | "android")
}

/// Detected host environment (live reads).
#[derive(Clone, Debug)]
pub struct HostEnv {
    pub os: String,
    pub arch: String,
    pub target: Option<&'static str>,
    pub cargo_home: PathBuf,
    pub rustup_home: PathBuf,
    pub path_var: std::ffi::OsString,
}

fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).map(PathBuf::from)
}

impl HostEnv {
    pub fn detect() -> Self {
        let os = std::env::consts::OS.to_string();
        let arch = std::env::consts::ARCH.to_string();
        let home = env_path("HOME").or_else(|| env_path("USERPROFILE"));
        let cargo_home = env_path("CARGO_HOME").or_else(|| home.as_ref().map(|h| h.join(".cargo")));
        let rustup_home =
            env_path("RUSTUP_HOME").or_else(|| home.as_ref().map(|h| h.join(".rustup")));
        Self {
            target: target_for(&os, &arch),
            os,
            arch,
            cargo_home: cargo_home.unwrap_or_else(|| PathBuf::from(".cargo")),
            rustup_home: rustup_home.unwrap_or_else(|| PathBuf::from(".rustup")),
            path_var: std::env::var_os("PATH").unwrap_or_default(),
        }
    }

    /// Directories that may contain a working cargo/rustc/
    /// rustup even when PATH is broken (§9): CARGO_HOME/bin
    /// is where rustup installs its shims.
    pub fn cargo_bin_dirs(&self) -> Vec<PathBuf> {
        vec![self.cargo_home.join("bin")]
    }

    /// Real toolchain bin directories under RUSTUP_HOME
    /// (bypasses shims when needed for verification).
    pub fn rustup_toolchain_bins(&self) -> Vec<PathBuf> {
        let Some(target) = self.target else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Ok(entries) = std::fs::read_dir(self.rustup_home.join("toolchains")) {
            for entry in entries.flatten() {
                let bin = entry.path().join("bin");
                if bin.is_dir() {
                    let _ = target;
                    out.push(bin);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_mapping_covers_supported_hosts() {
        assert_eq!(
            target_for("linux", "x86_64"),
            Some("x86_64-unknown-linux-gnu")
        );
        assert_eq!(
            target_for("linux", "aarch64"),
            Some("aarch64-unknown-linux-gnu")
        );
        assert_eq!(
            target_for("windows", "x86_64"),
            Some("x86_64-pc-windows-msvc")
        );
        assert_eq!(
            target_for("windows", "aarch64"),
            Some("aarch64-pc-windows-msvc")
        );
        assert_eq!(target_for("macos", "x86_64"), Some("x86_64-apple-darwin"));
        assert_eq!(target_for("macos", "aarch64"), Some("aarch64-apple-darwin"));
        assert_eq!(target_for("linux", "arm"), None);
        assert_eq!(target_for("freebsd", "x86_64"), None);
        assert_eq!(target_for("linux", "riscv64"), None);
    }

    #[test]
    fn platform_names_are_explicit() {
        assert!(platform_supported("linux"));
        assert!(platform_supported("windows"));
        assert!(platform_supported("macos"));
        assert!(platform_supported("android"));
        assert!(!platform_supported("ios"));
        assert!(!platform_supported("web"));
        assert!(!platform_supported(""));
    }
}
