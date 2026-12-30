#!/bin/sh
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

VERSION="$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)".*/\1/')"
ARCH="$(uname -m)"
NAME="wattdeck-${VERSION}-${ARCH}"
STAGE="dist/${NAME}"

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

# 1. Portable tar.gz
tar -C dist -czf "dist/${NAME}.tar.gz" "${NAME}"

# 2. Portable Type-2 AppImage (if mksquashfs and curl are available)
if command -v mksquashfs >/dev/null 2>&1; then
  RUNTIME="dist/runtime-${ARCH}"
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL -o "$RUNTIME" "https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-${ARCH}"
    APPDIR="dist/AppDir"
    mkdir -p "$APPDIR/usr/bin"
    cp "$STAGE/wattdeck" "$APPDIR/usr/bin/wattdeck"
    cp assets/wattdeck.desktop "$APPDIR/wattdeck.desktop"
    cp assets/wattdeck.svg "$APPDIR/wattdeck.svg"
    ln -sf wattdeck.svg "$APPDIR/.DirIcon"
    cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/wattdeck" "$@"
EOF
    chmod 755 "$APPDIR/AppRun" "$APPDIR/usr/bin/wattdeck"
    mksquashfs "$APPDIR" "dist/${NAME}.squashfs" -root-owned -noappend -comp zstd -Xcompression-level 15 -no-progress
    cat "$RUNTIME" "dist/${NAME}.squashfs" > "dist/${NAME}.AppImage"
    chmod 755 "dist/${NAME}.AppImage"
    rm -rf "$APPDIR" "dist/${NAME}.squashfs" "$RUNTIME"
  fi
fi

rm -rf "$STAGE"
ls -lh dist/
