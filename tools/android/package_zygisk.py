#!/usr/bin/env python3
"""本地打包 Zygisk 模块 zip。

与 .github/workflows/build_zygisk.yml 的 package-module 对齐，但用 Python zipfile
精确控制条目顺序与压缩方式（KernelSU/Magisk 的 busybox unzip 对通配符处理不一致，
必须保证目录条目齐全、update-binary 用 STORED）。
"""
import hashlib
import os
import re
import shutil
import sys
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

def read_version():
    txt = open(os.path.join(ROOT, "Cargo.toml"), encoding="utf-8").read()
    m = re.search(r'^\[package\][\s\S]*?^version\s*=\s*"([^"]+)"', txt, re.M)
    if not m:
        sys.exit("Cargo.toml 里找不到 version")
    return m.group(1)

VERSION = read_version()
parts = VERSION.split(".")
VERSION_CODE = f"{int(parts[0])}{int(parts[1]):02d}{int(parts[2]):02d}" if len(parts) >= 3 else "10503"

MOD = os.path.join(ROOT, "build", "zygisk-module")
shutil.rmtree(MOD, ignore_errors=True)
os.makedirs(os.path.join(MOD, "zygisk"))
os.makedirs(os.path.join(MOD, "META-INF", "com", "google", "android"))

PKG = os.path.join(ROOT, "packaging", "zygisk")
shutil.copy(os.path.join(PKG, "META-INF/com/google/android/update-binary"),
            os.path.join(MOD, "META-INF/com/google/android/update-binary"))
shutil.copy(os.path.join(PKG, "META-INF/com/google/android/updater-script"),
            os.path.join(MOD, "META-INF/com/google/android/updater-script"))
shutil.copy(os.path.join(PKG, "verify.sh"), os.path.join(MOD, "verify.sh"))
shutil.copy(os.path.join(PKG, "customize.sh"), os.path.join(MOD, "customize.sh"))

# ABI -> 构建产物
ABIS = {
    "arm64-v8a": "aarch64-linux-android",
    "armeabi-v7a": "armv7-linux-androideabi",
    "x86_64": "x86_64-linux-android",
    "x86": "i686-linux-android",
}
packed = []
for abi, target in ABIS.items():
    src = os.path.join(ROOT, "build", target, "release", "libhachimi.so")
    if os.path.exists(src):
        dst = os.path.join(MOD, "zygisk", f"{abi}.so")
        shutil.copy(src, dst)
        packed.append(abi)
if "arm64-v8a" not in packed:
    sys.exit("缺少 arm64-v8a 产物，无法打包")

open(os.path.join(MOD, "module.prop"), "w", encoding="utf-8").write(
    "id=hachimi-edge-bv\n"
    "name=Hachimi Edge-BV\n"
    f"version=v{VERSION}\n"
    f"versionCode={VERSION_CODE}\n"
    "author=Yuweisha\n"
    "description=Hachimi Edge (BV) Zygisk 模块 — 赛马娘多地区/国服支持\n"
)

# 生成 sha256（verify.sh 只取 hash 部分）
def sha256_of(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()

targets = ["module.prop", "customize.sh", "verify.sh"] + [f"zygisk/{a}.so" for a in packed]
targets += ["META-INF/com/google/android/update-binary",
            "META-INF/com/google/android/updater-script"]
for rel in targets:
    p = os.path.join(MOD, rel)
    open(p + ".sha256", "w", encoding="utf-8").write(sha256_of(p))

ZIP = os.path.join(ROOT, "build", f"hachimi-edge-bv-zygisk-v{VERSION}.zip")
os.path.exists(ZIP) and os.remove(ZIP)

# 目录条目显式写入；update-binary / updater-script 用 STORED（与参考包一致）
DIRS = ["META-INF/", "META-INF/com/", "META-INF/com/google/",
        "META-INF/com/google/android/", "zygisk/"]
STORED = {"META-INF/com/google/android/updater-script",
          "META-INF/com/google/android/update-binary"}

def add_dir(zf, name):
    zi = zipfile.ZipInfo(name)
    zi.external_attr = (0o40755 << 16) | 0x10
    zi.compress_type = zipfile.ZIP_STORED
    zf.writestr(zi, b"")

def add_file(zf, arc, path, stored=False):
    zi = zipfile.ZipInfo(arc)
    zi.file_size = os.path.getsize(path)
    zi.external_attr = 0o100644 << 16
    zi.compress_type = zipfile.ZIP_STORED if stored else zipfile.ZIP_DEFLATED
    with open(path, "rb") as f, zf.open(zi, "w", force_zip64=zi.file_size > 0xFFFFFFF0) as out:
        shutil.copyfileobj(f, out)

with zipfile.ZipFile(ZIP, "w", zipfile.ZIP_DEFLATED, allowZip64=True) as zf:
    for d in DIRS:
        add_dir(zf, d)
    # META-INF 内的文件先放（安装器最早读）
    for arc in ["META-INF/com/google/android/updater-script",
                "META-INF/com/google/android/update-binary",
                "META-INF/com/google/android/updater-script.sha256",
                "META-INF/com/google/android/update-binary.sha256"]:
        p = os.path.join(MOD, arc)
        if os.path.exists(p):
            add_file(zf, arc, p, stored=arc in STORED)
    # 顶层文件
    for name in ["module.prop", "module.prop.sha256", "customize.sh", "customize.sh.sha256",
                 "verify.sh", "verify.sh.sha256"]:
        p = os.path.join(MOD, name)
        if os.path.exists(p):
            add_file(zf, name, p)
    # zygisk 库
    for abi in packed:
        rel = f"zygisk/{abi}.so"
        add_file(zf, rel, os.path.join(MOD, rel))
        add_file(zf, rel + ".sha256", os.path.join(MOD, rel + ".sha256"))

print(f"版本: {VERSION} (code={VERSION_CODE})")
print(f"打包 ABI: {packed}")
print(f"产出: {ZIP}  ({os.path.getsize(ZIP) / 1048576:.1f} MB)")
with zipfile.ZipFile(ZIP) as zf:
    for i in zf.infolist():
        print(f"  {i.filename:<52} {i.file_size:>10}  m={i.compress_type}")
