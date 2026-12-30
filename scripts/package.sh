#!/bin/sh
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

VERSION="$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)".*/\1/')"
ARCH="$(uname -m)"
STAGE="dist/wattdeck-${VERSION}-${ARCH}"

rm -rf dist
mkdir -p "$STAGE"

cargo build --release
cp target/release/wattdeck "$STAGE/wattdeck"
chmod 755 "$STAGE/wattdeck"

# Make the ELF loader portable across standard glibc Linux distributions (and namiOS /lib64 nix-ld)
patchelf --set-interpreter /lib64/ld-linux-x86-64.so.2 --remove-rpath "$STAGE/wattdeck"

cp assets/wattdeck.desktop "$STAGE/wattdeck.desktop"
cp assets/wattdeck.svg "$STAGE/wattdeck.svg"
cp -r udev "$STAGE/udev"

tar -C dist -czf "dist/wattdeck-${VERSION}-${ARCH}.tar.gz" "wattdeck-${VERSION}-${ARCH}"
rm -rf "$STAGE"

echo "Built: dist/wattdeck-${VERSION}-${ARCH}.tar.gz"
ls -lh "dist/wattdeck-${VERSION}-${ARCH}.tar.gz"
