use std::sync::atomic::{AtomicUsize, Ordering};

use crate::{
    core::Hachimi,
    il2cpp::{
        hook::UnityEngine_InputLegacyModule::Input,
        symbols::get_method_addr,
        types::*,
    },
};

use super::WindowsGamepadControl;

type MousePositionFn = extern "C" fn() -> Vector3_t;
extern "C" fn mousePosition() -> Vector3_t {
    // IPC 注入的点击坐标优先（供 InputInject 驱动 UI）
    if let Some((x, y)) = super::InputInject::injected_pos() {
        // 与 InputInject::mouse_position 保持一致：不翻转 y。
        // （实测本作 EventSystem 用左上原点的屏幕坐标）
        return Vector3_t { x, y, z: 0.0 };
    }
    if !Hachimi::instance().config.load().windows.freeform_window {
        return get_orig_fn!(mousePosition, MousePositionFn)();
    }

    WindowsGamepadControl::UpdateInputControls(WindowsGamepadControl::instance());
    Input::get_mousePosition()
}

// ---- GetAdjustMousePosition 探针：TouchManager 真正读的位置在这里 ----
static mut ADJUST_ADDR: usize = 0;
static ADJUST_LOGGED: AtomicUsize = AtomicUsize::new(0);

pub fn reset_adjust_log() {
    ADJUST_LOGGED.store(0, Ordering::Release);
}

/// 采样一次真实 adjust 值与 Input.mousePosition 的对应关系
pub fn sample_once() {
    SAMPLE_LOG.store(0, Ordering::Release);
}

static SAMPLE_LOG: AtomicUsize = AtomicUsize::new(1);

type AdjustFn = extern "C" fn() -> Vector2_t;
extern "C" fn get_adjust_mouse_position() -> Vector2_t {
    // 注入期间直接返回注入坐标：TouchManager.Update 用本函数取指针位置，
    // 而它内部调用的是未 hook 的 GallopInput.mousePosition（IL2CPP 直接调用，
    // 绕过 interceptor），所以必须在本函数返回处接管。
    // 注入期间返回超远坐标：TouchManager 有 IGNORE_SCREEN_POSITION_THRESHOLD=1e5，
    // 超过该阈值的触摸会被它忽略，从而绕开 OnTouchBegan 那条会崩的路径。
    // 真正的 UI 点击由 GallopPointerInputModule 读 GallopInput.mousePosition 完成。
    if super::InputInject::injected_pos().is_some() {
        if ADJUST_LOGGED.swap(1, Ordering::AcqRel) == 0 {
            info!("[adjust-probe] 注入期间返回 1e5 哨兵值，屏蔽 TouchManager");
        }
        return Vector2_t { x: 100000.0, y: 100000.0 };
    }
    let addr = unsafe { ADJUST_ADDR };
    if addr == 0 {
        return Vector2_t::default();
    }
    let f: AdjustFn = unsafe { std::mem::transmute(addr) };
    let out = f();
    // 采样真实值：用于标定「屏幕像素 → GetAdjustMousePosition」的映射
    if SAMPLE_LOG.swap(1, Ordering::AcqRel) == 0 {
        let raw = crate::il2cpp::hook::UnityEngine_InputLegacyModule::Input::get_mousePosition();
        let sw = crate::il2cpp::hook::UnityEngine_CoreModule::Screen::get_width();
        let sh = crate::il2cpp::hook::UnityEngine_CoreModule::Screen::get_height();
        info!(
            "[adjust-sample] adjust=({:.1},{:.1}) Input.mousePosition=({:.1},{:.1}) screen={}x{}",
            out.x, out.y, raw.x, raw.y, sw, sh
        );
    }
    out
}

pub fn init(umamusume: *const Il2CppImage) {
    get_class_or_return!(umamusume, Gallop, GallopInput);

    let mousePosition_addr = get_method_addr(GallopInput, c"mousePosition", 0);
    new_hook!(mousePosition_addr, mousePosition);

    let adjust_addr = get_method_addr(GallopInput, c"GetAdjustMousePosition", 0);
    if adjust_addr != 0 {
        match crate::core::Hachimi::instance()
            .interceptor
            .hook(adjust_addr, get_adjust_mouse_position as *const () as usize)
        {
            Ok(tr) => {
                unsafe { ADJUST_ADDR = tr };
                info!("[adjust-probe] hooked GetAdjustMousePosition @ {adjust_addr:#x}");
            }
            Err(e) => warn!("[adjust-probe] hook 失败: {e:?}"),
        }
    } else {
        warn!("[adjust-probe] 地址为空");
    }
}
