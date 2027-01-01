use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::il2cpp::{
    ext::{Il2CppStringExt, StringExt},
    symbols::{get_assembly_image, get_class, get_method_addr},
    types::*,
};
use log::{debug, info, warn};

// static CriAtomCueSheet CriAtom.AddCueSheet(string name, string acbFile, string awbFile, object binder)
type AddCueSheetFn = extern "C" fn(
    *mut Il2CppString,
    *mut Il2CppString,
    *mut Il2CppString,
    *mut Il2CppObject,
) -> *mut Il2CppObject;
static ORIG: AtomicUsize = AtomicUsize::new(0);

// name -> (acbFile, awbFile, binder) 的裸指针（托管对象生命周期内有效）
static PATHS: Mutex<Option<HashMap<String, (usize, usize, usize)>>> = Mutex::new(None);

fn s(p: *mut Il2CppString) -> String {
    if p.is_null() {
        String::new()
    } else {
        unsafe { &*p }.as_utf16str().to_string()
    }
}

fn to_il2cpp(v: usize) -> *mut Il2CppString {
    if v == 0 {
        return std::ptr::null_mut();
    }
    let st = unsafe { &*(v as *const Il2CppString) }.as_utf16str().to_string();
    st.to_il2cpp_string()
}

extern "C" fn add_cue_sheet_hook(
    name: *mut Il2CppString,
    acb: *mut Il2CppString,
    awb: *mut Il2CppString,
    binder: *mut Il2CppObject,
) -> *mut Il2CppObject {
    let orig: AddCueSheetFn = unsafe { std::mem::transmute(ORIG.load(Ordering::Relaxed)) };
    let key = s(name);

    // 记录 name -> 路径，供后续复制句柄使用
    if !key.is_empty() && !acb.is_null() {
        if let Ok(mut guard) = PATHS.lock() {
            let map = guard.get_or_insert_with(HashMap::new);
            map.insert(key.clone(), (acb as usize, awb as usize, binder as usize));
        }
        if key.contains("chara_") {
            debug!("[acbdup] 记录 {} -> acb={} awb={}", key, s(acb), s(awb));
        }
    }

    orig(name, acb, awb, binder)
}

/// 重复声部的独立句柄表：原 sheet 名 -> [dup1, dup2, ...]
static DUP_MAP: Mutex<Option<HashMap<String, Vec<String>>>> = Mutex::new(None);
/// 每首歌内，每个原 sheet 名已出现次数（用于把第 k 个重复槽位指向 dupK）
static OCC: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

pub fn reset_for_song() {
    if let Ok(mut g) = OCC.lock() {
        g.get_or_insert_with(HashMap::new).clear();
    }
}

/// 槽位取 sheet：第 0 个用原名，第 k 个用 dupK（若已建）
pub fn sheet_for_occurrence(sheet: &str) -> Option<String> {
    let k = {
        let mut g = OCC.lock().ok()?;
        let map = g.get_or_insert_with(HashMap::new);
        let e = map.entry(sheet.to_string()).or_insert(0);
        let cur = *e;
        *e += 1;
        cur
    };
    if k == 0 {
        return None;
    }
    let g = DUP_MAP.lock().ok()?;
    let map = g.as_ref()?;
    map.get(sheet)?.get(k - 1).cloned()
}

/// 为指定 cue sheet 再注册 n 份同文件句柄，返回新名字列表。
pub fn ensure_dups(sheet: &str, n: usize) -> Vec<String> {
    let entry = match PATHS.lock().ok().and_then(|g| g.as_ref().and_then(|m| m.get(sheet).copied())) {
        Some(e) => e,
        None => return Vec::new(),
    };
    let orig_addr = ORIG.load(Ordering::Relaxed);
    if orig_addr == 0 {
        return Vec::new();
    }
    let add: AddCueSheetFn = unsafe { std::mem::transmute(orig_addr) };

    // 防泄漏：同名已建过足够多份就复用，绝不再重复注册
    if let Ok(g) = DUP_MAP.lock() {
        if let Some(map) = g.as_ref() {
            if let Some(prev) = map.get(sheet) {
                if prev.len() >= n {
                    debug!("[acbdup] 复用已有 {} 份句柄 {}", n, sheet);
                    return prev[..n].to_vec();
                }
            }
        }
    }

    let start = {
        let g = DUP_MAP.lock().ok();
        g.as_ref()
            .and_then(|g| g.as_ref())
            .and_then(|m| m.get(sheet))
            .map(|v| v.len())
            .unwrap_or(0)
    };

    let mut out = Vec::new();
    for i in (start + 1)..=(n) {
        let dup_name = format!("{}_dup{}", sheet, i);
        let name_ptr = dup_name.to_il2cpp_string();
        if name_ptr.is_null() {
            break;
        }
        let r = add(
            name_ptr,
            to_il2cpp(entry.0),
            to_il2cpp(entry.1),
            entry.2 as *mut Il2CppObject,
        );
        if r.is_null() {
            warn!("[acbdup] 复制句柄失败 {} (#{})", sheet, i);
            break;
        }
        debug!("[acbdup] 已复制句柄 {} -> {}", sheet, dup_name);
        out.push(dup_name);
    }
    if !out.is_empty() {
        if let Ok(mut g) = DUP_MAP.lock() {
            let map = g.get_or_insert_with(HashMap::new);
            let e = map.entry(sheet.to_string()).or_insert_with(Vec::new);
            e.extend(out.iter().cloned());
        }
    }
    out
}

pub fn init() {
    let Ok(image) = get_assembly_image(c"CriMw.CriWare.Runtime.dll") else {
        warn!("[acbdup] CriMw 未加载");
        return;
    };
    let Ok(cls) = get_class(image, c"CriWare", c"CriAtom") else {
        warn!("[acbdup] CriAtom 未找到");
        return;
    };
    let addr = get_method_addr(cls, c"AddCueSheet", 4);
    if addr == 0 {
        warn!("[acbdup] AddCueSheet(4) 地址为空");
        return;
    }
    match crate::core::Hachimi::instance()
        .interceptor
        .hook(addr, add_cue_sheet_hook as *const () as usize)
    {
        Ok(t) => {
            ORIG.store(t, Ordering::SeqCst);
            info!("[acbdup] hooked CriAtom.AddCueSheet @ {:#x}", addr);
        }
        Err(e) => warn!("[acbdup] hook 失败: {}", e),
    }
}