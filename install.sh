#!/bin/sh
# Installs the latest graphinho release for this machine.
# Usage: curl -fsSL https://raw.githubusercontent.com/Raphalsk050/Graphinho/main/install.sh | sh
set -eu

repo="Raphalsk050/Graphinho"
dest="${GRAPHINHO_INSTALL:-$HOME/.local/bin}"

os=$(uname -s)
arch=$(uname -m)
case "$arch" in
  x86_64 | amd64) arch=x86_64 ;;
  arm64 | aarch64) arch=aarch64 ;;
  *) echo "unsupported architecture: $arch" >&2; exit 1 ;;
esac
case "$os" in
  Linux) target="$arch-unknown-linux-musl" ;;
  Darwin) target="$arch-apple-darwin" ;;
  *) echo "unsupported system: $os (on Windows use install.ps1)" >&2; exit 1 ;;
esac

url="https://github.com/$repo/releases/latest/download/graphinho-$target.tar.gz"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

echo "downloading $url"
curl -fsSL "$url" -o "$tmp/graphinho.tar.gz"
tar -xzf "$tmp/graphinho.tar.gz" -C "$tmp"
mkdir -p "$dest"
mv "$tmp/graphinho" "$dest/graphinho"
chmod +x "$dest/graphinho"

echo "installed $("$dest/graphinho" --version) to $dest/graphinho"
case ":$PATH:" in
  *":$dest:"*) ;;
  *) echo "add $dest to your PATH to run it as 'graphinho'" ;;
esac
