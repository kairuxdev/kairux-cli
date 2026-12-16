#!/usr/bin/env bash
# Kairux CLI bootstrap installer for Linux/macOS (KCLI.1 §27).
# Downloads a verified precompiled binary from GitHub
# Releases; does NOT require Rust or Cargo.
# Usage: ./install.sh [version]   (default: latest release)
set -euo pipefail

VERSION="${1:-${KAIRUX_CLI_VERSION:-latest}}"
REPO="kairuxdev/kairux-cli"
INSTALL_DIR="${KAIRUX_INSTALL_DIR:-$HOME/.local/bin}"

os="$(uname -s)"
arch="$(uname -m)"
case "$os" in
  Linux) os_key=linux ;;
  Darwin) os_key=macos ;;
  *) echo "Unsupported OS: $os" >&2; exit 1 ;;
esac
case "$arch" in
  x86_64|amd64) arch_key=x86_64 ;;
  arm64|aarch64) arch_key=aarch64 ;;
  *) echo "Unsupported architecture: $arch" >&2; exit 1 ;;
esac
target="${arch_key}-unknown-${os_key}"
if [ "$os_key" = linux ]; then target="${arch_key}-unknown-linux-gnu"; fi
if [ "$os_key" = macos ]; then
  if [ "$arch_key" = x86_64 ]; then target="x86_64-apple-darwin"; else target="aarch64-apple-darwin"; fi
fi

archive="kairux-${target}.tar.gz"
if [ -n "${KAIRUX_CLI_RELEASE_BASE:-}" ]; then
  # Test/mirror override: base URL serving the same layout
  # (<archive> and <archive>.sha256). Production default
  # remains the GitHub Releases of kairux-cli.
  base="${KAIRUX_CLI_RELEASE_BASE%/}"
elif [ "$VERSION" = "latest" ]; then
  base="https://github.com/${REPO}/releases/latest/download"
else
  base="https://github.com/${REPO}/releases/download/${VERSION}"
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
echo "Downloading $archive ($VERSION)..."
curl -fsSL --proto '=https' --max-redirs 5 -o "$tmp/$archive" "$base/$archive"
curl -fsSL --proto '=https' --max-redirs 5 -o "$tmp/SHA256SUMS" "$base/SHA256SUMS"

expected="$(awk -v f="$archive" '$2 == f || $2 == "*" f {print $1}' "$tmp/SHA256SUMS" | head -n 1)"
if [ -z "$expected" ]; then
  # Per-artifact checksum files shipped next to archives.
  expected="$(curl -fsSL --proto '=https' --max-redirs 5 "$base/${archive}.sha256" | awk '{print $1}' | head -n 1)"
fi
if command -v sha256sum >/dev/null 2>&1; then
  actual="$(sha256sum "$tmp/$archive" | awk '{print $1}')"
elif command -v shasum >/dev/null 2>&1; then
  actual="$(shasum -a 256 "$tmp/$archive" | awk '{print $1}')"
else
  echo "error: sha256sum or shasum is required to verify the download" >&2
  exit 1
fi
if [ "$actual" != "$expected" ]; then
  echo "error: checksum mismatch (expected $expected, got $actual); refusing to install" >&2
  exit 1
fi
echo "Checksum verified."

mkdir -p "$INSTALL_DIR"
tar -xzf "$tmp/$archive" -C "$tmp"
cp "$tmp/kairux-${target}/kairux" "$INSTALL_DIR/kairux"
chmod +x "$INSTALL_DIR/kairux"
echo "Installed kairux to $INSTALL_DIR/kairux"
echo "Next: run \`kairux setup --yes\` to install the Rust toolchain, then \`kairux new my-app\`."
case ":$PATH:" in
  *":$INSTALL_DIR:"*) ;;
  *) echo "Note: add $INSTALL_DIR to your PATH (e.g. export PATH=\"$INSTALL_DIR:\$PATH\")" ;;
esac
