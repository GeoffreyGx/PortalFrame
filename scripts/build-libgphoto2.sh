#!/usr/bin/env bash
# Build libgphoto2 with PortalFrame's patches (patches/libgphoto2/*.patch) into
# target/libgphoto2. build.rs links against it when it exists, and
# bundle-macos.sh ships it, so the app gets data the stock library throws away
# (e.g. the Canon EOS electronic level, see the "pfeosextra" setting).
#
#   ./scripts/build-libgphoto2.sh        # once; re-run after changing a patch
#
# Needs (macOS): brew install libusb libexif jpeg-turbo libtool gettext pkgconf
# Remove target/libgphoto2 to go back to the system libgphoto2.
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD

VERSION=2.5.34
SHA256=51993f5d9bfb6b4e5925cbbe5883085791bff6f81bcacb8ffe1b783ce76d586a
URL=https://github.com/gphoto/libgphoto2/releases/download/v$VERSION/libgphoto2-$VERSION.tar.xz
SRC=$ROOT/target/libgphoto2-src
PREFIX=$ROOT/target/libgphoto2

mkdir -p "$SRC"
TARBALL=$SRC/libgphoto2-$VERSION.tar.xz
[[ -f $TARBALL ]] || curl -sSLf -o "$TARBALL" "$URL"
echo "$SHA256  $TARBALL" | shasum -a 256 -c - >/dev/null || { echo "Checksum mismatch for $TARBALL"; exit 1; }

# Fresh source tree every time, so patches always apply to pristine code
rm -rf "$SRC/libgphoto2-$VERSION"
tar -xf "$TARBALL" -C "$SRC"
cd "$SRC/libgphoto2-$VERSION"
for p in "$ROOT"/patches/libgphoto2/*.patch; do
  echo "Applying $(basename "$p")"
  patch -p1 --quiet < "$p"
done

if [[ $(uname) == Darwin ]]; then
  for dep in libtool gettext; do
    d=$(brew --prefix "$dep")
    export CPPFLAGS="${CPPFLAGS:-} -I$d/include"
    export LDFLAGS="${LDFLAGS:-} -L$d/lib"
  done
fi

./configure --prefix="$PREFIX" --disable-dependency-tracking --disable-silent-rules --disable-nls \
  --without-libxml-2.0 --without-gdlib >"$SRC/configure.log" 2>&1 ||
  { tail -30 "$SRC/configure.log"; exit 1; }
make -j"$(sysctl -n hw.ncpu 2>/dev/null || nproc)" >"$SRC/make.log" 2>&1 || { tail -40 "$SRC/make.log"; exit 1; }
rm -rf "$PREFIX"
make install >"$SRC/install.log" 2>&1 || { tail -30 "$SRC/install.log"; exit 1; }
echo "Installed patched libgphoto2 $VERSION in $PREFIX"
echo "Run 'cargo build' (or bundle-macos.sh) to use it."
