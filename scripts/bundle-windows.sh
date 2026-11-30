#!/usr/bin/env bash
# Build a self-contained Windows folder. Run inside an MSYS2 **MINGW64** shell:
#   pacman -S --needed mingw-w64-x86_64-libgphoto2 mingw-w64-x86_64-pkgconf mingw-w64-x86_64-rust
#   ./scripts/bundle-windows.sh
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release
OUT=dist/PortalFrame
rm -rf "$OUT" && mkdir -p "$OUT"
cp target/release/portalframe.exe "$OUT/PortalFrame.exe"

# libgphoto2 loads camera + port drivers at runtime; ship them next to the exe
GPV=$(pkg-config --modversion libgphoto2)
PREFIX=$(pkg-config --variable=prefix libgphoto2)
cp -r "$PREFIX/lib/libgphoto2/$GPV" "$OUT/libgphoto2"
cp -r "$PREFIX/lib/libgphoto2_port/"*/ "$OUT/libgphoto2_port"

# Copy every non-system DLL the exe and the drivers depend on
for f in "$OUT/PortalFrame.exe" "$OUT"/libgphoto2/*.dll "$OUT"/libgphoto2_port/*.dll; do
  ldd "$f" | awk '/mingw64/ {print $3}'
done | sort -u | xargs -I{} cp -n {} "$OUT/"
echo "Done: $OUT  (zip this folder)"
