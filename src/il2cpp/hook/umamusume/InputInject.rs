//! 输入注入：hook UnityEngine.Input 的鼠标接口，让游戏自己的 StandaloneInputModule
//! 走完整的 down → up → click 流程。这样 ButtonCommon 的状态机会被正常驱动，
//! 与真人点击同一条路径（且游戏在后台时 Unity 仍每帧读 Input，所以不要求前台）。

use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};

use crate::il2cpp::{
    symbols::{get_assembly_image, get_class, get_method_addr},
    types::*,
};

/// 0 = 未激活；1 = 按下帧；2 = 抬起帧
static PHASE: AtomicUsize = AtomicUsize::new(0);
static POS_X: AtomicI32 = AtomicI32::new(0);
static POS_Y: AtomicI32 = AtomicI32::new(0);
/// 本次按下已经被读取过（保证 GetMouseButtonDown 只返回一次 true）
static DOWN_DELIVERED: AtomicUsize = AtomicUsize::new(0);
static UP_DELIVERED: AtomicUsize = AtomicUsize::new(0);
/// down 之后经过的主线程帧数（保证 down/up 不在同一帧）
static DOWN_FRAMES: AtomicUsize = AtomicUsize::new(0);

static DOWN_LOGGED: AtomicUsize = AtomicUsize::new(0);
static UP_LOGGED: AtomicUsize = AtomicUsize::new(0);
static ORIG_MOUSE_POS: AtomicUsize = AtomicUsize::new(0);
static ORIG_GET_BUTTON: AtomicUsize = AtomicUsize::new(0);
static ORIG_GET_BUTTON_DOWN: AtomicUsize = AtomicUsize::new(0);
static ORIG_GET_BUTTON_UP: AtomicUsize = AtomicUsize::new(0);
static ORIG_MOUSE_PRESENT: AtomicUsize = AtomicUsize::new(0);

type PresentFn = extern "C" fn() -> bool;
extern "C" fn mouse_present() -> bool {
    // 注入期间强制 true：StandaloneInputModule 会因 mousePresent=false 直接 return
    if PHASE.load(Ordering::Acquire) != 0 {
        return true;
    }
    let addr = ORIG_MOUSE_PRESENT.load(Ordering::Acquire);
    if addr == 0 {
        return false;
    }
    let f: PresentFn = unsafe { std::mem::transmute(addr) };
    f()
}

type MousePosFn = extern "C" fn() -> Vector3_t;
type ButtonFn = extern "C" fn(button: i32) -> bool;

static POS_LOGGED: AtomicUsize = AtomicUsize::new(0);

extern "C" fn mouse_position() -> Vector3_t {
    if PHASE.load(Ordering::Acquire) != 0 {
        if POS_LOGGED.swap(1, Ordering::AcqRel) == 0 {
            let h = crate::il2cpp::hook::UnityEngine_CoreModule::Screen::get_height() as f32;
            info!(
                "[input-inject] mousePosition 被调用: 注入=({},{}) 返回=({},{}) h={}",
                POS_X.load(Ordering::Acquire),
                POS_Y.load(Ordering::Acquire),
                POS_X.load(Ordering::Acquire),
                POS_Y.load(Ordering::Acquire) as f32,
                h
            );
        }
        // 实测标定：真实鼠标屏幕 (960,500) → EventSystem pos=(960.0,579.0)，
        // 1080-500=580≈579。GallopPointerInputModule 直接读本函数值当 UI 坐标，
        // 因此返回「左上原点、y 向下」的屏幕像素（不做 h-y）。
        return Vector3_t {
            x: POS_X.load(Ordering::Acquire) as f32,
            y: POS_Y.load(Ordering::Acquire) as f32,
            z: 0.0,
        };
    }
    let addr = ORIG_MOUSE_POS.load(Ordering::Acquire);
    if addr == 0 {
        return Vector3_t::default();
    }
    let f: MousePosFn = unsafe { std::mem::transmute(addr) };
    f()
}

extern "C" fn get_mouse_button(button: i32) -> bool {
    // 只有 down(1) 阶段算按住；up(2) 阶段必须返回 false，
    // 否则 TouchManager 会一直认为手指没抬起，点击永远结束不了。
    let phase = PHASE.load(Ordering::Acquire);
    if button == 0 && phase == 1 {
        return true;
    }
    let addr = ORIG_GET_BUTTON.load(Ordering::Acquire);
    if addr == 0 {
        return false;
    }
    let f: ButtonFn = unsafe { std::mem::transmute(addr) };
    f(button)
}

extern "C" fn get_mouse_button_down(button: i32) -> bool {
    // 只在「注入且当前不在 TouchManager 危险路径」时生效——这里保持返回 true，
    // 实际的 UI 点击由 WindowsGamepadInput 那条路径完成。
    // 在 down 阶段内**持续**返回 true。
    // 不能只返回一次：同一帧里可能有多个调用方（TouchManager、其他系统、
    // 我们的探针），谁先读到就把 true 消耗掉，TouchManager 反而拿到 false。
    if button == 0 && PHASE.load(Ordering::Acquire) == 1 {
        if DOWN_LOGGED.swap(1, Ordering::AcqRel) == 0 {
            info!("[input-inject] GetMouseButtonDown 被调用并返回 true");
        }
        // 不写 DOWN_DELIVERED：这个标记留给 WindowsGamepadInput 那条路径，
        // 否则 vgp 的 down 会被提前消耗掉。
        return true;
    }
    let addr = ORIG_GET_BUTTON_DOWN.load(Ordering::Acquire);
    if addr == 0 {
        return false;
    }
    let f: ButtonFn = unsafe { std::mem::transmute(addr) };
    f(button)
}

extern "C" fn get_mouse_button_up(button: i32) -> bool {
    // 同理：up 阶段内持续返回 true
    if button == 0 && PHASE.load(Ordering::Acquire) == 2 {
        if UP_LOGGED.swap(1, Ordering::AcqRel) == 0 {
            info!("[input-inject] GetMouseButtonUp 被调用并返回 true");
        }
        UP_DELIVERED.store(1, Ordering::Release);
        return true;
    }
    let addr = ORIG_GET_BUTTON_UP.load(Ordering::Acquire);
    if addr == 0 {
        return false;
    }
    let f: ButtonFn = unsafe { std::mem::transmute(addr) };
    f(button)
}

/// 发起一次注入点击（坐标是屏幕像素，左上角原点）。
pub fn start_click(x: i32, y: i32) {
    POS_X.store(x, Ordering::Release);
    POS_Y.store(y, Ordering::Release);
    DOWN_DELIVERED.store(0, Ordering::Release);
    UP_DELIVERED.store(0, Ordering::Release);
    DOWN_FRAMES.store(0, Ordering::Release);
    POS_LOGGED.store(0, Ordering::Release);
    DOWN_LOGGED.store(0, Ordering::Release);
    UP_LOGGED.store(0, Ordering::Release);
    VBTN_LOGGED.store(0, Ordering::Release);
    SIM_LOGGED.store(0, Ordering::Release);
    #[cfg(target_os = "windows")]
    super::GallopInput::reset_adjust_log();
    PHASE.store(1, Ordering::Release);
    info!("[input-inject] phase=down at ({x},{y})");
}

/// 主线程每帧调用：把 down 推进到 up，再回 idle。
pub fn tick() {
    match PHASE.load(Ordering::Acquire) {
        1 => {
            // down 被读到之后再进入 up 阶段（读取由 TouchManager 驱动，
            // 只看帧数会在 TouchManager 还没跑时就把状态推走）。
            let n = DOWN_FRAMES.fetch_add(1, Ordering::AcqRel) + 1;
            // 节奏（TouchManager.Update 内部顺序：Touch() 清 _touchCount → Mouse() 处理）：
            //   帧1: Mouse 读到 down（_touchCount 0→1，记录起点）
            //   帧2: Touch 消费该 touch，_touchCount 归 0；Mouse 读到 up（记录终点）
            // 因此 down 需要覆盖到「被打过的那一帧 + 下一帧之前」，取 2 帧最稳。
            if (DOWN_DELIVERED.load(Ordering::Acquire) == 1 && n >= 2) || n >= 30 {
                PHASE.store(2, Ordering::Release);
                info!("[input-inject] phase=up (frames={n}, down_read={})",
                      DOWN_DELIVERED.load(Ordering::Acquire) == 1);
            }
        }
        2 => {
            let n = DOWN_FRAMES.fetch_add(1, Ordering::AcqRel) + 1;
            if (UP_DELIVERED.load(Ordering::Acquire) == 1 && n >= 2) || n >= 60 {
                PHASE.store(0, Ordering::Release);
                info!("[input-inject] idle (frames={n}, up_read={})",
                      UP_DELIVERED.load(Ordering::Acquire) == 1);
            }
        }
        _ => {}
    }
}

/// 当前注入阶段：0=idle 1=down 2=up
pub fn phase() -> usize {
    PHASE.load(Ordering::Acquire)
}

/// 若正在注入，返回注入坐标（供 GallopInput.mousePosition hook 使用）
pub fn injected_pos() -> Option<(f32, f32)> {
    if PHASE.load(Ordering::Acquire) != 0 {
        Some((
            POS_X.load(Ordering::Acquire) as f32,
            POS_Y.load(Ordering::Acquire) as f32,
        ))
    } else {
        None
    }
}

pub fn pending() -> usize {
    PHASE.load(Ordering::Acquire)
}



// ---- WindowsGamepadInput：PC 端真正的点击输入源 ----
// GallopPointerInputModule 读的是这一层，而不是 UnityEngine.Input。
static ORIG_VBTN: AtomicUsize = AtomicUsize::new(0);
static ORIG_VBTN_DOWN: AtomicUsize = AtomicUsize::new(0);
static ORIG_VBTN_UP: AtomicUsize = AtomicUsize::new(0);
static VBTN_LOGGED: AtomicUsize = AtomicUsize::new(0);

type VBtnFn = extern "C" fn() -> bool;

extern "C" fn virtual_mouse_button() -> bool {
    if PHASE.load(Ordering::Acquire) == 1 {
        return true;
    }
    let a = ORIG_VBTN.load(Ordering::Acquire);
    if a == 0 {
        return false;
    }
    let f: VBtnFn = unsafe { std::mem::transmute(a) };
    f()
}

extern "C" fn virtual_mouse_button_down() -> bool {
    if PHASE.load(Ordering::Acquire) != 0 && DOWN_DELIVERED.load(Ordering::Acquire) == 0 {
        if VBTN_LOGGED.swap(1, Ordering::AcqRel) == 0 {
            info!("[vgp-probe] GetVirtualMouseButtonDown 注入返回 true");
        }
        DOWN_DELIVERED.store(1, Ordering::Release);
        return true;
    }
    let a = ORIG_VBTN_DOWN.load(Ordering::Acquire);
    if a == 0 {
        return false;
    }
    let f: VBtnFn = unsafe { std::mem::transmute(a) };
    f()
}

extern "C" fn virtual_mouse_button_up() -> bool {
    if PHASE.load(Ordering::Acquire) != 0 && UP_DELIVERED.load(Ordering::Acquire) == 0
        && DOWN_DELIVERED.load(Ordering::Acquire) == 1 {
        UP_DELIVERED.store(1, Ordering::Release);
        return true;
    }
    let a = ORIG_VBTN_UP.load(Ordering::Acquire);
    if a == 0 {
        return false;
    }
    let f: VBtnFn = unsafe { std::mem::transmute(a) };
    f()
}

// ---- StandaloneInputModule.Process 探针：确认注入事件是否被 EventSystem 消费 ----
static ORIG_SIM_PROCESS: AtomicUsize = AtomicUsize::new(0);
static SIM_LOGGED: AtomicUsize = AtomicUsize::new(0);

type SimProcessFn = extern "C" fn(this: *mut Il2CppObject, method: *mut std::ffi::c_void);
extern "C" fn sim_process(this: *mut Il2CppObject, method: *mut std::ffi::c_void) {
    let phase = PHASE.load(Ordering::Acquire);
    // 每次注入期间、以及首帧（用于确认真实点击也走这里）都打一条
    if SIM_LOGGED.swap(1, Ordering::AcqRel) == 0 {
        info!(
            "[sim-probe] StandaloneInputModule.Process 已被调用 (phase={phase}, 注入=({},{}))",
            POS_X.load(Ordering::Acquire),
            POS_Y.load(Ordering::Acquire)
        );
    }
    if ORIG_SIM_PROCESS.load(Ordering::Acquire) != 0 {
        let f: SimProcessFn =
            unsafe { std::mem::transmute(ORIG_SIM_PROCESS.load(Ordering::Acquire)) };
        f(this, method);
    }
}

pub fn init() {
    let Ok(image) = get_assembly_image(c"UnityEngine.InputLegacyModule") else {
        warn!("[input-inject] InputLegacyModule 未找到");
        return;
    };
    let Ok(class) = get_class(image, c"UnityEngine", c"Input") else {
        warn!("[input-inject] UnityEngine.Input 未找到");
        return;
    };

    let targets: [(&std::ffi::CStr, &AtomicUsize, usize); 5] = [
        (c"get_mousePosition", &ORIG_MOUSE_POS, mouse_position as *const () as usize),
        (c"GetMouseButton", &ORIG_GET_BUTTON, get_mouse_button as *const () as usize),
        (c"GetMouseButtonDown", &ORIG_GET_BUTTON_DOWN, get_mouse_button_down as *const () as usize),
        (c"GetMouseButtonUp", &ORIG_GET_BUTTON_UP, get_mouse_button_up as *const () as usize),
        (c"get_mousePresent", &ORIG_MOUSE_PRESENT, mouse_present as *const () as usize),
    ];
    // WindowsGamepadInput 三个静态方法（PC 端真正的点击源）
    if let Ok(uma) = get_assembly_image(c"umamusume") {
        if let Ok(k) = get_class(uma, c"", c"WindowsGamepadInput") {
            for (name, slot, detour) in [
                (c"GetVirtualMouseButton", &ORIG_VBTN, virtual_mouse_button as *const () as usize),
                (c"GetVirtualMouseButtonDown", &ORIG_VBTN_DOWN, virtual_mouse_button_down as *const () as usize),
                (c"GetVirtualMouseButtonUp", &ORIG_VBTN_UP, virtual_mouse_button_up as *const () as usize),
            ] {
                let addr = get_method_addr(k, name, 0);
                if addr == 0 {
                    warn!("[vgp-probe] {name:?} 地址为空");
                    continue;
                }
                match crate::core::Hachimi::instance().interceptor.hook(addr, detour) {
                    Ok(tr) => {
                        slot.store(tr, Ordering::Release);
                        info!("[vgp-probe] hooked {:?} @ {addr:#x}", name);
                    }
                    Err(e) => warn!("[vgp-probe] {:?} hook 失败: {e:?}", name),
                }
            }
        } else {
            warn!("[vgp-probe] WindowsGamepadInput 类未找到");
        }
    }

    // StandaloneInputModule.Process() 探针
    if let Ok(ui_image) = get_assembly_image(c"UnityEngine.UI") {
        if let Ok(sim_class) = get_class(
            ui_image,
            c"UnityEngine.EventSystems",
            c"StandaloneInputModule",
        ) {
            let addr = get_method_addr(sim_class, c"Process", 0);
            if addr != 0 {
                match crate::core::Hachimi::instance().interceptor.hook(
                    addr,
                    sim_process as *const () as usize,
                ) {
                    Ok(tr) => {
                        ORIG_SIM_PROCESS.store(tr, Ordering::Release);
                        info!("[sim-probe] hooked StandaloneInputModule.Process @ {addr:#x}");
                    }
                    Err(e) => warn!("[sim-probe] hook 失败: {e:?}"),
                }
            } else {
                warn!("[sim-probe] Process 地址为空");
            }
        }
    }

    for (name, slot, detour) in targets {
        let addr = get_method_addr(class, name, if name.to_bytes().is_empty() { 0 } else { 1 });
        let addr = if addr == 0 {
            get_method_addr(class, name, 0)
        } else {
            addr
        };
        if addr == 0 {
            warn!("[input-inject] {name:?} 地址为空");
            continue;
        }
        match crate::core::Hachimi::instance().interceptor.hook(addr, detour) {
            Ok(trampoline) => {
                slot.store(trampoline, Ordering::Release);
                info!("[input-inject] hooked {:?} @ {addr:#x}", name);
            }
            Err(e) => warn!("[input-inject] hook {:?} 失败: {e}", name),
        }
    }
}

/// 取 UI 元素在屏幕上的像素坐标（左上角原点，y 向下）。
/// Overlay Canvas 下 RectTransformUtility.WorldToScreenPoint(null, pos) 即为屏幕坐标。
pub fn screen_pos(rect_transform: *mut Il2CppObject) -> Option<(f32, f32)> {
    if rect_transform.is_null() {
        return None;
    }
    // 传进来的可能是 ButtonCommon 之类的 Component（不是 Transform），
    // 直接对 Component 调 Transform.get_position 会解引用错位指针导致崩溃。
    // 先判断类名，非 Transform 就走 Component.get_transform()。
    let mut obj = rect_transform;
    let klass = unsafe { crate::il2cpp::api::il2cpp_object_get_class(obj) };
    if klass.is_null() {
        return None;
    }
    let cls_name = unsafe {
        let n = crate::il2cpp::api::il2cpp_class_get_name(klass);
        if n.is_null() { String::new() } else { std::ffi::CStr::from_ptr(n).to_string_lossy().to_string() }
    };
    if cls_name != "Transform" && cls_name != "RectTransform" {
        let t = crate::il2cpp::hook::UnityEngine_CoreModule::Component::get_transform(obj);
        if t.is_null() {
            warn!("[screen-pos] {cls_name} 上取 transform 失败");
            return None;
        }
        obj = t;
    }
    // 读世界坐标
    let mut world = Vector3_t::default();
    crate::il2cpp::hook::UnityEngine_CoreModule::Transform::get_position_Injected(
        obj,
        &mut world,
    );
    // RectTransformUtility.WorldToScreenPoint(Camera, Vector3) -> Vector2
    // RectTransformUtility 在 UnityEngine.UIModule（不是 UnityEngine.UI）
    let Ok(image) = get_assembly_image(c"UnityEngine.UIModule") else {
        warn!("[screen-pos] UIModule 未找到");
        return None;
    };
    let Ok(class) = get_class(image, c"UnityEngine", c"RectTransformUtility") else {
        warn!("[screen-pos] RectTransformUtility 未找到");
        return None;
    };
    let addr = get_method_addr(class, c"WorldToScreenPoint", 2);
    if addr == 0 {
        return None;
    }
    type Fn2 = extern "C" fn(cam: *mut Il2CppObject, pos: Vector3_t) -> Vector2_t;
    let f: Fn2 = unsafe { std::mem::transmute(addr) };
    let out = f(std::ptr::null_mut(), world);
    Some((out.x, out.y))
}
