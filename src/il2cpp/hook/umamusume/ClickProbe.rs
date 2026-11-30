//! 点击链路诊断：hook 真实点击入口，打印参数，用于对比"真人点击 vs API 调用"的差异。
//!
//! 只读不写，不改变任何行为。安装后日志会出现 `[click-probe]` 行。

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::il2cpp::{
    ext::Il2CppStringExt,
    hook::UnityEngine_CoreModule::Object,
    symbols::{get_class, get_method_addr},
    types::*,
};

static ORIG_POINTER_CLICK: AtomicUsize = AtomicUsize::new(0);
static ORIG_ITEM_CLICK: AtomicUsize = AtomicUsize::new(0);

fn text_of(value: *mut Il2CppString) -> String {
    if value.is_null() {
        return String::new();
    }
    unsafe { &*value }.as_utf16str().to_string()
}

/// ButtonCommon.OnPointerClick(object eventData)
extern "C" fn on_pointer_click(
    this: *mut Il2CppObject,
    event_data: *mut Il2CppObject,
    method: *mut std::ffi::c_void,
) {
    let orig = ORIG_POINTER_CLICK.load(Ordering::Acquire);
    if this.is_null() {
        if orig != 0 {
            let f: extern "C" fn(*mut Il2CppObject, *mut Il2CppObject, *mut std::ffi::c_void) =
                unsafe { std::mem::transmute(orig) };
            f(this, event_data, method);
        }
        return;
    }
    let btn_name = text_of(Object::get_name(this));
    if event_data.is_null() {
        info!("[click-probe] OnPointerClick btn={btn_name} eventData=null");
    } else {
        // PointerEventData: pointerId @0x100, position @0x104 (Vector2)
        let pointer_id = unsafe { *((event_data as *const u8).add(0x100) as *const i32) };
        let px = unsafe { *((event_data as *const u8).add(0x104) as *const f32) };
        let py = unsafe { *((event_data as *const u8).add(0x108) as *const f32) };
        info!(
            "[click-probe] OnPointerClick btn={btn_name} pointerId={pointer_id} pos=({px:.1},{py:.1})"
        );
    }
    if orig != 0 {
        let f: extern "C" fn(*mut Il2CppObject, *mut Il2CppObject, *mut std::ffi::c_void) =
            unsafe { std::mem::transmute(orig) };
        f(this, event_data, method);
    }
}

/// SingleModeMainViewTrainingFooterItem.OnClickButton()
extern "C" fn on_item_click(this: *mut Il2CppObject, method: *mut std::ffi::c_void) {
    info!("[click-probe] TrainingFooterItem.OnClickButton 被调用");
    let orig = ORIG_ITEM_CLICK.load(Ordering::Acquire);
    if orig != 0 {
        let f: extern "C" fn(*mut Il2CppObject, *mut std::ffi::c_void) =
            unsafe { std::mem::transmute(orig) };
        f(this, method);
    }
}

pub fn init(umamusume: *const Il2CppImage) {
    // ButtonCommon.OnPointerClick
    if let Ok(button_class) = get_class(umamusume, c"Gallop", c"ButtonCommon") {
        let addr = get_method_addr(button_class, c"OnPointerClick", 1);
        if addr != 0 {
            match crate::core::Hachimi::instance()
                .interceptor
                .hook(addr, on_pointer_click as *const () as usize)
            {
                Ok(trampoline) => {
                    ORIG_POINTER_CLICK.store(trampoline, Ordering::Release);
                    info!("[click-probe] hooked ButtonCommon.OnPointerClick @ {addr:#x}");
                }
                Err(e) => warn!("[click-probe] OnPointerClick hook 失败: {e}"),
            }
        }
    }

    // SingleModeMainViewTrainingFooterItem.OnClickButton
    if let Ok(item_class) = get_class(umamusume, c"Gallop", c"SingleModeMainViewTrainingFooterItem") {
        let addr = get_method_addr(item_class, c"OnClickButton", 0);
        if addr != 0 {
            match crate::core::Hachimi::instance()
                .interceptor
                .hook(addr, on_item_click as *const () as usize)
            {
                Ok(trampoline) => {
                    ORIG_ITEM_CLICK.store(trampoline, Ordering::Release);
                    info!("[click-probe] hooked TrainingFooterItem.OnClickButton @ {addr:#x}");
                }
                Err(e) => warn!("[click-probe] OnClickButton hook 失败: {e}"),
            }
        }
    }
}