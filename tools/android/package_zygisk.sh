#!/usr/bin/env bash
# 本地打包 Zygisk 模块 zip（与 .github/workflows/build_zygisk.yml 的 package-module 保持一致）
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

VERSION=$(awk '/^\[package\]/{f=1} f && /^version/{gsub(/"/,"",$3); print $3; exit}' Cargo.toml)
VERSION_CODE=$(echo "$VERSION" | awk -F. '{printf "%d%02d%02d", $1, $2, $3}')

echo "版本: $VERSION (code=$VERSION_CODE)"

MOD=build/zygisk-module
rm -rf "$MOD"
mkdir -p "$MOD/zygisk" "$MOD/META-INF/com/google/android"

cp packaging/zygisk/META-INF/com/google/android/update-binary  "$MOD/META-INF/com/google/android/"
cp packaging/zygisk/META-INF/com/google/android/updater-script "$MOD/META-INF/com/google/android/"
cp packaging/zygisk/verify.sh    "$MOD/verify.sh"
cp packaging/zygisk/customize.sh "$MOD/customize.sh"

# 只打 arm64-v8a（其它 ABI 本地没编）
cp build/aarch64-linux-android/release/libhachimi.so "$MOD/zygisk/arm64-v8a.so"

cat > "$MOD/module.prop" <<EOF
id=hachimi-edge-bv
name=Hachimi Edge-BV
version=v$VERSION
versionCode=$VERSION_CODE
author=Yuweisha
description=Hachimi Edge (BV) Zygisk 模块 — 赛马娘多地区/国服支持
EOF

cd "$MOD"
for f in module.prop customize.sh verify.sh zygisk/*.so; do
  sha256sum "$f" | awk '{print $1}' > "$f.sha256"
done
cd "$ROOT"

ZIP="build/hachimi-edge-bv-zygisk-v$VERSION.zip"
rm -f "$ZIP"
WIN_MOD="$(cygpath -w "$MOD")"
WIN_ZIP="$(cygpath -w "$ROOT/$ZIP")"
powershell -NoProfile -Command "Compress-Archive -Path '$WIN_MOD\\*' -DestinationPath '$WIN_ZIP' -Force" >/dev/null
echo "产出: $ZIP"
ls -lh "$ZIP"
