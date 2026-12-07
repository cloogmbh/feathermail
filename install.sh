#!/bin/sh
# Installs the latest feathermail release for macOS or Linux.
#   curl -fsSL https://raw.githubusercontent.com/cloogmbh/feathermail/main/install.sh | sh
# FEATHERMAIL_VERSION=0.2.0 pins a version, FEATHERMAIL_INSTALL_DIR changes the target directory.
set -eu

repo="cloogmbh/feathermail"
dir="${FEATHERMAIL_INSTALL_DIR:-$HOME/.local/bin}"

case "$(uname -s)" in
  Darwin) os="apple-darwin" ;;
  Linux) os="unknown-linux-musl" ;;
  *) echo "feathermail: unsupported system $(uname -s); download a binary from https://github.com/$repo/releases" >&2; exit 1 ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch="x86_64" ;;
  arm64 | aarch64) arch="aarch64" ;;
  *) echo "feathermail: unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac

asset="feathermail-$arch-$os.tar.gz"
if [ -n "${FEATHERMAIL_VERSION:-}" ]; then
  base="https://github.com/$repo/releases/download/v${FEATHERMAIL_VERSION#v}"
else
  base="https://github.com/$repo/releases/latest/download"
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
curl -fsSL "$base/$asset" -o "$tmp/$asset"
curl -fsSL "$base/SHA256SUMS" -o "$tmp/SHA256SUMS"

expected="$(grep " $asset\$" "$tmp/SHA256SUMS" | cut -d ' ' -f 1)"
if command -v sha256sum >/dev/null 2>&1; then
  actual="$(sha256sum "$tmp/$asset" | cut -d ' ' -f 1)"
else
  actual="$(shasum -a 256 "$tmp/$asset" | cut -d ' ' -f 1)"
fi
if [ -z "$expected" ] || [ "$expected" != "$actual" ]; then
  echo "feathermail: checksum mismatch for $asset" >&2
  exit 1
fi

tar -xzf "$tmp/$asset" -C "$tmp"
mkdir -p "$dir"
install -m 755 "$tmp/feathermail" "$dir/feathermail"
echo "Installed $("$dir/feathermail" --version) to $dir/feathermail"

if [ -n "${GITHUB_PATH:-}" ]; then
  echo "$dir" >> "$GITHUB_PATH"
fi
case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "Add $dir to your PATH to run feathermail from anywhere." ;;
esac
