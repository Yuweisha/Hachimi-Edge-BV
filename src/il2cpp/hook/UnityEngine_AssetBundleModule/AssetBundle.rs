use std::sync::Mutex;

use fnv::FnvHashMap;
use once_cell::sync::Lazy;
use widestring::Utf16Str;

use crate::{core::{Hachimi, ext::Utf16StringExt, game::Region, hachimi::AssetMetadata}, il2cpp::{
    api::{il2cpp_array_new, il2cpp_resolve_icall}, ext::{Il2CppObjectExt, Il2CppStringExt, StringExt}, hook::{
        mscorlib::Byte,
        umamusume::{StoryParamChangeEffect, StoryRaceTextAsset, StoryTimelineData, TextDotData, TextRubyData},
        Cute_UI_Assembly::AtlasReference,
        UnityEngine_CoreModule::{GameObject, Texture2D, Object}
    }, symbols::{Array, GCHandle}, types::*
}};

pub const ASSET_PATH_PREFIX: &str = "assets/_gallopresources/bundle/resources/";

pub struct RequestInfo {
    pub name_handle: GCHandle,
    pub bundle: usize // *mut Il2CppObject (this)
}
impl RequestInfo {
    pub fn name(&self) -> *mut Il2CppString {
        self.name_handle.target() as _
    }
}
pub static REQUEST_INFOS: Lazy<Mutex<FnvHashMap<usize, RequestInfo>>> = Lazy::new(|| Mutex::default());

// ---- 外部 mod 资源覆盖（{data_dir}/mods，跨平台：Android = /sdcard/Android/media/<pkg>/hachimi/mods）----
/// asset 名称 -> asset 对象指针。bundle 由 MOD_HANDLES 永久持有，避免被卸载/GC。
static MOD_ASSETS: Lazy<Mutex<FnvHashMap<String, usize>>> = Lazy::new(|| Mutex::default());
/// 必须一直持有：GCHandle 的 Drop 会释放句柄，bundle 随之失效（实测会导致加载卡死）
static MOD_HANDLES: Lazy<Mutex<Vec<GCHandle>>> = Lazy::new(|| Mutex::default());
/// 与 MOD_HANDLES 一一对应的裸指针，供 LoadAsset 遍历
static MOD_BUNDLE_PTRS: Lazy<Mutex<Vec<usize>>> = Lazy::new(|| Mutex::default());
/// asset 名（小写、完整路径）-> 提供它的 mod bundle 指针（只查表，避免每次都调 LoadAsset）
static MOD_ASSET_NAMES: Lazy<Mutex<FnvHashMap<String, usize>>> = Lazy::new(|| Mutex::default());
static MOD_LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// mods 目录里的松散 PNG：小写文件名(去扩展名) -> 路径
static MOD_IMAGES: Lazy<Mutex<FnvHashMap<String, std::path::PathBuf>>> =
    Lazy::new(|| Mutex::default());

fn scan_mod_images(dir: &std::path::Path) {
    let mut count = 0usize;
    let mut stack = vec![dir.to_path_buf()];
    let mut map = MOD_IMAGES.lock().unwrap();
    while let Some(cur) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&cur) else { continue };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if !ext.eq_ignore_ascii_case("png") {
                // 非图片：由 load_mods_once 当作 AssetBundle 加载，这里不处理
                continue;
            }
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if stem.is_empty() {
                continue;
            }
            map.insert(stem.to_ascii_lowercase(), path);
            count += 1;
        }
    }
    if count > 0 {
        info!("[mods] 索引 {count} 张松散纹理");
    }
}

fn apply_mod_texture(asset: *mut Il2CppObject) -> bool {
    if asset.is_null() {
        return false;
    }
    let klass = unsafe { crate::il2cpp::api::il2cpp_object_get_class(asset) };
    if klass.is_null() {
        return false;
    }
    let cls_name = unsafe {
        let n = crate::il2cpp::api::il2cpp_class_get_name(klass);
        if n.is_null() { String::new() } else { std::ffi::CStr::from_ptr(n).to_string_lossy().to_string() }
    };
    if cls_name != "Texture2D" {
        return false;
    }
    let name_ptr = Object::get_name(asset);
    if name_ptr.is_null() {
        return false;
    }
    let name = unsafe { (*name_ptr).as_utf16str().to_string() };
    let key = name.to_ascii_lowercase();
    let path = MOD_IMAGES.lock().unwrap().get(&key).cloned();
    let Some(path) = path else { return false };
    // 复用翻译贴图的加载路径：直接把 PNG 写进已加载的 Texture2D
    let ok = Texture2D::load_image_file(asset, &path, false);
    info!("[mods] 替换纹理 {name} <- {} ({ok})", path.display());
    ok
}
static mut GET_ALL_ASSET_NAMES_ADDR: usize = 0;

type GetAllAssetNamesFn = extern "C" fn(this: *mut Il2CppObject) -> *mut Il2CppArray;

fn normalize_asset_name(name: &str) -> String {
    // 游戏里可能带 "assets/_gallopresources/bundle/resources/" 前缀，也可能带 .prefab 后缀
    let n = name.trim();
    let n = n.rsplit('/').next().unwrap_or(n);
    n.trim_end_matches(".prefab").to_ascii_lowercase()
}

/// 扫描 {data_dir}/mods 下所有文件并建索引。只读，不写游戏目录。
pub fn load_mods_once() {
    if MOD_LOADED.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }

    let dir = Hachimi::instance().game.data_dir.join("mods");
    if !dir.exists() {
        info!("[mods] {} 不存在，跳过", dir.display());
        return;
    }
    let addr = unsafe { GET_ALL_ASSET_NAMES_ADDR };
    if addr == 0 {
        warn!("[mods] GetAllAssetNames 地址为空");
        return;
    }
    let get_all: GetAllAssetNamesFn = unsafe { std::mem::transmute(addr) };

    let mut files: Vec<std::path::PathBuf> = Vec::new();
    let mut stack = vec![dir.clone()];
    while let Some(cur) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&cur) else { continue };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                files.push(path);
            }
        }
    }

    let mut loaded = 0usize;
    let mut assets = 0usize;
    for path in files {
        let Some(path_str) = path.to_str() else { continue };
        let c_path = path_str.to_il2cpp_string();
        let bundle = LoadFromFile_Internal_orig(c_path, 0, 0);
        if bundle.is_null() {
            continue;
        }
        let names = unsafe { get_all(bundle) };
        if names.is_null() {
            continue;
        }
        let arr = Array::<*mut Il2CppString>::from(names);
        let slice = unsafe { arr.as_slice() };
        // 移动进全局表，绝不让它 Drop（每个 bundle 只创建一次句柄）
        MOD_HANDLES.lock().unwrap().push(GCHandle::new(bundle, false));
        MOD_BUNDLE_PTRS.lock().unwrap().push(bundle as usize);
        // 建立 asset 名索引（只查表，不重复调用 LoadAsset —— Android 上那样会拖死主线程）
        if let Ok(names_arr) = std::panic::catch_unwind(|| unsafe {
            let f: GetAllAssetNamesFn = std::mem::transmute(GET_ALL_ASSET_NAMES_ADDR);
            f(bundle)
        }) {
            if !names_arr.is_null() {
                let arr = Array::<*mut Il2CppString>::from(names_arr);
                for name_ref in unsafe { arr.as_slice() }.iter() {
                    let name_ptr = *name_ref as *mut Il2CppString;
                    if name_ptr.is_null() {
                        continue;
                    }
                    let raw = unsafe { (*name_ptr).as_utf16str().to_string() };
                    MOD_ASSET_NAMES
                        .lock()
                        .unwrap()
                        .insert(raw.to_ascii_lowercase(), bundle as usize);
                }
            }
        }
        let mut map = MOD_ASSETS.lock().unwrap();
        for name_ref in slice.iter() {
            let name_ptr = *name_ref as *mut Il2CppString;
            if name_ptr.is_null() {
                continue;
            }
            let raw = unsafe { (*name_ptr).as_utf16str().to_string() };
            let key = normalize_asset_name(&raw);
            if key.is_empty() {
                continue;
            }
            map.insert(key, bundle as usize);
            assets += 1;
        }
        loaded += 1;
    }
    info!("[mods] 已加载 {loaded} 个 bundle，索引 {assets} 个 asset");
    scan_mod_images(&dir);
}

pub fn check_asset_bundle_name(this: *mut Il2CppObject, metadata: &AssetMetadata) -> bool {
    if let Some(meta_bundle_name) = &metadata.bundle_name {
        let name_ptr = Object::get_name(this);
        if Hachimi::instance().game.region == Region::Japan {
            if !name_ptr.is_null() {
                let logical_name = unsafe { (*name_ptr).as_utf16str().path_filename() };

                if let Some(real_hash) = crate::il2cpp::sql::MetaData::get_hash(&logical_name.to_string()) {
                    if real_hash == *meta_bundle_name {
                        return true;
                    } else {
                        warn!("Expected bundle {}, got {}", meta_bundle_name, real_hash);
                        return false;
                    }
                }
    
                return false;
            }
        } else {
            return true; // Unsolved for other regions for now
        }

        warn!("Failed to resolve bundle path for metadata check!");
    }

    true
}

type LoadAssetFn = extern "C" fn(this: *mut Il2CppObject, name: *mut Il2CppString, type_: *mut Il2CppObject) -> *mut Il2CppObject;
#[cfg(target_os = "android")]
static mut MODS_BUNDLES_CACHE: Option<FnvHashMap<String, *mut Il2CppObject>> = None;
#[cfg(target_os = "android")]
static INIT_MODS_BUNDLES: std::sync::Once = std::sync::Once::new();

#[cfg(target_os = "android")]
static mut EMPTY_MODS: Option<FnvHashMap<String, *mut Il2CppObject>> = None;

/// 空 mod 表（缓存构建失败时退化使用）。static mut 不受 Sync 约束。
#[cfg(target_os = "android")]
fn empty_mods() -> &'static FnvHashMap<String, *mut Il2CppObject> {
    unsafe {
        let slot = &mut *std::ptr::addr_of_mut!(EMPTY_MODS);
        if slot.is_none() {
            *slot = Some(FnvHashMap::default());
        }
        slot.as_ref().unwrap()
    }
}

#[cfg(target_os = "android")]
fn get_mods_bundles_cache() -> &'static FnvHashMap<String, *mut Il2CppObject> {
    unsafe {
        INIT_MODS_BUNDLES.call_once(|| {
            use crate::{core::Hachimi, il2cpp::ext::LocalizedDataExt};
            let hachimi = Hachimi::instance();
            let localized_data = hachimi.localized_data.load();
            let mods_bundles = localized_data.load_mods_asset_bundles();
            info!("[mods] 全局缓存 {} 个 bundle", mods_bundles.len());
            MODS_BUNDLES_CACHE = Some(mods_bundles);
        });
        // 不用 unwrap：若上面的闭包曾 panic，缓存会是 None，
        // unwrap 会在每次 LoadAsset 时 panic → abort。退化为空表即可。
        match MODS_BUNDLES_CACHE.as_ref() {
            Some(m) => m,
            None => empty_mods(),
        }
    }
}

extern "C" fn LoadAsset_Internal(this: *mut Il2CppObject, name: *mut Il2CppString, type_: *mut Il2CppObject) -> *mut Il2CppObject {
    // ===== Android：与 RanKaeder 参考实现逐字一致，不做任何增删 =====
    #[cfg(target_os = "android")]
    {
        // 只用全局缓存的mods bundles，不再每次重新加载
        let mods_bundles = get_mods_bundles_cache();
        for (_bundle_name, mod_bundle) in mods_bundles.iter() {
            if mod_bundle.is_null() {
                continue;
            }

            // 尝试从mod bundle加载同名资源
            let mod_asset = get_orig_fn!(LoadAsset_Internal, LoadAssetFn)(*mod_bundle, name, type_);
            if !mod_asset.is_null() {
                // 找到mod资源，使用mod版本
                on_LoadAsset(*mod_bundle, mod_asset, name);
                return mod_asset;
            }
        }

        // mod中没有找到，使用原始资源
        let asset = get_orig_fn!(LoadAsset_Internal, LoadAssetFn)(this, name, type_);
        on_LoadAsset(this, asset, name);
        return asset;
    }

    // ===== Windows：asset 名索引 + 松散 PNG 纹理替换 =====
    #[cfg(not(target_os = "android"))]
    {
        if !name.is_null() {
            let raw = unsafe { (*name).as_utf16str().to_string() };
            let bundle = MOD_ASSET_NAMES.lock().unwrap().get(&raw.to_ascii_lowercase()).copied();
            if let Some(bundle) = bundle {
                if bundle != 0 {
                    let asset = get_orig_fn!(LoadAsset_Internal, LoadAssetFn)(
                        bundle as *mut Il2CppObject,
                        name,
                        type_,
                    );
                    if !asset.is_null() {
                        info!("[mods] 命中 mod 资源");
                        return asset;
                    }
                }
            }
        }
        if !name.is_null() {
            let raw = unsafe { (*name).as_utf16str().to_string() };
            let key = normalize_asset_name(&raw);
            if !key.is_empty() {
                let hit = MOD_ASSETS.lock().unwrap().get(&key).copied();
                if let Some(asset) = hit {
                    info!("[mods] 覆盖 asset: {raw}");
                    return asset as *mut Il2CppObject;
                }
            }
        }
        let asset = get_orig_fn!(LoadAsset_Internal, LoadAssetFn)(this, name, type_);
        if !asset.is_null() {
            apply_mod_texture(asset);
        }
        on_LoadAsset(this, asset, name);
        return asset;
    }

    #[allow(unreachable_code)]
    std::ptr::null_mut()
}

pub fn LoadAsset_Internal_orig(this: *mut Il2CppObject, name: *mut Il2CppString, type_: *mut Il2CppObject) -> *mut Il2CppObject {
    get_orig_fn!(LoadAsset_Internal, LoadAssetFn)(this, name, type_)
}

type LoadAssetAsyncFn = extern "C" fn(this: *mut Il2CppObject, name: *mut Il2CppString, type_: *mut Il2CppObject) -> *mut Il2CppObject;
extern "C" fn LoadAssetAsync_Internal(this: *mut Il2CppObject, name: *mut Il2CppString, type_: *mut Il2CppObject) -> *mut Il2CppObject {
    let request = get_orig_fn!(LoadAssetAsync_Internal, LoadAssetAsyncFn)(this, name, type_);
    let info = RequestInfo {
        name_handle: GCHandle::new(name as _, false), // is name even guaranteed to survive in memory..?
        bundle: this as usize
    };
    REQUEST_INFOS.lock().unwrap().insert(request as usize, info);
    request
}

type OnLoadAssetFn = fn(bundle: *mut Il2CppObject, asset: *mut Il2CppObject, name: &Utf16Str);
pub fn on_LoadAsset(bundle: *mut Il2CppObject, asset: *mut Il2CppObject, name: *mut Il2CppString) {
    let class = unsafe { (*asset).klass() };
    let handler: OnLoadAssetFn = if class == GameObject::class() {
        GameObject::on_LoadAsset
    }
    else if class == StoryTimelineData::class() {
        StoryTimelineData::on_LoadAsset
    }
    else if class == Texture2D::class() {
        Texture2D::on_LoadAsset
    }
    else if class == AtlasReference::class() {
        AtlasReference::on_LoadAsset
    }
    else if class == StoryRaceTextAsset::class() {
        StoryRaceTextAsset::on_LoadAsset
    }
    else if class == TextRubyData::class() {
        TextRubyData::on_LoadAsset
    }
    else if class == TextDotData::class() {
        TextDotData::on_LoadAsset
    }
    else if class == StoryParamChangeEffect::class() {
        StoryParamChangeEffect::on_LoadAsset
    }
    else {
        return;
    };

    // 致命防护：on_LoadAsset 的各 handler 会做资源替换（翻译贴图/Flash/时间轴等），
    // 其中任何越界 panic 都会穿过本文件外层的 extern "C"（LoadAsset_Internal /
    // AssetBundleRequest::GetResult），Rust 无法跨 FFI 边界 unwind → 直接 abort。
    // 这里就地兜住：替换失败只记错误、保留原资源，绝不让进程退出。
    let name_str = unsafe { (*name).as_utf16str() };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        handler(bundle, asset, name_str);
    }));
    if let Err(e) = result {
        let msg = if let Some(s) = e.downcast_ref::<&str>() {
            (*s).to_owned()
        } else if let Some(s) = e.downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic".to_owned()
        };
        error!("[on_LoadAsset] asset 后处理 panic，已跳过: {} ({})", name_str, msg);
    }
}

type LoadFromFileInternalFn = extern "C" fn(path: *mut Il2CppString, crc: u32, offset: u64) -> *mut Il2CppObject;
static LOAD_LOG_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

extern "C" fn LoadFromFile_Internal(path: *mut Il2CppString, crc: u32, offset: u64) -> *mut Il2CppObject {
    get_orig_fn!(LoadFromFile_Internal, LoadFromFileInternalFn)(path, crc, offset)
}

pub fn LoadFromFile_Internal_orig(path: *mut Il2CppString, crc: u32, offset: u64) -> *mut Il2CppObject {
    LoadFromFile_Internal(path, crc, offset)
}

def_method_wrapper_fn!(LoadFromMemoryAsync_Internal, LOADFROMMEMORYASYNC_ADDR, *mut Il2CppObject, binary: *mut Il2CppObject, crc: u32);

pub fn load_from_memory_async(binary: &[u8]) -> (*mut Il2CppObject, *mut Il2CppObject) {
    let array = il2cpp_array_new(Byte::class(), binary.len());
    unsafe {
        std::ptr::copy_nonoverlapping(
            binary.as_ptr(),
            (array as *mut u8).offset(0x20),
            binary.len()
        );
    }
    let request = LoadFromMemoryAsync_Internal(array as *mut Il2CppObject, 0);
    (array as *mut Il2CppObject, request)
}

pub fn init(_UnityEngine_AssetBundleModule: *const Il2CppImage) {
    //get_class_or_return!(UnityEngine_AssetBundleModule, UnityEngine, AssetBundle);
    unsafe {
        LOADFROMMEMORYASYNC_ADDR = il2cpp_resolve_icall(
            c"UnityEngine.AssetBundle::LoadFromMemoryAsync_Internal(System.Byte[],System.UInt32)".as_ptr()
        );
    }

    unsafe {
        GET_ALL_ASSET_NAMES_ADDR = il2cpp_resolve_icall(
            c"UnityEngine.AssetBundle::GetAllAssetNames()".as_ptr()
        );
    }

    let LoadAsset_Internal_addr = il2cpp_resolve_icall(
        c"UnityEngine.AssetBundle::LoadAsset_Internal(System.String,System.Type)".as_ptr()
    );
    let LoadAssetAsync_Internal_addr = il2cpp_resolve_icall(
        c"UnityEngine.AssetBundle::LoadAssetAsync_Internal(System.String,System.Type)".as_ptr()
    );
    let LoadFromFile_Internal_addr = il2cpp_resolve_icall(
        c"UnityEngine.AssetBundle::LoadFromFile_Internal(System.String,System.UInt32,System.UInt64)".as_ptr()
    );

    new_hook!(LoadAsset_Internal_addr, LoadAsset_Internal);
    new_hook!(LoadAssetAsync_Internal_addr, LoadAssetAsync_Internal);
    new_hook!(LoadFromFile_Internal_addr, LoadFromFile_Internal);
}
