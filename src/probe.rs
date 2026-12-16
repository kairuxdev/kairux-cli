//! Toolchain probing: existence is not proof (§7), so
//! every check executes the tool and inspects its output
//! under a bounded timeout.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Minimum supported Rust version (pinned SDK contract).
pub const MIN_RUST: (u32, u32, u32) = (1, 88, 0);

#[derive(Clone, Debug, PartialEq)]
pub enum ProbeStatus {
    /// Executable ran successfully.
    Ok,
    /// Not found on any searched path.
    Missing,
    /// Found but failed, timed out, or output unparseable.
    Broken(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolProbe {
    pub path: Option<PathBuf>,
    pub status: ProbeStatus,
    pub version: Option<String>,
    pub version_tuple: Option<(u32, u32, u32)>,
}

impl ToolProbe {
    pub fn missing() -> Self {
        Self {
            path: None,
            status: ProbeStatus::Missing,
            version: None,
            version_tuple: None,
        }
    }

    pub fn compatible(&self) -> bool {
        self.version_tuple.is_some_and(|v| v >= MIN_RUST)
    }
}

/// Splits a PATH-style variable into directories.
pub fn path_dirs(path_var: &OsString) -> Vec<PathBuf> {
    std::env::split_paths(path_var).collect()
}

/// Resolves `name` (plus `.exe` on Windows) in `dirs`.
/// Existence + executable bit (Unix) required.
pub fn resolve_in_dirs(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let mut candidates: Vec<String> = vec![name.to_string()];
    if cfg!(windows) {
        candidates.push(format!("{name}.exe"));
    }
    for dir in dirs {
        for cand in &candidates {
            let path = dir.join(cand);
            if is_executable_file(&path) {
                // Prefer the bare name on Windows too, but
                // `.exe` is what the loader needs there.
                return Some(path);
            }
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Runs a command with a hard timeout (kills on expiry).
/// Returns stdout+stderr text and success flag. Polling
/// `try_wait` (version outputs are tiny, far below pipe
/// capacity, so no reader threads are needed).
pub fn run_bounded(cmd: &mut Command, timeout: Duration) -> Result<(String, bool), String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("spawn failed: {e}"))?;
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_status)) => {
                let output = child
                    .wait_with_output()
                    .map_err(|e| format!("wait failed: {e}"))?;
                let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
                text.push_str(&String::from_utf8_lossy(&output.stderr));
                return Ok((text, output.status.success()));
            }
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("timeout after {}s", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(format!("wait failed: {e}")),
        }
    }
}

/// Probes `--version` for a tool resolved from `dirs`.
pub fn probe_tool(name: &str, dirs: &[PathBuf], timeout: Duration) -> ToolProbe {
    let Some(path) = resolve_in_dirs(name, dirs) else {
        return ToolProbe::missing();
    };
    let mut cmd = Command::new(&path);
    cmd.arg("--version");
    match run_bounded(&mut cmd, timeout) {
        Ok((text, true)) => {
            let first = text.lines().next().unwrap_or("").trim().to_string();
            ToolProbe {
                version_tuple: parse_version_tuple(&first),
                version: Some(first),
                path: Some(path),
                status: ProbeStatus::Ok,
            }
        }
        Ok((text, false)) => ToolProbe {
            path: Some(path),
            status: ProbeStatus::Broken(format!(
                "exited non-zero: {}",
                text.lines().next().unwrap_or("").trim()
            )),
            version: None,
            version_tuple: None,
        },
        Err(reason) => ToolProbe {
            path: Some(path),
            status: ProbeStatus::Broken(reason),
            version: None,
            version_tuple: None,
        },
    }
}

/// Coherent rustc+cargo pair (KRA.2 F-06): both tools are
/// resolved from the SAME source whenever possible, in
/// priority order: rustup shims (CARGO_HOME/bin — these
/// honor rust-toolchain.toml overrides), PATH, then a
/// single toolchain bin directory. Independent per-tool
/// resolution across unrelated installations (which could
/// mix versions) is only a last-resort fallback and is
/// labeled as such.
#[derive(Clone, Debug, PartialEq)]
pub struct PairProbe {
    pub rustc: ToolProbe,
    pub cargo: ToolProbe,
    pub source: &'static str,
}

pub fn probe_coherent_pair(
    sources: &[(&'static str, Vec<PathBuf>)],
    timeout: Duration,
) -> PairProbe {
    for (label, dirs) in sources {
        if resolve_in_dirs("rustc", dirs).is_some() && resolve_in_dirs("cargo", dirs).is_some() {
            return PairProbe {
                rustc: probe_tool("rustc", dirs, timeout),
                cargo: probe_tool("cargo", dirs, timeout),
                source: label,
            };
        }
    }
    // Mixed fallback: resolve each tool independently.
    let all: Vec<PathBuf> = sources.iter().flat_map(|(_, d)| d.clone()).collect();
    PairProbe {
        rustc: probe_tool("rustc", &all, timeout),
        cargo: probe_tool("cargo", &all, timeout),
        source: "mixed-fallback",
    }
}

/// Bounded native compile+link probe (KRA.3 §7): asks the
/// resolved rustc to build a trivial program end-to-end in
/// a fresh temp dir. This is the only honest evidence that
/// the native linker environment works — executable or
/// installer presence alone is not proof.
pub fn link_probe(rustc_path: &Path) -> Result<String, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("kairux-linkprobe-{}-{nanos}", std::process::id()));
    let result = (|| -> Result<String, String> {
        std::fs::create_dir_all(&dir).map_err(|e| format!("temp dir: {e}"))?;
        let src = dir.join("probe.rs");
        std::fs::write(&src, "fn main() {}\n").map_err(|e| format!("write probe: {e}"))?;
        let exe = dir.join(if cfg!(windows) { "probe.exe" } else { "probe" });
        let mut cmd = Command::new(rustc_path);
        cmd.arg(&src).arg("-o").arg(&exe);
        let (text, ok) = run_bounded(&mut cmd, Duration::from_secs(60))?;
        if !ok {
            return Err(format!(
                "link probe failed: {}",
                text.lines().next().unwrap_or("rustc exited non-zero")
            ));
        }
        if !exe.is_file() {
            return Err("link probe produced no executable".to_string());
        }
        Ok(text.lines().next().unwrap_or("linked").trim().to_string())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// Parses `rustc 1.88.0 (abc123 2025-01-01)` / `cargo 1.88.0`
/// style output. Also accepts `1.88` (patch defaults 0).
pub fn parse_version_tuple(text: &str) -> Option<(u32, u32, u32)> {
    for token in text.split(|c: char| !(c.is_ascii_digit() || c == '.')) {
        if token.is_empty() {
            continue;
        }
        let parts: Vec<&str> = token.split('.').collect();
        if parts.len() == 3 || parts.len() == 2 {
            let nums: Option<Vec<u32>> = parts.iter().map(|p| p.parse().ok()).collect();
            if let Some(mut nums) = nums {
                while nums.len() < 3 {
                    nums.push(0);
                }
                // Reject date-like triples (2025-01-01 style
                // tokens rarely reach here; a year-first
                // triple is not a semver).
                if nums[0] < 1000 {
                    return Some((nums[0], nums[1], nums[2]));
                }
            }
        }
    }
    None
}

/// Reads `channel = "..."` from a rust-toolchain.toml text.
pub fn toolchain_channel(text: &str) -> Option<String> {
    // Handles both `channel = "1.88"` and
    // `[toolchain]\nchannel = "stable"` shapes (line scan).
    for line in text.lines() {
        let line = line.trim();
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == "channel"
        {
            let v = value.trim().trim_matches('"').trim();
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

/// Module-level cache of the resolved cargo program path
/// (set by preflight; process-local resolution, §9).
static CARGO_PROGRAM: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn set_cargo_program(path: PathBuf) {
    let _ = CARGO_PROGRAM.set(path);
}

/// The cargo executable for subprocesses: the preflight-
/// resolved path when available, else plain `cargo`.
pub fn cargo_program() -> PathBuf {
    CARGO_PROGRAM
        .get()
        .cloned()
        .unwrap_or_else(|| PathBuf::from("cargo"))
}

/// PATH value with the resolved cargo bin dir prepended
/// (for child processes such as the Android build script).
pub fn augmented_path(current: &OsString, cargo_bin: Option<&Path>) -> OsString {
    let Some(bin) = cargo_bin else {
        return current.clone();
    };
    let mut dirs = vec![bin.to_path_buf()];
    dirs.extend(std::env::split_paths(current));
    std::env::join_paths(dirs).unwrap_or_else(|_| current.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parsing() {
        assert_eq!(
            parse_version_tuple("rustc 1.88.0 (abc 2025-01-01)"),
            Some((1, 88, 0))
        );
        assert_eq!(
            parse_version_tuple("cargo 1.100.1 (hash)"),
            Some((1, 100, 1))
        );
        assert_eq!(parse_version_tuple("rustc 1.88 (abc)"), Some((1, 88, 0)));
        assert_eq!(parse_version_tuple("no version here"), None);
        assert_eq!(parse_version_tuple("rustc 0.70.0"), Some((0, 70, 0)));
        let p = ToolProbe {
            path: None,
            status: ProbeStatus::Ok,
            version: None,
            version_tuple: Some((1, 87, 9)),
        };
        assert!(!p.compatible());
    }

    #[test]
    fn toolchain_channel_scan() {
        assert_eq!(
            toolchain_channel("[toolchain]\nchannel = \"1.88\"\n"),
            Some("1.88".to_string())
        );
        assert_eq!(
            toolchain_channel("channel = \"stable\""),
            Some("stable".to_string())
        );
        assert_eq!(toolchain_channel("[profile]\ndebug = true"), None);
    }

    #[cfg(unix)]
    fn fake_tool(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&path).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&path, perms).unwrap();
        }
        path
    }

    #[cfg(unix)]
    #[test]
    fn coherent_pair_prefers_single_source() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let base =
            std::env::temp_dir().join(format!("kairux-pair-test-{}-{nanos}", std::process::id()));
        let (a, b, c) = (base.join("a"), base.join("b"), base.join("c"));
        for d in [&a, &b, &c] {
            std::fs::create_dir_all(d).unwrap();
        }
        // a: rustc only (old), b: cargo only (new), c: both coherent.
        fake_tool(&a, "rustc", "#!/bin/sh\necho 'rustc 1.70.0'\n");
        fake_tool(&b, "cargo", "#!/bin/sh\necho 'cargo 1.100.0'\n");
        fake_tool(&c, "rustc", "#!/bin/sh\necho 'rustc 1.100.0'\n");
        fake_tool(&c, "cargo", "#!/bin/sh\necho 'cargo 1.100.0'\n");
        // PATH as one namespace resolves both (the user's
        // PATH is their coherent intent, even if versions
        // differ — doctor reports the incompatibility).
        let pair = probe_coherent_pair(
            &[
                ("path", vec![a.clone(), b.clone()]),
                ("toolchain:c", vec![c.clone()]),
            ],
            Duration::from_secs(10),
        );
        assert_eq!(pair.source, "path");
        assert_eq!(pair.rustc.version_tuple, Some((1, 70, 0)));
        let pair = probe_coherent_pair(
            &[
                ("path-a", vec![a.clone()]),
                ("path-b", vec![b.clone()]),
                ("toolchain:c", vec![c.clone()]),
            ],
            Duration::from_secs(10),
        );
        assert_eq!(pair.source, "toolchain:c");
        assert_eq!(pair.rustc.version_tuple, Some((1, 100, 0)));
        assert!(pair.rustc.compatible() && pair.cargo.version.is_some());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn probe_fixtures_missing_ok_broken_timeout() {
        let dir = std::env::temp_dir().join(format!("kairux-probe-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dirs = vec![dir.clone()];

        // Missing.
        let p = probe_tool("definitely-absent-tool", &dirs, Duration::from_secs(2));
        assert_eq!(p.status, ProbeStatus::Missing);

        // Compatible fake rustc.
        fake_tool(
            &dir,
            "rustc",
            "#!/bin/sh\necho 'rustc 1.88.0 (abc 2025-01-01)'\n",
        );
        let p = probe_tool("rustc", &dirs, Duration::from_secs(2));
        assert_eq!(p.status, ProbeStatus::Ok);
        assert!(p.compatible());

        // Incompatible (old).
        fake_tool(&dir, "rustc", "#!/bin/sh\necho 'rustc 1.70.0 (abc)'\n");
        let p = probe_tool("rustc", &dirs, Duration::from_secs(2));
        assert_eq!(p.version_tuple, Some((1, 70, 0)));
        assert!(!p.compatible());

        // Broken: nonzero exit.
        fake_tool(&dir, "rustc", "#!/bin/sh\necho broken >&2\nexit 3\n");
        let p = probe_tool("rustc", &dirs, Duration::from_secs(2));
        assert!(matches!(p.status, ProbeStatus::Broken(_)));

        // Timeout: sleeping tool must be bounded.
        fake_tool(&dir, "rustc", "#!/bin/sh\nsleep 30\n");
        let start = std::time::Instant::now();
        let p = probe_tool("rustc", &dirs, Duration::from_millis(300));
        assert!(matches!(p.status, ProbeStatus::Broken(_)));
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "bounded: {:?}",
            start.elapsed()
        );

        // Non-executable file does not resolve.
        let plain = dir.join("plainfile");
        std::fs::write(&plain, "hi").unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&plain).unwrap().permissions();
        perms.set_mode(0o644);
        std::fs::set_permissions(&plain, perms).unwrap();
        assert!(resolve_in_dirs("plainfile", &dirs).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
