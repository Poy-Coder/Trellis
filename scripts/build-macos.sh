#!/bin/bash
# Run from a native Apple Silicon or Intel shell with Xcode Command Line Tools.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ "$(uname -s)" == Darwin ]] || { echo 'Run on macOS' >&2; exit 1; }
arch="$(uname -m)"
case "$arch" in
  arm64) target=aarch64-apple-darwin ;;
  x86_64) target=x86_64-apple-darwin ;;
  *) echo "Unsupported CPU: $arch" >&2; exit 1 ;;
esac
[[ "$(rustc -vV | awk '/^host:/ {print $2}')" == "$target" ]] || {
  echo "Use the native Rust host: $target" >&2; exit 1
}
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-14.0}"
export CARGO_TARGET_DIR="$PWD/target"
version="$(node -p "require('./crates/desk/web/package.json').version")"
out="$CARGO_TARGET_DIR/macos"
mkdir -p "$out"
stage="$(mktemp -d "$out/package.XXXXXXXX")"
app="$stage/Trellis.app"
bin="$app/Contents/MacOS"
res="$app/Contents/Resources"
mkdir -p "$bin" "$res"

(cd crates/desk/web && npm ci --no-audit --no-fund && npm run build)
if [[ "${1:-}" == --test ]]; then
  # macOS can expose TMPDIR through /var, a symlink to /private/var.
  # Use the physical location for isolated fixtures, like a real local source.
  TMPDIR="$(cd "${TMPDIR:-/tmp}" && pwd -P)/"
  export TMPDIR
  node --test "crates/desk/web/tests/*.test.mjs"
  cargo test --locked --release
fi
cargo build --locked --release -p trellis -p hubd
install -m 755 target/release/trellis "$bin/Trellis"
install -m 755 target/release/hubd "$bin/hubd"
for exe in "$bin/Trellis" "$bin/hubd"; do
  lipo "$exe" -verify_arch "$arch"
done

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>io.github.poy-coder.trellis</string>
  <key>CFBundleName</key><string>Trellis</string>
  <key>CFBundleDisplayName</key><string>Trellis</string>
  <key>CFBundleExecutable</key><string>Trellis</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleIconFile</key><string>Trellis.icns</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
  <key>NSDocumentsFolderUsageDescription</key><string>按你的设置读取任务来源，并核对记录中引用的文件。</string>
  <key>NSDownloadsFolderUsageDescription</key><string>核对会话和记忆中引用的下载文件。</string>
  <key>NSDesktopFolderUsageDescription</key><string>核对任务记录中引用的桌面文件。</string>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
icons="$stage/Trellis.iconset"
mkdir "$icons"
for n in 16 32 128 256 512; do
  sips -z "$n" "$n" crates/desk/icon.png --out "$icons/icon_${n}x${n}.png" >/dev/null
  sips -z "$((2*n))" "$((2*n))" crates/desk/icon.png --out "$icons/icon_${n}x${n}@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$res/Trellis.icns"
cp LICENSE "$res/"
cargo fetch --locked --target "$target"
python3 scripts/third_party.py --target "$target" --output "$res/THIRD_PARTY_LICENSES.txt"

# Ad-hoc signing makes the bundle internally verifiable. It is not notarization.
codesign --force --sign - --identifier io.github.poy-coder.trellis.hubd "$bin/hubd"
codesign --force --sign - "$app"
codesign --verify --deep --strict --verbose=2 "$app"
if [[ "${1:-}" == --test ]]; then
  python3 scripts/smoke_macos.py "$app"
fi
archive="Trellis-v${version}-macos-${arch}.zip"
ditto -c -k --keepParent "$app" "$stage/$archive"
mv "$stage/$archive" "$out/$archive"
shasum -a 256 "$out/$archive"
