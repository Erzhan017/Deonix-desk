#!/bin/sh
# Собирает на Mac dist/DeonixDesk-<версия>.dmg для Apple Silicon и Intel.
# Нужны Xcode Command Line Tools, Rust и обе цели:
#   rustup target add aarch64-apple-darwin x86_64-apple-darwin
#
# Без сертификата программа получает локальную подпись. Для настоящей задайте
# SIGN_IDENTITY, например "Developer ID Application: …".
set -eu
cd "$(dirname "$0")/.."
target=${CARGO_TARGET_DIR:-target}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
identity=${SIGN_IDENTITY:--}
export MACOSX_DEPLOYMENT_TARGET=14.0
# Иначе в программу попадут пути с именем пользователя, который её собирал.
CARGO_ENCODED_RUSTFLAGS=$(printf '%s\037%s' "--remap-path-prefix=$HOME=/home" "--remap-path-prefix=$PWD=/deonix-desk")
export CARGO_ENCODED_RUSTFLAGS

cargo build --release --locked --target-dir "$target" \
  --target aarch64-apple-darwin --target x86_64-apple-darwin

# Временная папка нужна потому, что iCloud помечает файлы в «Документах»,
# а codesign программу с такими метками не подписывает.
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
app="$root/Deonix Desk.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create -output "$app/Contents/MacOS/DeonixDesk" \
  "$target/aarch64-apple-darwin/release/jira-desk" \
  "$target/x86_64-apple-darwin/release/jira-desk"
sed "s/@VERSION@/$version/" macos/Info.plist > "$app/Contents/Info.plist"
cp macos/DeonixDesk.icns "$app/Contents/Resources/"

if [ "$identity" = - ]; then
  codesign --force --sign - "$app"
else
  codesign --force --options runtime --timestamp --sign "$identity" "$app"
fi
codesign --verify --strict "$app"

ln -s /Applications "$root/Applications"
mkdir -p dist
dmg=DeonixDesk-$version.dmg
hdiutil create -quiet -ov -format UDZO -volname "Deonix Desk" -srcfolder "$root" "dist/$dmg"
(cd dist && shasum -a 256 "$dmg" > "$dmg.sha256")
echo "dist/$dmg"
