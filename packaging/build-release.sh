#!/usr/bin/env bash
# Build release artifacts into dist/:
#   clustertop-<ver>-<target>.tar.gz   static binary + docs + examples
#   clustertop_<ver>_<arch>.deb        Debian/Ubuntu package (/usr/bin/clustertop)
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
MAINTAINER=${MAINTAINER:-"clustertop maintainers <maintainers@example.invalid>"}

cargo build --release --locked --target "$TARGET"
BIN="target/$TARGET/release/clustertop"
DOCS=(README.md CHANGELOG.md examples/config.toml examples/hosts)

rm -rf dist && mkdir -p dist

# --- tarball -------------------------------------------------------------
NAME="clustertop-$VERSION-$TARGET"
mkdir -p "dist/$NAME"
install -m 0755 "$BIN" "dist/$NAME/clustertop"
install -m 0644 "${DOCS[@]}" "dist/$NAME/"
tar -C dist -czf "dist/$NAME.tar.gz" "$NAME"
rm -rf "dist/$NAME"

# --- .deb ------------------------------------------------------------------
PKG="dist/pkg"
mkdir -p "$PKG/DEBIAN" "$PKG/usr/bin" "$PKG/usr/share/doc/clustertop"
install -m 0755 "$BIN" "$PKG/usr/bin/clustertop"
install -m 0644 "${DOCS[@]}" "$PKG/usr/share/doc/clustertop/"
cat > "$PKG/DEBIAN/control" <<CONTROL
Package: clustertop
Version: $VERSION
Section: admin
Priority: optional
Architecture: $ARCH
Maintainer: $MAINTAINER
Depends: openssh-client
Installed-Size: $(du -k -s "$PKG/usr" | cut -f1)
Homepage: https://example.invalid/clustertop
Description: live CPU, RAM, /dev/shm, GPU and VRAM of every server on one screen
 Agentless cluster monitor: one SSH session per server streams metrics from an
 in-memory collector (nothing is installed on the servers).  The layout adapts
 to the window so that every server stays visible on a single screen.
CONTROL
dpkg-deb --root-owner-group --build "$PKG" "dist/clustertop_${VERSION}_${ARCH}.deb" >/dev/null
rm -rf "$PKG"

(cd dist && sha256sum -- * > SHA256SUMS)
ls -l dist
