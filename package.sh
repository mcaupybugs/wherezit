#!/bin/bash
# Builds Wherezit.app and packs it into dist/ for a release. With --install, also puts it in Applications.
set -euo pipefail
cd "$(dirname "$0")"
[ ! -f env.sh ] || source env.sh
export MACOSX_DEPLOYMENT_TARGET=14.0
export COPYFILE_DISABLE=1
detector="${WHEREZIT_MODELS:-models}/icon_detect_v3.mlpackage"
[ -d "$detector" ] || { echo "The icon detector is missing. Run ./get-detector.sh first." >&2; exit 1; }

cargo build --release
app=dist/Wherezit.app
rm -rf dist
mkdir -p "$app/Contents/MacOS" "$app/Contents/Frameworks" "$app/Contents/Resources"
cp Info.plist "$app/Contents/"
cp assets/Wherezit.icns assets/icon_detect_v3.LICENSE LICENSE "$app/Contents/Resources/"
cp -RX "$detector" "$app/Contents/Resources/"
find "$app" -name '._*' -delete
cp "${CARGO_TARGET_DIR:-target}/release/wherezit" "$app/Contents/MacOS/"

# Where this build looks for its speech library. The app gets its own copies.
libraries=$(otool -l "$app/Contents/MacOS/wherezit" | awk '$1 == "path" && $2 ~ /^\// {print $2; exit}')
for library in libtranscribe.0.6 libggml.1 libggml-base.1 libggml-cpu.1 libggml-metal.1; do
  cp -L "$libraries/$library.dylib" "$app/Contents/Frameworks/"
done
install_name_tool -delete_rpath "$libraries" "$app/Contents/MacOS/wherezit" 2>/dev/null

chmod -R u+w,go+rX "$app"
xattr -cr "$app"
codesign --force --sign - "$app"/Contents/Frameworks/*.dylib
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
tar -czf dist/wherezit-macos-arm64.tar.gz -C dist Wherezit.app
if [ "${1:-}" = --install ]; then
  rm -rf /Applications/Wherezit.app
  cp -R "$app" /Applications/
fi
ls -lh dist
