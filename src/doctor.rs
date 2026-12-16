//! `kairux doctor`: read-only environment diagnostics
//! (KCLI.1 §10-11). Classification is a pure function of
//! probe outcomes so every fixture case is unit-testable
//! without touching the real toolchain.

use crate::host::HostEnv;
use crate::probe::{MIN_RUST, ProbeStatus, ToolProbe};
use std::path::Path;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckStatus {
    Ready,
    Missing,
    Incompatible,
    Broken,
    Optional,
    Unsupported,
    NotChecked,
}

impl CheckStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Missing => "missing",
            Self::Incompatible => "incompatible",
            Self::Broken => "broken",
            Self::Optional => "optional",
            Self::Unsupported => "unsupported",
            Self::NotChecked => "not-checked",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub id: &'static str,
    pub label: String,
    pub status: CheckStatus,
    pub required: bool,
    pub detail: String,
}

#[derive(Clone, Debug)]
pub struct DoctorReport {
    pub host: HostEnv,
    pub rustc: ToolProbe,
    pub cargo: ToolProbe,
    pub checks: Vec<Check>,
}

impl DoctorReport {
    /// Doctor exit code: 0 when every REQUIRED check is
    /// ready; 1 otherwise. Optional gaps never fail (§11).
    pub fn exit_code(&self) -> u8 {
        if self
            .checks
            .iter()
            .filter(|c| c.required)
            .all(|c| c.status == CheckStatus::Ready)
        {
            0
        } else {
            1
        }
    }

    pub fn rust_ready(&self) -> bool {
        self.rustc.status == ProbeStatus::Ok
            && self.rustc.compatible()
            && self.cargo.status == ProbeStatus::Ok
            && self.cargo.version.is_some()
    }

    pub fn render_human(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "kairux {} doctor\n  os: {}  arch: {}  target: {}\n  sdk: {} (pin {})\n",
            env!("CARGO_PKG_VERSION"),
            self.host.os,
            self.host.arch,
            self.host.target.unwrap_or("(unsupported)"),
            crate::SDK_VERSION,
            crate::SDK_REV,
        ));
        for check in &self.checks {
            out.push_str(&format!(
                "  [{:<12}] {} — {}\n",
                check.status.as_str(),
                check.label,
                check.detail
            ));
        }
        out.push_str(if self.rust_ready() {
            "  Rust environment: ready.\n"
        } else {
            "  Rust environment: NOT ready. Run `kairux setup` to install/fix it.\n"
        });
        out
    }

    pub fn render_json(&self) -> String {
        let mut checks = String::new();
        for (i, check) in self.checks.iter().enumerate() {
            if i > 0 {
                checks.push(',');
            }
            checks.push_str(&format!(
                "{{\"id\":{},\"label\":{},\"status\":{},\"required\":{},\"detail\":{}}}",
                json_str(check.id),
                json_str(&check.label),
                json_str(check.status.as_str()),
                check.required,
                json_str(&check.detail),
            ));
        }
        format!(
            "{{\"schema\":1,\"cli_version\":{},\"sdk_version\":{},\"sdk_rev\":{},\"host\":{{\"os\":{},\"arch\":{},\"target\":{}}},\"rust_ready\":{},\"exit_code\":{},\"checks\":[{}]}}",
            json_str(env!("CARGO_PKG_VERSION")),
            json_str(crate::SDK_VERSION),
            json_str(crate::SDK_REV),
            json_str(&self.host.os),
            json_str(&self.host.arch),
            json_str(self.host.target.unwrap_or("unsupported")),
            self.rust_ready(),
            self.exit_code(),
            checks,
        )
    }
}

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn version_check(
    id: &'static str,
    label: &str,
    probe: &ToolProbe,
    required: bool,
    need_compatible: bool,
) -> Check {
    let (status, detail) = match &probe.status {
        ProbeStatus::Missing => (
            CheckStatus::Missing,
            format!("{label} not found on PATH or in CARGO_HOME/bin"),
        ),
        ProbeStatus::Broken(reason) => (CheckStatus::Broken, reason.clone()),
        ProbeStatus::Ok => {
            if need_compatible && !probe.compatible() {
                (
                    CheckStatus::Incompatible,
                    format!(
                        "{} {} is below the required {}.{}.{}",
                        label,
                        probe.version.as_deref().unwrap_or("?"),
                        MIN_RUST.0,
                        MIN_RUST.1,
                        MIN_RUST.2
                    ),
                )
            } else {
                (
                    CheckStatus::Ready,
                    probe.version.clone().unwrap_or_else(|| label.to_string()),
                )
            }
        }
    };
    Check {
        id,
        label: label.to_string(),
        status,
        required,
        detail,
    }
}

/// Pure classification of probe outcomes (§29 fixtures).
pub fn classify(
    host_target: Option<&'static str>,
    rustc: &ToolProbe,
    cargo: &ToolProbe,
    rustup: &ToolProbe,
    git: &ToolProbe,
) -> Vec<Check> {
    let host_check = match host_target {
        Some(t) => Check {
            id: "host",
            label: "Host platform".to_string(),
            status: CheckStatus::Ready,
            required: true,
            detail: format!("supported host target {t}"),
        },
        None => Check {
            id: "host",
            label: "Host platform".to_string(),
            status: CheckStatus::Unsupported,
            required: true,
            detail: "unsupported OS/architecture for the Rust installer".to_string(),
        },
    };
    let mut checks = vec![
        host_check,
        version_check("rustc", "Rust compiler (rustc)", rustc, true, true),
        version_check("cargo", "Cargo", cargo, true, true),
    ];
    // Rustup is optional when a compatible system toolchain
    // already works; required only to install/repair.
    let rustup_check = match &rustup.status {
        ProbeStatus::Missing => {
            let (status, detail) = if rustc.status == ProbeStatus::Ok && rustc.compatible() {
                (
                    CheckStatus::Optional,
                    "rustup not installed; system toolchain works without it".to_string(),
                )
            } else {
                (
                    CheckStatus::Missing,
                    "rustup not found (needed to install/repair the toolchain)".to_string(),
                )
            };
            Check {
                id: "rustup",
                label: "Rustup".to_string(),
                status,
                required: false,
                detail,
            }
        }
        ProbeStatus::Broken(reason) => Check {
            id: "rustup",
            label: "Rustup".to_string(),
            status: CheckStatus::Broken,
            required: false,
            detail: reason.clone(),
        },
        ProbeStatus::Ok => Check {
            id: "rustup",
            label: "Rustup".to_string(),
            status: CheckStatus::Ready,
            required: false,
            detail: rustup
                .version
                .clone()
                .unwrap_or_else(|| "rustup".to_string()),
        },
    };
    checks.push(rustup_check);
    // Git: required to fetch the pinned framework on `new`;
    // not required for desktop build/run once cached.
    let git_check = match &git.status {
        ProbeStatus::Missing => Check {
            id: "git",
            label: "Git".to_string(),
            status: CheckStatus::Missing,
            required: false,
            detail: "git not found (required by `kairux new` to fetch the pinned framework)"
                .to_string(),
        },
        ProbeStatus::Broken(reason) => Check {
            id: "git",
            label: "Git".to_string(),
            status: CheckStatus::Broken,
            required: false,
            detail: reason.clone(),
        },
        ProbeStatus::Ok => Check {
            id: "git",
            label: "Git".to_string(),
            status: CheckStatus::Ready,
            required: false,
            detail: git.version.clone().unwrap_or_else(|| "git".to_string()),
        },
    };
    checks.push(git_check);
    checks
}

/// Windows MSVC verification via the official `vswhere`
/// locator (bounded, structured args, no shell). Presence
/// of the VC x64 tools component is evidence of an
/// installed Build Tools environment; PATH-only probes of
/// `cl`/`link` are not proof (they are usually absent
/// outside a Developer Command Prompt).
fn windows_linker_check() -> Check {
    let label = "Native linker (MSVC)".to_string();
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    for key in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(root) = std::env::var_os(key) {
            candidates.push(
                std::path::PathBuf::from(root)
                    .join("Microsoft Visual Studio")
                    .join("Installer")
                    .join("vswhere.exe"),
            );
        }
    }
    let Some(vswhere) = candidates.iter().find(|p| p.is_file()) else {
        return Check {
            id: "linker",
            label,
            status: CheckStatus::NotChecked,
            required: true,
            detail: "could not verify MSVC tools (vswhere locator not found); install Visual Studio Build Tools with 'Desktop development with C++' and the Windows SDK, then re-run doctor"
                .to_string(),
        };
    };
    let mut cmd = std::process::Command::new(vswhere);
    cmd.args([
        "-latest",
        "-products",
        "*",
        "-requires",
        "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
        "-property",
        "installationPath",
    ]);
    match crate::probe::run_bounded(&mut cmd, Duration::from_secs(15)) {
        Ok((text, true)) if !text.trim().is_empty() => Check {
            id: "linker",
            label,
            status: CheckStatus::Ready,
            required: true,
            detail: format!(
                "Visual Studio Build Tools at {} (VC x64 tools present)",
                text.lines().next().unwrap_or("").trim()
            ),
        },
        Ok((_, true)) => Check {
            id: "linker",
            label,
            status: CheckStatus::Missing,
            required: true,
            detail: "Visual Studio Build Tools without the VC x64 tools component; install 'Desktop development with C++' plus the Windows SDK"
                .to_string(),
        },
        Ok((text, false)) => Check {
            id: "linker",
            label,
            status: CheckStatus::Broken,
            required: true,
            detail: format!(
                "vswhere failed: {}",
                text.lines().next().unwrap_or("").trim()
            ),
        },
        Err(reason) => Check {
            id: "linker",
            label,
            status: CheckStatus::Broken,
            required: true,
            detail: reason,
        },
    }
}

/// Probe timeout per tool (version commands are instant;
/// a hang classifies Broken instead of blocking forever).
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

pub struct DoctorOptions {
    pub json: bool,
    pub fix: bool,
    pub platform: Option<String>,
}

/// `kairux doctor [--json] [--fix] [--platform <name>]`.
/// Exit: 0 ready, 1 required-not-ready, 2 usage.
pub fn command(options: DoctorOptions) -> u8 {
    if let Some(platform) = &options.platform {
        if !crate::host::platform_supported(platform) {
            eprintln!(
                "Unsupported doctor platform '{platform}' (supported: linux, windows, macos, android)"
            );
            return 2;
        }
        if platform == "android" {
            let host = HostEnv::detect();
            if !run_live(&host, Path::new(".")).rust_ready() {
                eprintln!("Rust is not ready; run `kairux setup` first.");
                return 1;
            }
            return crate::setup::android_diagnostics(&host);
        }
        if platform != &HostEnv::detect().os {
            eprintln!(
                "Doctor platform '{platform}' does not match this host; desktop cross-checks are not supported."
            );
            return 2;
        }
    }
    if options.fix {
        return crate::setup::run_setup(crate::setup::SetupOptions {
            yes: false,
            platform: options.platform.clone(),
        });
    }
    let host = HostEnv::detect();
    let report = run_live(&host, Path::new("."));
    if options.json {
        println!("{}", report.render_json());
    } else {
        print!("{}", report.render_human());
    }
    report.exit_code()
}

/// Live doctor run: probes the host environment.
pub fn run_live(host: &HostEnv, cwd: &Path) -> DoctorReport {
    let mut dirs = crate::probe::path_dirs(&host.path_var);
    dirs.extend(host.cargo_bin_dirs());
    // Coherent rustc+cargo resolution (KRA.2 F-06):
    // rustup shims first (they honor project overrides),
    // then PATH, then single-toolchain dirs; never mix
    // installations silently.
    let mut sources: Vec<(&'static str, Vec<std::path::PathBuf>)> = vec![
        ("cargo-home shims", host.cargo_bin_dirs()),
        ("path", crate::probe::path_dirs(&host.path_var)),
    ];
    for bin in host.rustup_toolchain_bins() {
        sources.push(("toolchain", vec![bin]));
    }
    let pair = crate::probe::probe_coherent_pair(&sources, PROBE_TIMEOUT);
    let (rustc, cargo) = (pair.rustc.clone(), pair.cargo.clone());
    let rustup = crate::probe::probe_tool("rustup", &dirs, PROBE_TIMEOUT);
    let git = crate::probe::probe_tool("git", &dirs, PROBE_TIMEOUT);
    let mut checks = classify(host.target, &rustc, &cargo, &rustup, &git);
    for check in checks.iter_mut() {
        if check.id == "rustc" || check.id == "cargo" {
            check.detail = format!("{} (via {})", check.detail, pair.source);
        }
    }
    // Native linker: probed on Unix (cc); on Windows via
    // the official vswhere locator (KRA.2 §12). A Windows
    // host is NOT fully ready unless MSVC tools verify:
    // the check is required there (honest incomplete
    // readiness instead of a misleading Ready).
    let linker_check = if host.os == "windows" {
        windows_linker_check()
    } else {
        let cc = crate::probe::probe_tool("cc", &dirs, PROBE_TIMEOUT);
        match &cc.status {
            crate::probe::ProbeStatus::Ok => Check {
                id: "linker",
                label: "Native linker (cc)".to_string(),
                status: CheckStatus::Ready,
                required: false,
                detail: cc.version.clone().unwrap_or_else(|| "cc".to_string()),
            },
            crate::probe::ProbeStatus::Missing => Check {
                id: "linker",
                label: "Native linker (cc)".to_string(),
                status: CheckStatus::Missing,
                required: false,
                detail: "no C compiler found; desktop builds need one (e.g. `sudo apt install build-essential` on Debian/Ubuntu, `xcode-select --install` on macOS)"
                    .to_string(),
            },
            crate::probe::ProbeStatus::Broken(reason) => Check {
                id: "linker",
                label: "Native linker (cc)".to_string(),
                status: CheckStatus::Broken,
                required: false,
                detail: reason.clone(),
            },
        }
    };
    checks.push(linker_check);
    // Project toolchain override in the current directory.
    if let Ok(text) = std::fs::read_to_string(cwd.join("rust-toolchain.toml"))
        && let Some(channel) = crate::probe::toolchain_channel(&text)
    {
        let compatible = crate::probe::parse_version_tuple(&channel).is_some_and(|v| v >= MIN_RUST)
            || channel == "stable"
            || channel.starts_with("stable-");
        checks.push(Check {
            id: "project-toolchain",
            label: "Project toolchain override".to_string(),
            status: if compatible {
                CheckStatus::Ready
            } else {
                CheckStatus::Incompatible
            },
            required: false,
            detail: format!("rust-toolchain.toml pins channel {channel}"),
        });
    }
    DoctorReport {
        host: host.clone(),
        rustc,
        cargo,
        checks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::ProbeStatus;

    fn ok_tool(version: &str, tuple: (u32, u32, u32)) -> ToolProbe {
        ToolProbe {
            path: None,
            status: ProbeStatus::Ok,
            version: Some(version.to_string()),
            version_tuple: Some(tuple),
        }
    }

    fn status_of<'a>(report_checks: &'a [Check], id: &str) -> &'a CheckStatus {
        &report_checks.iter().find(|c| c.id == id).unwrap().status
    }

    #[test]
    fn classification_fixtures() {
        // Rust absent -> required failures.
        let missing = ToolProbe::missing();
        let checks = classify(
            Some("x86_64-unknown-linux-gnu"),
            &missing,
            &missing,
            &missing,
            &missing,
        );
        assert_eq!(*status_of(&checks, "rustc"), CheckStatus::Missing);
        assert_eq!(*status_of(&checks, "cargo"), CheckStatus::Missing);
        assert_eq!(*status_of(&checks, "rustup"), CheckStatus::Missing);
        assert_eq!(*status_of(&checks, "git"), CheckStatus::Missing);

        // Compatible.
        let rustc = ok_tool("rustc 1.88.0", (1, 88, 0));
        let cargo = ok_tool("cargo 1.88.0", (1, 88, 0));
        let rustup = ok_tool("rustup 1.29.0", (1, 29, 0));
        let git = ok_tool("git version 2.40.0", (2, 40, 0));
        let checks = classify(
            Some("x86_64-unknown-linux-gnu"),
            &rustc,
            &cargo,
            &rustup,
            &git,
        );
        assert_eq!(*status_of(&checks, "rustc"), CheckStatus::Ready);
        assert_eq!(*status_of(&checks, "cargo"), CheckStatus::Ready);

        // Incompatible rustc.
        let old = ok_tool("rustc 1.70.0", (1, 70, 0));
        let checks = classify(
            Some("x86_64-unknown-linux-gnu"),
            &old,
            &cargo,
            &rustup,
            &git,
        );
        assert_eq!(*status_of(&checks, "rustc"), CheckStatus::Incompatible);

        // Broken cargo (found, failed).
        let broken = ToolProbe {
            path: None,
            status: ProbeStatus::Broken("exited non-zero".to_string()),
            version: None,
            version_tuple: None,
        };
        let checks = classify(
            Some("x86_64-unknown-linux-gnu"),
            &rustc,
            &broken,
            &rustup,
            &git,
        );
        assert_eq!(*status_of(&checks, "cargo"), CheckStatus::Broken);

        // Rustup missing but compatible system toolchain:
        // Optional, never a required failure.
        let checks = classify(
            Some("x86_64-unknown-linux-gnu"),
            &rustc,
            &cargo,
            &ToolProbe::missing(),
            &git,
        );
        assert_eq!(*status_of(&checks, "rustup"), CheckStatus::Optional);

        // Unsupported host.
        let checks = classify(None, &rustc, &cargo, &rustup, &git);
        assert_eq!(*status_of(&checks, "host"), CheckStatus::Unsupported);
    }

    #[test]
    fn json_is_well_formed_and_escapes() {
        let missing = ToolProbe::missing();
        let host = HostEnv {
            os: "linux".into(),
            arch: "x86_64".into(),
            target: Some("x86_64-unknown-linux-gnu"),
            cargo_home: std::path::PathBuf::from("/tmp/.cargo"),
            rustup_home: std::path::PathBuf::from("/tmp/.rustup"),
            path_var: Default::default(),
        };
        let report = DoctorReport {
            host,
            rustc: missing.clone(),
            cargo: missing.clone(),
            checks: classify(
                Some("x86_64-unknown-linux-gnu"),
                &ToolProbe::missing(),
                &ToolProbe::missing(),
                &ToolProbe::missing(),
                &ToolProbe::missing(),
            ),
        };
        let json = report.render_json();
        assert!(json.contains("\"rust_ready\":false"), "{json}");
        assert!(json.contains("\"exit_code\":1"), "{json}");
        assert!(json.contains("\"status\":\"missing\""), "{json}");
        // Escaping sanity: quotes/backslashes in detail.
        assert_eq!(json_str("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
    }
}
