#!/usr/bin/env python3
"""打包 Zygisk 模块 zip（本地与 CI 共用）。

- 模板与 module.prop 来自 tools/android/zygisk-template/
- 版本优先级：HACHIMI_VERSION 环境变量（CI 传 release tag）> Cargo.toml 的 version
- 产物来源：HACHIMI_ARTIFACTS_DIR（CI，结构为 <dir>/zygisk-<abi>/libhachimi.so）
            否则用本地 build/<target>/release/libhachimi.so

用 Python zipfile 精确控制条目顺序与压缩方式：KernelSU/Magisk 的 busybox unzip
对通配符处理不一致，必须保证目录条目齐全、update-binary 用 STORED，且每个文件
都要有同名 .sha256（verify.sh 会校验，缺一个就判 zip 损坏）。
"""
import hashlib
import os
import re
import shutil
import sys
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TPL = os.path.join(ROOT, "tools", "android", "zygisk-template")

ABIS = {
    "arm64-v8a": "aarch64-linux-android",
    "armeabi-v7a": "armv7-linux-androideabi",
    "x86_64": "x86_64-linux-android",
    "x86": "i686-linux-android",
}


def read_cargo_version():
    txt = open(os.path.join(ROOT, "Cargo.toml"), encoding="utf-8").read()
    m = re.search(r'^\[package\][\s\S]*?^version\s*=\s*"([^"]+)"', txt, re.M)
    if not m:
        sys.exit("Cargo.toml 里找不到 version")
    return m.group(1)


def normalize(raw):
    """返回 (prop 里的 version 字段, versionCode)。

    release tag 形如 v1.6.0.0-bv，直接原样写进 prop；versionCode 取前三段数字
    按 major*10000 + minor*100 + patch 计算（v1.6.0 -> 10600）。
    """
    raw = (raw or "").strip()
    if not raw:
        raw = read_cargo_version()
    shown = raw if raw.startswith("v") else f"v{raw}"

    nums = re.findall(r"\d+", raw)
    if len(nums) >= 3:
        code = int(nums[0]) * 10000 + int(nums[1]) * 100 + int(nums[2])
    elif len(nums) == 2:
        code = int(nums[0]) * 10000 + int(nums[1]) * 100
    elif len(nums) == 1:
        code = int(nums[0]) * 10000
    else:
        sys.exit(f"无法从版本串里取数字: {raw!r}")
    return shown, code


def render_prop(version, code):
    """把模板 module.prop 的 version / versionCode 换成目标值，其余原样保留。"""
    src = open(os.path.join(TPL, "module.prop"), encoding="utf-8").read().replace("\r\n", "\n")
    out, seen_v, seen_c = [], False, False
    for line in src.split("\n"):
        if line.startswith("version="):
            out.append(f"version={version}")
            seen_v = True
        elif line.startswith("versionCode="):
            out.append(f"versionCode={code}")
            seen_c = True
        else:
            out.append(line)
    if not (seen_v and seen_c):
        sys.exit("模板 module.prop 缺少 version / versionCode 字段")
    return "\n".join(out)


def sha256_of(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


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


def find_lib(abi, target):
    """CI 走 artifacts 目录；本地走 build/<target>/release。"""
    adir = os.environ.get("HACHIMI_ARTIFACTS_DIR")
    if adir:
        cands = [
            os.path.join(adir, f"zygisk-{abi}", "libhachimi.so"),
            os.path.join(adir, f"zygisk-{abi}", f"{abi}.so"),
        ]
        for c in cands:
            if os.path.exists(c):
                return c
        return None
    local = os.path.join(ROOT, "build", target, "release", "libhachimi.so")
    return local if os.path.exists(local) else None


VERSION, VERSION_CODE = normalize(os.environ.get("HACHIMI_VERSION", ""))

MOD = os.path.join(ROOT, "build", "zygisk-module")
shutil.rmtree(MOD, ignore_errors=True)
os.makedirs(os.path.join(MOD, "zygisk"))
os.makedirs(os.path.join(MOD, "META-INF", "com", "google", "android"))

for rel in ["META-INF/com/google/android/update-binary",
            "META-INF/com/google/android/updater-script",
            "verify.sh", "customize.sh"]:
    shutil.copy(os.path.join(TPL, rel.replace("/", os.sep)),
                os.path.join(MOD, rel.replace("/", os.sep)))

open(os.path.join(MOD, "module.prop"), "w", encoding="utf-8", newline="\n").write(
    render_prop(VERSION, VERSION_CODE))

packed = []
for abi, target in ABIS.items():
    src = find_lib(abi, target)
    if src:
        shutil.copy(src, os.path.join(MOD, "zygisk", f"{abi}.so"))
        packed.append(abi)
if "arm64-v8a" not in packed:
    sys.exit("缺少 arm64-v8a 产物，无法打包")

# 每个文件都要有 .sha256：verify.sh 的 extract() 解压后即校验，缺一个就判 zip 损坏
targets = ["module.prop", "customize.sh", "verify.sh"] + [f"zygisk/{a}.so" for a in packed]
targets += ["META-INF/com/google/android/update-binary",
            "META-INF/com/google/android/updater-script"]
for rel in targets:
    p = os.path.join(MOD, rel.replace("/", os.sep))
    open(p + ".sha256", "w", encoding="utf-8", newline="\n").write(sha256_of(p))

ZIP = os.path.join(ROOT, "build", f"hachimi-edge-bv-zygisk-{VERSION}.zip")
if os.path.exists(ZIP):
    os.remove(ZIP)

DIRS = ["META-INF/", "META-INF/com/", "META-INF/com/google/",
        "META-INF/com/google/android/", "zygisk/"]
STORED = {"META-INF/com/google/android/updater-script",
          "META-INF/com/google/android/update-binary"}

with zipfile.ZipFile(ZIP, "w", zipfile.ZIP_DEFLATED, allowZip64=True) as zf:
    for d in DIRS:
        add_dir(zf, d)
    # META-INF 内的文件先放（安装器最早读）
    for arc in ["META-INF/com/google/android/updater-script",
                "META-INF/com/google/android/update-binary",
                "META-INF/com/google/android/updater-script.sha256",
                "META-INF/com/google/android/update-binary.sha256"]:
        p = os.path.join(MOD, arc.replace("/", os.sep))
        if os.path.exists(p):
            add_file(zf, arc, p, stored=arc in STORED)
    for name in ["module.prop", "module.prop.sha256", "customize.sh", "customize.sh.sha256",
                 "verify.sh", "verify.sh.sha256"]:
        p = os.path.join(MOD, name)
        if os.path.exists(p):
            add_file(zf, name, p)
    for abi in packed:
        rel = f"zygisk/{abi}.so"
        add_file(zf, rel, os.path.join(MOD, "zygisk", f"{abi}.so"))
        add_file(zf, rel + ".sha256", os.path.join(MOD, "zygisk", f"{abi}.so.sha256"))

print(f"版本: {VERSION} (code={VERSION_CODE})")
print(f"打包 ABI: {packed}")
print(f"产出: {ZIP}  ({os.path.getsize(ZIP) / 1048576:.1f} MB)")
with zipfile.ZipFile(ZIP) as zf:
    for i in zf.infolist():
        print(f"  {i.filename:<52} {i.file_size:>10}  m={i.compress_type}")
