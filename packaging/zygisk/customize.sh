# shellcheck disable=SC2034
SKIPUNZIP=1

DEBUG=false
SONAME=hachimi
SUPPORTED_ABIS="arm64 arm x86 x64"

if [ "$BOOTMODE" ] && [ "$KSU" ]; then
  ui_print "- Installing from KernelSU app"
  ui_print "- KernelSU version: $KSU_KERNEL_VER_CODE (kernel) + $KSU_VER_CODE (ksud)"
  if [ "$(which magisk)" ]; then
    ui_print "*********************************************************"
    ui_print "! Multiple root implementation is NOT supported!"
    ui_print "! Please uninstall Magisk before installing Zygisk Next"
    abort    "*********************************************************"
  fi
elif [ "$BOOTMODE" ] && [ "$MAGISK_VER_CODE" ]; then
  ui_print "- Installing from Magisk app"
else
  ui_print "*********************************************************"
  ui_print "! Install from recovery is not supported"
  ui_print "! Please install from KernelSU or Magisk app"
  abort    "*********************************************************"
fi

VERSION=$(grep_prop version "${TMPDIR}/module.prop")
ui_print "- Installing $SONAME $VERSION"

# check architecture
support=false
for abi in $SUPPORTED_ABIS
do
  if [ "$ARCH" == "$abi" ]; then
    support=true
  fi
done
if [ "$support" == "false" ]; then
  abort "! Unsupported platform: $ARCH"
else
  ui_print "- Device platform: $ARCH"
fi

ui_print "- Extracting verify.sh"
unzip -o "$ZIPFILE" 'verify.sh' -d "$TMPDIR" >&2
if [ ! -f "$TMPDIR/verify.sh" ]; then
  ui_print "*********************************************************"
  ui_print "! Unable to extract verify.sh!"
  ui_print "! This zip may be corrupted, please try downloading again"
  abort    "*********************************************************"
fi
. "$TMPDIR/verify.sh"
extract "$ZIPFILE" 'customize.sh'  "$TMPDIR/.vunzip"
extract "$ZIPFILE" 'verify.sh'     "$TMPDIR/.vunzip"

ui_print "- Extracting module files"
extract "$ZIPFILE" 'module.prop'     "$MODPATH"

mkdir -p "$MODPATH/zygisk"

# 只解压「本 zip 里确实有」的库。
# verify.extract 内部用 unzip -oj 平铺到目标目录，这里直接用 unzip -oj，
# 再用 basename 检查，避免路径判断错位。
extract_lib() {
  arc="$1"
  base=$(basename "$arc")

  if unzip -l "$ZIPFILE" "$arc" 2>/dev/null | grep -q "$arc"; then
    unzip -oj "$ZIPFILE" "$arc" -d "$MODPATH/zygisk" >&2
    if [ -f "$MODPATH/zygisk/$base" ]; then
      ui_print "- Extracted $base"
      return 0
    fi
    ui_print "! 解压 $arc 失败"
    return 1
  fi

  ui_print "- (skip $arc：本包未包含该架构)"
  return 0
}

if [ "$ARCH" = "x86" ] || [ "$ARCH" = "x64" ]; then
  extract_lib "zygisk/x86.so"
  extract_lib "zygisk/x86_64.so"
  PRIMARY="x86_64.so"
else
  extract_lib "zygisk/armeabi-v7a.so"
  extract_lib "zygisk/arm64-v8a.so"
  PRIMARY="arm64-v8a.so"
fi

if [ ! -f "$MODPATH/zygisk/$PRIMARY" ]; then
  ui_print "- zygisk 目录实际内容："
  ls -l "$MODPATH/zygisk" 2>&1
  abort "! 缺少 $PRIMARY，无法在此设备运行"
fi

set_perm_recursive "$MODPATH/zygisk" 0 0 0755 0644
ui_print "- Done"
