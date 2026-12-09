#!/usr/bin/env bash
# Build release artifacts into dist/:
#   cgtop-<ver>-<target>.tar.gz   static binary + docs + examples
#   cgtop_<ver>_<arch>.deb       Debian/Ubuntu package (/usr/bin/cgtop)
#   SHA256SUMS
# Usage:  MAINTAINER="Name <email>" packaging/build-release.sh   [TARGET=…]
set -euo pipefail
cd "$(dirname "$0")/.."

TARGET=${TARGET:-x86_64-unknown-linux-musl}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
case "$TARGET" in
  x86_64-*)  ARCH=amd64 ;;
  aarch64-*) ARCH=arm64 ;;
  *)         echo "unsupported target $TARGET" >&2; exit 1 ;;
esac
MAINTAINER=${MAINTAINER:-"kaiwang13 <13238750+kaiwang13@users.noreply.github.com>"}

# Release binaries carry no local paths (panic locations name source files):
# map the cargo home and this checkout to neutral prefixes.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$PWD=/build"
cargo build --release --locked --target "$TARGET"
BIN="target/$TARGET/release/cgtop"
DOCS=(README.md CHANGELOG.md LICENSE-MIT LICENSE-APACHE examples/config.toml examples/hosts)

rm -rf dist && mkdir -p dist

# --- tarball -------------------------------------------------------------
NAME="cgtop-$VERSION-$TARGET"
mkdir -p "dist/$NAME"
install -m 0755 "$BIN" "dist/$NAME/cgtop"
install -m 0644 "${DOCS[@]}" "dist/$NAME/"
tar -C dist -czf "dist/$NAME.tar.gz" "$NAME"
rm -rf "dist/$NAME"

# --- .deb ------------------------------------------------------------------
PKG="dist/pkg"
mkdir -p "$PKG/DEBIAN" "$PKG/usr/bin" "$PKG/usr/share/doc/cgtop"
install -m 0755 "$BIN" "$PKG/usr/bin/cgtop"
install -m 0644 "${DOCS[@]}" "$PKG/usr/share/doc/cgtop/"
cat > "$PKG/DEBIAN/control" <<CONTROL
Package: cgtop
Version: $VERSION
Section: admin
Priority: optional
Architecture: $ARCH
Maintainer: $MAINTAINER
Depends: openssh-client
Installed-Size: $(du -k -s "$PKG/usr" | cut -f1)
Homepage: https://github.com/kaiwang13/cgtop
Description: live CPU, RAM, /dev/shm, GPU and VRAM of every server on one screen
 Agentless cluster monitor: one SSH session per server streams metrics from an
 in-memory collector (nothing is installed on the servers).  The layout adapts
 to the window so that every server stays visible on a single screen.
CONTROL
cat > "$PKG/usr/share/doc/cgtop/copyright" <<COPYRIGHT
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: cgtop
Source: https://github.com/kaiwang13/cgtop

Files: *
Copyright: 2026 the cgtop authors
License: MIT or Apache-2.0
 See /usr/share/doc/cgtop/LICENSE-MIT and /usr/share/doc/cgtop/LICENSE-APACHE.
COPYRIGHT
dpkg-deb --root-owner-group --build "$PKG" "dist/cgtop_${VERSION}_${ARCH}.deb" >/dev/null
rm -rf "$PKG"

(cd dist && sha256sum -- * > SHA256SUMS)
ls -l dist
