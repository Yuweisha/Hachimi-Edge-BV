// 独立 overlay 渲染层：不再依赖游戏的图形 API。
//
// 背景：2.33.5 起游戏改用 Vulkan，原先挂在 `eglSwapBuffers` 上的 GUI 就彻底画不出来
// （hook 根本不触发）。把 GUI 绑在宿主进程的帧上，等于把命交给游戏的渲染后端。
//
// 方案：在游戏 Activity 的 decorView 上叠一个自己创建的 SurfaceView
// （`setZOrderMediaOverlay(true)` + `PixelFormat.TRANSLUCENT`），
// 用自己的 EGLDisplay/EGLContext/EGLSurface 渲染 egui，最后 eglSwapBuffers。
//
//   - 与游戏后端完全解耦：游戏用 GLES 还是 Vulkan 都不影响
//   - 输入不经过这里：仍然由 input_hook（hook nativeInjectEvent）喂给 egui，
//     所以三击/音量键等逻辑无需改动
//   - 该 SurfaceView 不可点击，触摸事件会穿透到下面的游戏 surface
//   - GUI 关闭时只清一次透明帧，开销接近 0

use std::ffi::c_void;
use std::os::raw::{c_char, c_int, c_uint};
use std::sync::Arc;
use std::time::Duration;

use jni::{
    objects::{GlobalRef, JObject, JValue},
    JNIEnv, JavaVM,
};

use glow::HasContext;

use crate::core::Gui;

// ---------------------------------------------------------------- EGL / ANativeWindow

type EGLDisplay = *mut c_void;
type EGLSurface = *mut c_void;
type EGLContext = *mut c_void;
type EGLConfig = *mut c_void;
type EGLBoolean = c_uint;
type EGLint = i32;

const EGL_NONE: EGLint = 0x3038;
const EGL_RENDERABLE_TYPE: EGLint = 0x3040;
const EGL_OPENGL_ES2_BIT: EGLint = 0x0004;
const EGL_SURFACE_TYPE: EGLint = 0x3033;
const EGL_WINDOW_BIT: EGLint = 0x0004;
const EGL_RED_SIZE: EGLint = 0x3024;
const EGL_GREEN_SIZE: EGLint = 0x3023;
const EGL_BLUE_SIZE: EGLint = 0x3022;
const EGL_ALPHA_SIZE: EGLint = 0x3021;
const EGL_DEPTH_SIZE: EGLint = 0x3025;
const EGL_CONTEXT_CLIENT_VERSION: EGLint = 0x3098;
const EGL_WIDTH: EGLint = 0x3057;
const EGL_HEIGHT: EGLint = 0x3056;

struct EglFns {
    eglGetDisplay: unsafe extern "C" fn(*const c_void) -> EGLDisplay,
    eglInitialize: unsafe extern "C" fn(EGLDisplay, *mut EGLint, *mut EGLint) -> EGLBoolean,
    eglChooseConfig:
        unsafe extern "C" fn(EGLDisplay, *const EGLint, *mut EGLConfig, EGLint, *mut EGLint) -> EGLBoolean,
    eglCreateContext: unsafe extern "C" fn(EGLDisplay, EGLConfig, EGLContext, *const EGLint) -> EGLContext,
    eglCreateWindowSurface:
        unsafe extern "C" fn(EGLDisplay, EGLConfig, *mut c_void, *const EGLint) -> EGLSurface,
    eglMakeCurrent: unsafe extern "C" fn(EGLDisplay, EGLSurface, EGLSurface, EGLContext) -> EGLBoolean,
    eglSwapBuffers: unsafe extern "C" fn(EGLDisplay, EGLSurface) -> EGLBoolean,
    eglGetProcAddress: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    eglQuerySurface: unsafe extern "C" fn(EGLDisplay, EGLSurface, EGLint, *mut EGLint) -> EGLBoolean,
    eglDestroySurface: unsafe extern "C" fn(EGLDisplay, EGLSurface) -> EGLBoolean,
}

unsafe fn load_egl() -> Option<EglFns> {
    let h = libc::dlopen(c"libEGL.so".as_ptr(), libc::RTLD_LAZY);
    if h.is_null() {
        return None;
    }
    macro_rules! sym {
        ($name:literal, $ty:ty) => {{
            let p = libc::dlsym(h, concat!($name, "\0").as_ptr() as *const c_char);
            if p.is_null() {
                return None;
            }
            std::mem::transmute::<*mut c_void, $ty>(p)
        }};
    }
    Some(EglFns {
        eglGetDisplay: sym!("eglGetDisplay", unsafe extern "C" fn(*const c_void) -> EGLDisplay),
        eglInitialize: sym!(
            "eglInitialize",
            unsafe extern "C" fn(EGLDisplay, *mut EGLint, *mut EGLint) -> EGLBoolean
        ),
        eglChooseConfig: sym!(
            "eglChooseConfig",
            unsafe extern "C" fn(EGLDisplay, *const EGLint, *mut EGLConfig, EGLint, *mut EGLint) -> EGLBoolean
        ),
        eglCreateContext: sym!(
            "eglCreateContext",
            unsafe extern "C" fn(EGLDisplay, EGLConfig, EGLContext, *const EGLint) -> EGLContext
        ),
        eglCreateWindowSurface: sym!(
            "eglCreateWindowSurface",
            unsafe extern "C" fn(EGLDisplay, EGLConfig, *mut c_void, *const EGLint) -> EGLSurface
        ),
        eglMakeCurrent: sym!(
            "eglMakeCurrent",
            unsafe extern "C" fn(EGLDisplay, EGLSurface, EGLSurface, EGLContext) -> EGLBoolean
        ),
        eglSwapBuffers: sym!(
            "eglSwapBuffers",
            unsafe extern "C" fn(EGLDisplay, EGLSurface) -> EGLBoolean
        ),
        eglGetProcAddress: sym!(
            "eglGetProcAddress",
            unsafe extern "C" fn(*const c_char) -> *mut c_void
        ),
        eglQuerySurface: sym!(
            "eglQuerySurface",
            unsafe extern "C" fn(EGLDisplay, EGLSurface, EGLint, *mut EGLint) -> EGLBoolean
        ),
        eglDestroySurface: sym!(
            "eglDestroySurface",
            unsafe extern "C" fn(EGLDisplay, EGLSurface) -> EGLBoolean
        ),
    })
}

extern "C" {
    fn ANativeWindow_fromSurface(env: *mut jni::sys::JNIEnv, surface: *mut jni::sys::_jobject) -> *mut c_void;
    fn ANativeWindow_release(window: *mut c_void);
    fn ANativeWindow_getWidth(window: *mut c_void) -> c_int;
    fn ANativeWindow_getHeight(window: *mut c_void) -> c_int;
}

// ---------------------------------------------------------------- 创建 SurfaceView

struct Overlay {
    holder: GlobalRef,
}

fn new_global(env: &mut JNIEnv, obj: JObject) -> Option<GlobalRef> {
    env.new_global_ref(obj).ok()
}

/// 在游戏 Activity 上叠加一个透明的 SurfaceView。
/// 必须在 UI 线程调用（JNI_OnLoad 即在 UI 线程）。
fn create_overlay(env: &mut JNIEnv) -> Option<Overlay> {
    let activity = crate::android::utils::get_activity(unsafe { env.unsafe_clone() })?;

    // SurfaceView(activity)
    let sv = env
        .new_object(
            "android/view/SurfaceView",
            "(Landroid/content/Context;)V",
            &[(&activity).into()],
        )
        .ok()?;

    // setZOrderMediaOverlay(true)：叠在游戏 surface 之上
    env.call_method(&sv, "setZOrderMediaOverlay", "(Z)V", &[JValue::Bool(1)])
        .ok()?;
    // 不消费触摸事件，让事件穿透到游戏
    let _ = env.call_method(&sv, "setClickable", "(Z)V", &[JValue::Bool(0)]);
    let _ = env.call_method(&sv, "setFocusable", "(Z)V", &[JValue::Bool(0)]);

    // holder + 半透明像素格式（否则表面不透明、会盖住游戏画面）
    let holder = env
        .call_method(&sv, "getHolder", "()Landroid/view/SurfaceHolder;", &[])
        .ok()?
        .l()
        .ok()?;
    // PixelFormat.TRANSLUCENT = -3
    let _ = env.call_method(&holder, "setFormat", "(I)V", &[JValue::Int(-3)]);

    // decorView.addView(sv, MATCH_PARENT, MATCH_PARENT)
    let window = env
        .call_method(&activity, "getWindow", "()Landroid/view/Window;", &[])
        .ok()?
        .l()
        .ok()?;
    let decor = env
        .call_method(&window, "getDecorView", "()Landroid/view/View;", &[])
        .ok()?
        .l()
        .ok()?;
    let lp = env
        .new_object(
            "android/view/ViewGroup$LayoutParams",
            "(II)V",
            &[JValue::Int(-1), JValue::Int(-1)],
        )
        .ok()?;
    env.call_method(
        &decor,
        "addView",
        "(Landroid/view/View;Landroid/view/ViewGroup$LayoutParams;)V",
        &[(&sv).into(), (&lp).into()],
    )
    .ok()?;

    info!("overlay: SurfaceView 已叠加");
    Some(Overlay {
        holder: new_global(env, holder)?,
    })
}

// ---------------------------------------------------------------- 渲染线程

struct GlState {
    fns: &'static EglFns,
    display: EGLDisplay,
    surface: EGLSurface,
    context: EGLContext,
    painter: egui_glow::Painter,
    size: (i32, i32),
}

fn render_loop(vm: JavaVM, overlay: Overlay) {
    let Some(fns) = (unsafe { load_egl() }) else {
        error!("overlay: 加载 libEGL 失败");
        return;
    };
    let fns: &'static EglFns = Box::leak(Box::new(fns));

    let mut env = match vm.attach_current_thread() {
        Ok(e) => e,
        Err(e) => {
            error!("overlay: attach 失败 {}", e);
            return;
        }
    };

    let mut state: Option<GlState> = None;
    let mut logged_wait = false;
    let mut idle_cleared = false;

    loop {
        // 每帧重新取 Surface（Activity 重建 / surface 重建都能自愈）
        let surf_obj = env
            .call_method(&overlay.holder, "getSurface", "()Landroid/view/Surface;", &[])
            .ok()
            .and_then(|v| v.l().ok());

        let valid = surf_obj
            .as_ref()
            .map(|s| {
                env.call_method(s, "isValid", "()Z", &[])
                    .ok()
                    .and_then(|v| v.z().ok())
                    .unwrap_or(false)
            })
            .unwrap_or(false);

        if !valid {
            if state.take().is_some() {
                info!("overlay: surface 失效，等待重建");
            }
            if !logged_wait {
                info!("overlay: 等待 surface 就绪");
                logged_wait = true;
            }
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }

        if state.is_none() {
            match unsafe { setup_gl(fns, &mut env, surf_obj.as_ref().unwrap()) } {
                Ok(s) => {
                    info!("overlay: EGL 就绪 {}x{}", s.size.0, s.size.1);
                    state = Some(s);
                }
                Err(e) => {
                    error!("overlay: EGL 初始化失败 {}", e);
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
            }
        }

        let Some(st) = state.as_mut() else { continue };
        let drew = unsafe { draw_frame(st) };
        if drew {
            idle_cleared = false;
            std::thread::sleep(Duration::from_millis(16));
        } else if idle_cleared {
            // GUI 关闭且已呈现过透明帧：低频空转，避免持续刷新耗电
            std::thread::sleep(Duration::from_millis(200));
        } else {
            idle_cleared = true;
            std::thread::sleep(Duration::from_millis(16));
        }
    }
}

unsafe fn setup_gl(
    fns: &'static EglFns,
    env: &mut JNIEnv,
    surface: &JObject,
) -> Result<GlState, String> {
    let display = (fns.eglGetDisplay)(std::ptr::null());
    if display.is_null() {
        return Err("eglGetDisplay".into());
    }
    let mut major = 0;
    let mut minor = 0;
    if (fns.eglInitialize)(display, &mut major, &mut minor) == 0 {
        return Err("eglInitialize".into());
    }

    let attrs = [
        EGL_SURFACE_TYPE, EGL_WINDOW_BIT,
        EGL_RENDERABLE_TYPE, EGL_OPENGL_ES2_BIT,
        EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8, EGL_BLUE_SIZE, 8, EGL_ALPHA_SIZE, 8,
        EGL_DEPTH_SIZE, 0,
        EGL_NONE,
    ];
    let mut config: EGLConfig = std::ptr::null_mut();
    let mut num = 0;
    if (fns.eglChooseConfig)(display, attrs.as_ptr(), &mut config, 1, &mut num) == 0 || num == 0 {
        return Err("eglChooseConfig".into());
    }

    let ctx_attrs = [EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE];
    let context = (fns.eglCreateContext)(display, config, std::ptr::null_mut(), ctx_attrs.as_ptr());
    if context.is_null() {
        return Err("eglCreateContext".into());
    }

    let native_window = ANativeWindow_fromSurface(env.get_raw(), surface.as_raw());
    if native_window.is_null() {
        return Err("ANativeWindow_fromSurface".into());
    }
    let egl_surface = (fns.eglCreateWindowSurface)(display, config, native_window, std::ptr::null());
    ANativeWindow_release(native_window);
    if egl_surface.is_null() {
        return Err("eglCreateWindowSurface".into());
    }
    if (fns.eglMakeCurrent)(display, egl_surface, egl_surface, context) == 0 {
        return Err("eglMakeCurrent".into());
    }

    let mut w = 0;
    let mut h = 0;
    (fns.eglQuerySurface)(display, egl_surface, EGL_WIDTH, &mut w);
    (fns.eglQuerySurface)(display, egl_surface, EGL_HEIGHT, &mut h);

    let get_proc = fns.eglGetProcAddress;
    let gl = unsafe {
        glow::Context::from_loader_function_cstr(|s| {
            let p = (get_proc)(s.as_ptr());
            if p.is_null() {
                // EGL 扩展函数回落到 dlsym
                libc::dlsym(libc::RTLD_DEFAULT, s.as_ptr())
            } else {
                p
            }
        })
    };
    let painter = egui_glow::Painter::new(Arc::new(gl), "", None, false)
        .map_err(|e| format!("Painter: {e}"))?;

    Ok(GlState {
        fns,
        display,
        surface: egl_surface,
        context,
        painter,
        size: (w, h),
    })
}

unsafe fn draw_frame(st: &mut GlState) -> bool {
    let gl = st.painter.gl().clone();
    unsafe {
        gl.viewport(0, 0, st.size.0, st.size.1);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT);
    }

    let mut drew = false;
    {
        let mut gui = Gui::instance_or_init("android.menu_open_key").lock().unwrap();
        if !gui.is_empty() && gui.start_time.elapsed().as_secs_f32() >= 1.0 {
            gui.set_screen_size(st.size.0, st.size.1);
            let output = gui.run();
            let prims = gui.context.tessellate(output.shapes, output.pixels_per_point);
            let dims: [u32; 2] = [st.size.0 as u32, st.size.1 as u32];

            let prev_scissor = unsafe { gl.is_enabled(glow::SCISSOR_TEST) };
            let prev_blend = unsafe { gl.is_enabled(glow::BLEND) };
            let prev_cull = unsafe { gl.is_enabled(glow::CULL_FACE) };
            let prev_depth = unsafe { gl.is_enabled(glow::DEPTH_TEST) };

            drew = true;
            st.painter.paint_and_update_textures(
                dims,
                output.pixels_per_point,
                &prims,
                &output.textures_delta,
            );

            unsafe {
                if prev_scissor { gl.enable(glow::SCISSOR_TEST) } else { gl.disable(glow::SCISSOR_TEST) }
                if prev_blend { gl.enable(glow::BLEND) } else { gl.disable(glow::BLEND) }
                if prev_cull { gl.enable(glow::CULL_FACE) } else { gl.disable(glow::CULL_FACE) }
                if prev_depth { gl.enable(glow::DEPTH_TEST) } else { gl.disable(glow::DEPTH_TEST) }
            }
        }
    }

    (st.fns.eglSwapBuffers)(st.display, st.surface);
    let _ = st.context;
    drew
}

// ---------------------------------------------------------------- 入口

static TRIED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn is_active() -> bool {
    ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
}

/// 必须在 UI 线程调用（addView 的限制）。
/// 因此这里不做主动初始化，而是由 input_hook 在第一次收到输入事件时调用 ——
/// nativeInjectEvent 跑在 UI 线程，且时机一定晚于 Unity 建好自己的 surface。
pub fn ensure(env: &mut JNIEnv) {
    if TRIED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let Some(overlay) = create_overlay(env) else {
        warn!("overlay: 创建失败，沿用 eglSwapBuffers 渲染");
        return;
    };
    let Ok(vm) = env.get_java_vm() else {
        warn!("overlay: 取不到 JavaVM");
        return;
    };
    ACTIVE.store(true, std::sync::atomic::Ordering::SeqCst);
    std::thread::Builder::new()
        .name("hachimi-overlay".into())
        .spawn(move || render_loop(vm, overlay))
        .map(|_| info!("overlay: 渲染线程已启动"))
        .unwrap_or_else(|e| {
            error!("overlay: 启动渲染线程失败 {}", e);
            ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
        });
}
