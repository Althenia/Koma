#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$REPO_ROOT"

TARGET="aarch64-apple-darwin"
OUT_DIR="${OUT_DIR:-$REPO_ROOT/target}"
SKIP_CHECKS=0
VERSION_ARG=""
COMMIT_ARG=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --skip-checks) SKIP_CHECKS=1; shift ;;
        --out-dir) OUT_DIR="$2"; shift 2 ;;
        --version) VERSION_ARG="$2"; shift 2 ;;
        --commit) COMMIT_ARG="$2"; shift 2 ;;
        *) echo "Unknown option: $1" >&2; exit 2 ;;
    esac
done

VERSION="$(sed -nE 's/^version = "([0-9]+\.[0-9]+\.[0-9]+)"$/\1/p' Cargo.toml | head -n 1)"
if [[ -z "$VERSION" ]]; then
    echo "Expected a numeric workspace version in Cargo.toml" >&2
    exit 1
fi
if [[ -n "$VERSION_ARG" && "$VERSION_ARG" != "$VERSION" ]]; then
    echo "Version argument ($VERSION_ARG) does not match Cargo.toml ($VERSION)" >&2
    exit 1
fi

COMMIT="${COMMIT_ARG:-${KOMA_GIT_SHA:-$(git rev-parse --short=12 HEAD 2>/dev/null || echo unknown)}}"
if [[ ! "$COMMIT" =~ ^([a-f0-9]{7,40}|unknown)$ ]]; then
    echo "Expected a git commit hash, got: $COMMIT" >&2
    exit 1
fi
export KOMA_GIT_SHA="$COMMIT"

if [[ "$SKIP_CHECKS" -eq 0 ]]; then
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets --target "$TARGET" --locked -- -D warnings
    cargo test --workspace --target "$TARGET" --locked
fi

cargo build --release --target "$TARGET" --locked -p koma-desktop

CARGO_TARGET="${CARGO_TARGET_DIR:-$REPO_ROOT/target}"
BIN_PATH="$CARGO_TARGET/$TARGET/release/koma-desktop"
if [[ ! -f "$BIN_PATH" ]]; then
    BIN_PATH="$(cargo metadata --format-version 1 --no-deps | python3 -B -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')/$TARGET/release/koma-desktop"
fi
if [[ ! -f "$BIN_PATH" ]]; then
    echo "Missing built binary at $BIN_PATH" >&2
    exit 1
fi

mkdir -p "$OUT_DIR"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/koma-macos-XXXXXX")"
cleanup() {
    rm -rf "$WORK"
}
trap cleanup EXIT

APP="$WORK/Koma.app"
CONTENTS="$APP/Contents"
MACOS_DIR="$CONTENTS/MacOS"
RES_DIR="$CONTENTS/Resources"
DOCS_DIR="$RES_DIR/docs"
mkdir -p "$MACOS_DIR" "$DOCS_DIR"

cp "$BIN_PATH" "$MACOS_DIR/Koma"
chmod 755 "$MACOS_DIR/Koma"

swiftc -O -target arm64-apple-macos13.0 \
    -framework AppKit -framework WebKit \
    -o "$MACOS_DIR/KomaSignIn" \
    "$REPO_ROOT/apps/desktop/SignIn.swift"
chmod 755 "$MACOS_DIR/KomaSignIn"

ICONSET="$WORK/Koma.iconset"
mkdir -p "$ICONSET"
BRAND="$REPO_ROOT/apps/desktop/assets/brand"
cp "$BRAND/koma-16.png" "$ICONSET/icon_16x16.png"
cp "$BRAND/koma-32.png" "$ICONSET/icon_16x16@2x.png"
cp "$BRAND/koma-32.png" "$ICONSET/icon_32x32.png"
cp "$BRAND/koma-64.png" "$ICONSET/icon_32x32@2x.png"
cp "$BRAND/koma-128.png" "$ICONSET/icon_128x128.png"
cp "$BRAND/koma-256.png" "$ICONSET/icon_128x128@2x.png"
cp "$BRAND/koma-256.png" "$ICONSET/icon_256x256.png"
sips -z 512 512 "$BRAND/koma-256.png" --out "$ICONSET/icon_256x256@2x.png" >/dev/null
cp "$ICONSET/icon_256x256@2x.png" "$ICONSET/icon_512x512.png"
sips -z 1024 1024 "$BRAND/koma-256.png" --out "$ICONSET/icon_512x512@2x.png" >/dev/null
iconutil -c icns "$ICONSET" -o "$RES_DIR/Koma.icns"

cp "$BRAND/lockup-light.png" "$RES_DIR/lockup-light.png"
cp "$BRAND/lockup-dark.png" "$RES_DIR/lockup-dark.png"
cp "$REPO_ROOT/docs/GPUI-LICENSE" \
   "$REPO_ROOT/docs/INSTALL-GUIDE.md" \
   "$REPO_ROOT/docs/LICENSES.md" \
   "$REPO_ROOT/apps/desktop/assets/fonts/OFL.txt" \
   "$REPO_ROOT/apps/desktop/assets/fonts/OFL-NotoSansCJK.txt" \
   "$DOCS_DIR/"

printf 'APPL????' > "$CONTENTS/PkgInfo"

cat > "$CONTENTS/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>Koma</string>
    <key>CFBundleExecutable</key>
    <string>Koma</string>
    <key>CFBundleIconFile</key>
    <string>Koma</string>
    <key>CFBundleIdentifier</key>
    <string>com.althenia.koma</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Koma</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundleVersion</key>
    <string>${VERSION}</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.utilities</string>
    <key>LSMinimumSystemVersion</key>
    <string>13.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSSupportsAutomaticGraphicsSwitching</key>
    <true/>
    <key>CFBundleURLTypes</key>
    <array>
        <dict>
            <key>CFBundleURLName</key>
            <string>Koma Gallery Link</string>
            <key>CFBundleURLSchemes</key>
            <array>
                <string>koma-gallery</string>
            </array>
        </dict>
    </array>
</dict>
</plist>
EOF

codesign --force --sign - "$MACOS_DIR/KomaSignIn"
codesign --force --sign - "$MACOS_DIR/Koma"
codesign --force --sign - "$APP"
codesign --verify --deep --strict --verbose=2 "$APP"

VERSION_OUTPUT="$("$MACOS_DIR/Koma" --version)"
EXPECTED_VERSION="Koma ${VERSION} (${COMMIT}) ${TARGET}"
if [[ "$VERSION_OUTPUT" != "$EXPECTED_VERSION" ]]; then
    echo "Unexpected version output: $VERSION_OUTPUT (expected $EXPECTED_VERSION)" >&2
    exit 1
fi

set +e
"$MACOS_DIR/KomaSignIn" bad args dark </dev/null >/dev/null 2>&1
RC_BAD=$?
printf 'https://evil.example/\n' | "$MACOS_DIR/KomaSignIn" view isolated dark >/dev/null 2>&1
RC_EVIL=$?
printf 'https://nhentai.net/g/42/\n' | "$MACOS_DIR/KomaSignIn" view isolated dark >/dev/null 2>&1
RC_CLOSE=$?
set -e
if [[ "$RC_BAD" -ne 4 || "$RC_EVIL" -ne 4 || "$RC_CLOSE" -ne 1 ]]; then
    echo "KomaSignIn protocol check failed: bad=$RC_BAD evil=$RC_EVIL close=$RC_CLOSE" >&2
    exit 1
fi

ZIP_STAGE="$WORK/Koma-macos-arm64.zip"
ditto -c -k --sequesterRsrc --keepParent "$APP" "$ZIP_STAGE"

DMG_DIR="$WORK/dmg"
mkdir -p "$DMG_DIR"
ditto "$APP" "$DMG_DIR/Koma.app"
ln -s /Applications "$DMG_DIR/Applications"
DMG_STAGE="$WORK/Koma-${VERSION}-arm64.dmg"
hdiutil create -volname "Koma ${VERSION}" -srcfolder "$DMG_DIR" -ov -format UDZO "$DMG_STAGE" >/dev/null

SBOM_STAGE="$WORK/Koma-${VERSION}-macos-sbom.cdx.json"
python3 -B - "$REPO_ROOT" "$VERSION" "$COMMIT" "$SBOM_STAGE" <<'PY'
import datetime, hashlib, json, pathlib, re, sys

root = pathlib.Path(sys.argv[1])
version = sys.argv[2]
commit = sys.argv[3]
out_path = pathlib.Path(sys.argv[4])

components = []
cur_name = None
cur_ver = None
for line in (root / "Cargo.lock").read_text(encoding="utf-8").splitlines():
    if line == "[[package]]":
        if cur_name and cur_ver:
            components.append({
                "type": "library",
                "name": cur_name,
                "version": cur_ver,
                "purl": f"pkg:cargo/{cur_name}@{cur_ver}",
            })
        cur_name = None
        cur_ver = None
    elif m := re.match(r'^name = "([^"]+)"$', line):
        cur_name = m.group(1)
    elif m := re.match(r'^version = "([^"]+)"$', line):
        cur_ver = m.group(1)
if cur_name and cur_ver:
    components.append({
        "type": "library",
        "name": cur_name,
        "version": cur_ver,
        "purl": f"pkg:cargo/{cur_name}@{cur_ver}",
    })

for font in (
    "Geist-Regular.ttf",
    "Geist-SemiBold.ttf",
    "GeistPixelSquare.ttf",
    "NotoSansCJKsc-Regular.otf",
):
    digest = hashlib.sha256((root / "apps/desktop/assets/fonts" / font).read_bytes()).hexdigest()
    components.append({
        "type": "file",
        "name": font,
        "hashes": [{"alg": "SHA-256", "content": digest}],
        "licenses": [{"license": {"id": "OFL-1.1"}}],
    })

sbom = {
    "bomFormat": "CycloneDX",
    "specVersion": "1.5",
    "version": 1,
    "metadata": {
        "timestamp": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "component": {
            "type": "application",
            "name": "Koma",
            "version": f"{version}+{commit}",
        },
    },
    "components": components,
}
out_path.write_text(json.dumps(sbom, indent=2) + "\n", encoding="utf-8")
PY

rm -rf "$OUT_DIR/Koma.app"
ditto "$APP" "$OUT_DIR/Koma.app"
mv -f "$ZIP_STAGE" "$OUT_DIR/Koma-macos-arm64.zip"
mv -f "$DMG_STAGE" "$OUT_DIR/Koma-${VERSION}-arm64.dmg"
mv -f "$SBOM_STAGE" "$OUT_DIR/Koma-${VERSION}-macos-sbom.cdx.json"

echo "Built macOS ARM64 artifacts in $OUT_DIR:"
ls -lh "$OUT_DIR/Koma-${VERSION}-arm64.dmg" "$OUT_DIR/Koma-macos-arm64.zip" "$OUT_DIR/Koma-${VERSION}-macos-sbom.cdx.json"
