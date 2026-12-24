// 口型（LipSync）路径修正。
//
// 问题：`ResourcePath.GetCharacterSystemLipSyncPath(charaId, sheet)` 拼出的路径是
//   `LipSync/System/{charaId:D4}/{sheet}`
// 而 `charaId` 来自 `CharacterBuildInfo._charaId`。替换角色后它变成目标角色 B，
// 但语音 sheet 名可能仍是原角色 A 的（B 没录这句 → voice_replace 回落到 A 的音频），
// 于是去 `lipsync/system/B/{A 的 sheet}` 找 —— 不存在 → **嘴巴不动**。
//
// 实测资源分布：lipsync/system/1003 有 347 个，lipsync/system/1114 只有 187 个，
// 缺的正是「B 没录过的那批台词」。
//
// 修法：
//   - 只套皮模式（skin_only）：口型一律钉回原角色（动作/配音也全是原角色，语义一致）
//   - 轨道替换模式：先用目标角色；该资源不存在时回落原角色（语音应该是回落到原角色了）

use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};

use crate::{
    core::Hachimi,
    il2cpp::{
        ext::{Il2CppStringExt, StringExt},
        symbols::{get_class, get_method_addr},
        types::*,
    },
};

static ORIG_PATH: AtomicUsize = AtomicUsize::new(0);
static ORIG_EXIST: AtomicUsize = AtomicUsize::new(0);
static N_FALLBACK: AtomicI32 = AtomicI32::new(0);
static N_TOTAL: AtomicUsize = AtomicUsize::new(0);

fn to_string(p: *mut Il2CppString) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { &*p }.as_utf16str().to_string()
}

/// 把「替换目标角色」映射回原角色。未命中返回 None。
fn map_to_orig(chara_id: i32) -> Option<i32> {
    if !Hachimi::instance().config.load().replace_global_char.data_layer() {
        return None;
    }

    let cfg = Hachimi::instance().config.load();
    let cr = &cfg.replace_global_char;
    if !cr.enable {
        return None;
    }
    cr.data
        .iter()
        .find(|e| e.new_char_id == chara_id && e.orig_char_id > 0 && e.orig_char_id != chara_id)
        .map(|e| e.orig_char_id)
}

/// `ResourceManager.IsExistAsset(string)` —— 1 参静态。
fn asset_exists(path: &str) -> Option<bool> {
    let addr = ORIG_EXIST.load(Ordering::Acquire);
    if addr == 0 {
        return None;
    }
    let orig: extern "C" fn(*mut Il2CppString) -> bool = unsafe { std::mem::transmute(addr) };
    let s: *mut Il2CppString = path.to_il2cpp_string();
    Some(orig(s))
}

type LipSyncPathFn = extern "C" fn(i32, *mut Il2CppString) -> *mut Il2CppString;

extern "C" fn GetCharacterSystemLipSyncPath(
    chara_id: i32,
    sheet: *mut Il2CppString,
) -> *mut Il2CppString {
    let orig: LipSyncPathFn = unsafe { std::mem::transmute(ORIG_PATH.load(Ordering::Relaxed)) };
    let ret = orig(chara_id, sheet);

    let Some(orig_id) = map_to_orig(chara_id) else {
        return ret;
    };

    let skin_only = !Hachimi::instance().config.load().replace_global_char.data_layer();

    let need_fallback = if skin_only {
        true
    } else {
        // 轨道替换：目标角色的口型文件存在就用它（跟目标角色的语音配套），
        // 不存在说明这句台词本来就是原角色的 → 回落原角色。
        match asset_exists(&to_string(ret)) {
            Some(true) => false,
            _ => true,
        }
    };

    if !need_fallback {
        return ret;
    }

    let fixed = orig(orig_id, sheet);
    let n = N_FALLBACK.fetch_add(1, Ordering::Relaxed);
    if n < 60 {
        info!(
            "[lipsync] {} -> {} (sheet={})",
            chara_id,
            orig_id,
            to_string(sheet)
        );
    }
    let _ = N_TOTAL.fetch_add(1, Ordering::Relaxed);
    fixed
}

pub fn init(umamusume: *const Il2CppImage) {
    if let Ok(k) = get_class(umamusume, c"Gallop", c"ResourcePath") {
        let addr = get_method_addr(k, c"GetCharacterSystemLipSyncPath", 2);
        if addr != 0 {
            let h = Hachimi::instance();
            match h.interceptor.hook(addr, GetCharacterSystemLipSyncPath as *const () as usize) {
                Ok(t) => {
                    ORIG_PATH.store(t, Ordering::SeqCst);
                    info!("[lipsync] hooked GetCharacterSystemLipSyncPath @ {:#x}", addr);
                }
                Err(e) => error!("[lipsync] hook 失败: {}", e),
            }
        } else {
            error!("[lipsync] GetCharacterSystemLipSyncPath 地址为空");
        }
    }

    if let Ok(k) = get_class(umamusume, c"Gallop", c"ResourceManager") {
        let addr = get_method_addr(k, c"IsExistAsset", 1);
        if addr != 0 {
            ORIG_EXIST.store(addr, Ordering::SeqCst);
            info!("[lipsync] IsExistAsset @ {:#x}", addr);
        }
    }
}
