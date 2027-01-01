use std::{cell::OnceCell, os::raw::c_long};

use jni::{objects::JString, JNIEnv};

use crate::{android::{game_impl, hook, plugin_loader, zygisk::{internal::{api_table, module_abi}, AppSpecializeArgs, ServerSpecializeArgs}}, core::{game::Region, Hachimi}};

const ZYGISK_API_VERSION: c_long = 4;

pub struct Module {
    env: *mut jni::sys::JNIEnv,
    is_game: bool
}

impl Module {
    fn new(env: *mut jni::sys::JNIEnv) -> Self {
        Self {
            env,
            is_game: false
        }
    }
}

static mut PACKAGE_NAME: OnceCell<String> = OnceCell::new();
pub fn get_package_name() -> Option<&'static String> {
    unsafe { PACKAGE_NAME.get() }
}

unsafe extern "C" fn pre_app_specialize(this: *mut Module, args: *mut AppSpecializeArgs) {
    let mut env = unsafe { JNIEnv::from_raw((*this).env).unwrap() };
    let jstr = JString::from_raw(*(*args).nice_name);
    let java_str = env.get_string(&jstr).unwrap();
    let package_name = java_str.to_string_lossy();
    _ = PACKAGE_NAME.set(package_name.to_string());

    (*this).is_game = game_impl::get_region(&package_name) != Region::Unknown;
}

unsafe extern "C" fn post_app_specialize(this: *mut Module, _args: *const AppSpecializeArgs) {
    if (*this).is_game {
        // Zygisk 不经过 JNI_OnLoad，必须自己登记 JavaVM，
        // 否则后续 java_vm() 返回 None，on_game_initialized 会 panic。
        // 此时 log_impl 还没初始化，info! 会丢；直接写 logcat
        extern "C" {
            fn __android_log_write(prio: i32, tag: *const u8, text: *const u8) -> i32;
        }
        unsafe fn raw_log(msg: &str) {
            let mut s = String::from(msg);
            s.push('\0');
            __android_log_write(4, c"ZygiskBV".as_ptr() as *const u8, s.as_ptr());
        }
        match jni::JNIEnv::from_raw((*this).env) {
            Ok(mut env) => match env.get_java_vm() {
                Ok(vm) => {
                    crate::android::main::set_java_vm(vm);
                    raw_log("[zygisk] JavaVM registered ok");
                }
                Err(_) => raw_log("[zygisk] get_java_vm FAILED"),
            },
            Err(_) => raw_log("[zygisk] JNIEnv::from_raw FAILED"),
        }
        if !Hachimi::init() {
            return;
        }
        let hachimi = Hachimi::instance();
        *hachimi.plugins.lock().unwrap() = plugin_loader::load_libraries();
        hook::init((*this).env);
    }
}

unsafe extern "C" fn pre_server_specialize(_this: *mut Module, _args: *mut ServerSpecializeArgs) {

}

unsafe extern "C" fn post_server_specialize(_this: *mut Module, _args: *const ServerSpecializeArgs) {

}

static mut MODULE: OnceCell<Module> = OnceCell::new();
static mut ABI: OnceCell<module_abi<Module>> = OnceCell::new();

#[no_mangle]
pub unsafe extern "C" fn zygisk_module_entry(api: *mut api_table<Module>, env: *mut jni::sys::JNIEnv) {
    let module = Module::new(env);
    if MODULE.set(module).is_err() { return; }

    let abi = module_abi {
        api_version: ZYGISK_API_VERSION,
        impl_: MODULE.get_mut().unwrap(),
        preAppSpecialize: Some(pre_app_specialize),
        postAppSpecialize: Some(post_app_specialize),
        preServerSpecialize: Some(pre_server_specialize),
        postServerSpecialize: Some(post_server_specialize)
    };
    if ABI.set(abi).is_err() { return; }

    (*api).registerModule.unwrap()(api, ABI.get_mut().unwrap());
}

#[no_mangle]
pub unsafe extern "C" fn zygisk_companion_entry(_arg1: ::std::os::raw::c_int) {

}
