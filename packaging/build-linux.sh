#!/usr/bin/env bash
# Build static, headless Linux binaries of openTracksDSP and pack them for the installer.
#
#   packaging/build-linux.sh            # aarch64 (Pi Zero 2 W, Pi 3/4/5 64-bit) + armv7 (32-bit Pi OS) + x86_64
#   packaging/build-linux.sh aarch64    # only one architecture
#
# Needs: rustup with the musl targets, zig, cargo-zigbuild (see README, "Raspberry Pi").
# Output: dist/opentracksdsp-linux-<arch>.tar.gz (binary + installer + service file + udev rule;
#         the version is in the folder name inside and in `opentracksdsp --version`)
set -euo pipefail
cd "$(dirname "$0")/.."

[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
[ -d "$HOME/zig" ] && export PATH="$HOME/zig:$PATH"
# keep the build out of a Windows folder when run from WSL (much faster)
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/opentracksdsp-target}"

version=$(tr -d '\r' < Cargo.toml | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)
arches=("$@")
[ ${#arches[@]} -eq 0 ] && arches=(aarch64 armv7 x86_64)

mkdir -p dist
for arch in "${arches[@]}"; do
  case "$arch" in
    aarch64) triple=aarch64-unknown-linux-musl ;;
    armv7)   triple=armv7-unknown-linux-musleabihf ;;
    x86_64)  triple=x86_64-unknown-linux-musl ;;
    *) echo "unknown architecture: $arch (aarch64, armv7, x86_64)" >&2; exit 1 ;;
  esac
  echo "== $arch ($triple)"
  cargo zigbuild --release --no-default-features --target "$triple"
  stage=$(mktemp -d)
  name="opentracksdsp-$version-linux-$arch"
  mkdir -p "$stage/$name"
  cp "$CARGO_TARGET_DIR/$triple/release/opentracksdsp" "$stage/$name/"
  cp packaging/install.sh packaging/opentracksdsp.service packaging/99-opentracksdsp.rules "$stage/$name/"
  chmod +x "$stage/$name/install.sh" "$stage/$name/opentracksdsp"
  tar -C "$stage" -czf "dist/opentracksdsp-linux-$arch.tar.gz" "$name"
  rm -rf "$stage"
  ls -l "dist/opentracksdsp-linux-$arch.tar.gz"
done
