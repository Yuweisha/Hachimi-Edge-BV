// 只读探针：读取游戏收到的 HTTP 响应体（Cute.Http.WWWRequest.bytes）。
//
// 不替换任何数据、不改流程，只在一个未被占用的点位（get_isDone）观测：
// 响应完成时把该对象的 bytes 打出来。UmaCurve 占的是 WWWRequest.Post /
// LZ4_* / InternalSetUrl / Enumerable.Concat / CertVerify*，与本模块无重叠。

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use once_cell::sync::Lazy;

use crate::il2cpp::{
    ext::Il2CppStringExt,
    symbols::{get_assembly_image, get_class, get_method_addr},
    types::*,
};

static CLASS: AtomicUsize = AtomicUsize::new(0);
static GET_IS_DONE_ADDR: AtomicUsize = AtomicUsize::new(0);
static GET_BYTES_ADDR: AtomicUsize = AtomicUsize::new(0);
static GET_ERROR_ADDR: AtomicUsize = AtomicUsize::new(0);
static GET_CODE_ADDR: AtomicUsize = AtomicUsize::new(0);
static SEEN_LIMIT: AtomicBool = AtomicBool::new(false);
static DH_GET_DATA_ADDR: AtomicUsize = AtomicUsize::new(0);
static DH_LOGGED: AtomicUsize = AtomicUsize::new(0);
static DECOMPRESS_ADDR: AtomicUsize = AtomicUsize::new(0);
static DECOMPRESS_LOGGED: AtomicUsize = AtomicUsize::new(0);

static SEEN: Lazy<Mutex<HashSet<usize>>> = Lazy::new(|| Mutex::new(HashSet::new()));
static LOGGED: AtomicUsize = AtomicUsize::new(0);

fn hex_prefix(bytes: &[u8], limit: usize) -> String {
    bytes
        .iter()
        .take(limit)
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn printable(bytes: &[u8], limit: usize) -> String {
    bytes
        .iter()
        .take(limit)
        .map(|b| {
            if (0x20..0x7f).contains(b) {
                *b as char
            } else {
                '.'
            }
        })
        .collect()
}

/// 最近若干个响应体（仅内存，不落盘）。供 IPC `HttpBody` 读取。
static BODIES: Lazy<Mutex<std::collections::VecDeque<Vec<u8>>>> =
    Lazy::new(|| Mutex::new(std::collections::VecDeque::new()));
const BODIES_MAX: usize = 120;
const BODIES_BUDGET: usize = 48 * 1024 * 1024;

fn stash_body(bytes_ptr: *mut Il2CppArray) {
    if bytes_ptr.is_null() {
        return;
    }
    let (len, data) = unsafe {
        let len = *((bytes_ptr as *const u8).add(0x18) as *const usize);
        let data = (bytes_ptr as *const u8).add(0x20);
        (len, data)
    };
    if len == 0 || len > 8 * 1024 * 1024 {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(data, len) };
    let mut queue = BODIES.lock().unwrap_or_else(|e| e.into_inner());
    queue.push_back(slice.to_vec());
    let mut total: usize = queue.iter().map(|b| b.len()).sum();
    while queue.len() > BODIES_MAX || total > BODIES_BUDGET {
        if let Some(dropped) = queue.pop_front() {
            total = total.saturating_sub(dropped.len());
        } else {
            break;
        }
    }
}

/// 取第 index 个（0 = 最旧）；index 为 None 时取最新。返回 (总条数, 该条序号, 数据)
pub fn body_at(index: Option<usize>) -> (usize, usize, Vec<u8>) {
    let queue = BODIES.lock().unwrap_or_else(|e| e.into_inner());
    let count = queue.len();
    if count == 0 {
        return (0, 0, Vec::new());
    }
    let idx = index.unwrap_or(count - 1).min(count - 1);
    (count, idx, queue[idx].clone())
}

type IsDoneFn = extern "C" fn(this: *mut Il2CppObject) -> bool;
type BytesFn = extern "C" fn(this: *mut Il2CppObject) -> *mut Il2CppArray;
type ErrorFn = extern "C" fn(this: *mut Il2CppObject) -> *mut Il2CppString;
type CodeFn = extern "C" fn(this: *mut Il2CppObject) -> i64;

fn report(this: *mut Il2CppObject, bytes_ptr: *mut Il2CppArray) {
    let n = LOGGED.load(Ordering::Relaxed);
    if n >= 40 || this.is_null() {
        return;
    }
    {
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        if seen.contains(&(this as usize)) {
            return;
        }
        seen.insert(this as usize);
        if seen.len() > 4096 {
            seen.clear();
            seen.insert(this as usize);
        }
    }

    let code = unsafe {
        let addr = GET_CODE_ADDR.load(Ordering::Acquire);
        if addr == 0 {
            -1
        } else {
            let f: CodeFn = std::mem::transmute(addr);
            f(this)
        }
    };

    let error = unsafe {
        let addr = GET_ERROR_ADDR.load(Ordering::Acquire);
        if addr == 0 {
            String::new()
        } else {
            let f: ErrorFn = std::mem::transmute(addr);
            let raw = f(this);
            if raw.is_null() {
                String::new()
            } else {
                (&*raw).as_utf16str().to_string()
            }
        }
    };

    if bytes_ptr.is_null() {
        info!("[resp-probe] code={} error={:?} bytes=<null>", code, error);
        LOGGED.fetch_add(1, Ordering::Relaxed);
        return;
    }

    let len = unsafe { *((bytes_ptr as *const u8).add(0x18) as *const usize) };
    let data = unsafe { (bytes_ptr as *const u8).add(0x20) as *const u8 };
    let slice = unsafe { std::slice::from_raw_parts(data, len.min(4096)) };
    info!(
        "[resp-probe] code={} error={:?} len={} head={} ascii={:?}",
        code,
        error,
        len,
        hex_prefix(slice, 48),
        printable(slice, 64)
    );
    LOGGED.fetch_add(1, Ordering::Relaxed);
}

fn report_raw(tag: &str, bytes_ptr: *mut Il2CppArray) {
    let n = DH_LOGGED.load(Ordering::Relaxed);
    if n >= 40 || bytes_ptr.is_null() {
        return;
    }
    let len = unsafe { *((bytes_ptr as *const u8).add(0x18) as *const usize) };
    if len == 0 {
        return;
    }
    let data = unsafe { (bytes_ptr as *const u8).add(0x20) as *const u8 };
    let slice = unsafe { std::slice::from_raw_parts(data, len.min(4096)) };
    info!(
        "[resp-probe] {} len={} head={} ascii={:?}",
        tag,
        len,
        hex_prefix(slice, 48),
        printable(slice, 64)
    );
    DH_LOGGED.fetch_add(1, Ordering::Relaxed);
}

type DownloadGetDataFn = extern "C" fn(this: *mut Il2CppObject) -> *mut Il2CppArray;
extern "C" fn download_handler_get_data(this: *mut Il2CppObject) -> *mut Il2CppArray {
    let addr = DH_GET_DATA_ADDR.load(Ordering::Acquire);
    if addr == 0 {
        return std::ptr::null_mut();
    }
    let original: DownloadGetDataFn = unsafe { std::mem::transmute(addr) };
    let ret = original(this);
    report_raw("DownloadHandler.GetData", ret);
    ret
}

type DecompressResponseFn =
    extern "C" fn(data: *mut Il2CppArray, method: *mut std::ffi::c_void) -> *mut Il2CppArray;

fn describe(bytes_ptr: *mut Il2CppArray) -> (usize, String, String) {
    if bytes_ptr.is_null() {
        return (0, String::new(), String::new());
    }
    let len = unsafe { *((bytes_ptr as *const u8).add(0x18) as *const usize) };
    let data = unsafe { (bytes_ptr as *const u8).add(0x20) as *const u8 };
    let slice = unsafe { std::slice::from_raw_parts(data, len.min(4096)) };
    (len, hex_prefix(slice, 32), printable(slice, 1200))
}

extern "C" fn decompress_response(
    data: *mut Il2CppArray,
    method: *mut std::ffi::c_void,
) -> *mut Il2CppArray {
    let addr = DECOMPRESS_ADDR.load(Ordering::Acquire);
    if addr == 0 {
        return std::ptr::null_mut();
    }
    let original: DecompressResponseFn = unsafe { std::mem::transmute(addr) };
    let ret = original(data, method);
    let n = DECOMPRESS_LOGGED.load(Ordering::Relaxed);
    if n < 400 {
        // 只留在内存里，由 IPC 的 HttpBody / SingleModeState 取走；不写盘。
        stash_body(ret);
        let (in_len, in_head, _) = describe(data);
        let (out_len, _, out_ascii) = describe(ret);
        info!(
            "[resp-probe] DecompressResponse in={}B in_head={} out={}B body={:?}",
            in_len, in_head, out_len, out_ascii
        );
        DECOMPRESS_LOGGED.fetch_add(1, Ordering::Relaxed);
    }
    ret
}

fn hook_decompress_response() {
    let candidates = [c"umamusume.dll", c"umamusume"];
    let mut image = std::ptr::null();
    for name in candidates {
        if let Ok(img) = get_assembly_image(name) {
            image = img;
            break;
        }
    }
    if image.is_null() {
        warn!("[resp-probe] umamusume 程序集未找到");
        return;
    }
    let Ok(class) = get_class(image, c"Gallop", c"HttpHelper") else {
        warn!("[resp-probe] Gallop.HttpHelper 未找到");
        return;
    };
    let addr = get_method_addr(class, c"DecompressResponse", 1);
    if addr == 0 {
        warn!("[resp-probe] HttpHelper.DecompressResponse 地址为空");
        return;
    }
    match crate::core::Hachimi::instance()
        .interceptor
        .hook(addr, decompress_response as *const () as usize)
    {
        Ok(trampoline) => {
            DECOMPRESS_ADDR.store(trampoline, Ordering::Release);
            info!("[resp-probe] hooked HttpHelper.DecompressResponse @ {:#x}", addr);
        }
        Err(e) => error!("[resp-probe] DecompressResponse hook 失败: {}", e),
    }
}

fn hook_download_handler() {
    let candidates = [
        c"UnityEngine.UnityWebRequestModule",
        c"UnityEngine.UnityWebRequestModule.dll",
    ];
    let mut image = std::ptr::null();
    for name in candidates {
        if let Ok(img) = get_assembly_image(name) {
            image = img;
            break;
        }
    }
    if image.is_null() {
        warn!("[resp-probe] UnityWebRequestModule 程序集未找到");
        return;
    }
    let Ok(class) = get_class(image, c"UnityEngine.Networking", c"DownloadHandlerBuffer") else {
        warn!("[resp-probe] DownloadHandlerBuffer 未找到");
        return;
    };
    let get_data = get_method_addr(class, c"GetData", 0);
    if get_data == 0 {
        warn!("[resp-probe] DownloadHandlerBuffer.GetData 地址为空");
        return;
    }
    match crate::core::Hachimi::instance()
        .interceptor
        .hook(get_data, download_handler_get_data as *const () as usize)
    {
        Ok(trampoline) => {
            DH_GET_DATA_ADDR.store(trampoline, Ordering::Release);
            info!("[resp-probe] hooked DownloadHandlerBuffer.GetData @ {:#x}", get_data);
        }
        Err(e) => error!("[resp-probe] DownloadHandler hook 失败: {}", e),
    }
}

extern "C" fn get_bytes(this: *mut Il2CppObject) -> *mut Il2CppArray {
    let addr = GET_BYTES_ADDR.load(Ordering::Acquire);
    if addr == 0 {
        return std::ptr::null_mut();
    }
    let original: BytesFn = unsafe { std::mem::transmute(addr) };
    let ret = original(this);
    report(this, ret);
    ret
}

pub fn init() {
    let candidates = [c"Cute.Http.dll", c"Cute.Http", c"Cute.Http.Assembly.dll"];
    let mut image = std::ptr::null();
    for name in candidates {
        if let Ok(img) = get_assembly_image(name) {
            image = img;
            break;
        }
    }
    if image.is_null() {
        warn!("[resp-probe] Cute.Http 程序集未找到");
        return;
    }
    let Ok(class) = get_class(image, c"Cute.Http", c"WWWRequest") else {
        warn!("[resp-probe] Cute.Http.WWWRequest 未找到");
        return;
    };
    let is_done = get_method_addr(class, c"get_isDone", 0);
    let bytes = get_method_addr(class, c"get_bytes", 0);
    let error = get_method_addr(class, c"get_error", 0);
    let code = get_method_addr(class, c"get_responseCode", 0);
    if is_done == 0 || bytes == 0 {
        warn!(
            "[resp-probe] 地址缺失 isDone={:#x} bytes={:#x}",
            is_done, bytes
        );
        return;
    }
    unsafe {
        CLASS.store(class as usize, Ordering::Release);
        GET_IS_DONE_ADDR.store(is_done, Ordering::Release);
        GET_BYTES_ADDR.store(bytes, Ordering::Release);
        if error != 0 {
            GET_ERROR_ADDR.store(error, Ordering::Release);
        }
        if code != 0 {
            GET_CODE_ADDR.store(code, Ordering::Release);
        }
    }

    match crate::core::Hachimi::instance()
        .interceptor
        .hook(bytes, get_bytes as *const () as usize)
    {
        Ok(trampoline) => {
            GET_BYTES_ADDR.store(trampoline, Ordering::Release);
            info!(
                "[resp-probe] hooked WWWRequest.get_bytes @ {:#x}（isDone @ {:#x}）",
                bytes, is_done
            );
        }
        Err(e) => error!("[resp-probe] hook 安装失败: {}", e),
    }
    hook_download_handler();
    hook_decompress_response();
}

/// 在内存缓冲里从新到旧找含指定键的响应，返回解析后的 MessagePack 根节点。
pub fn find_response_with(key: &str) -> Option<(usize, crate::il2cpp::hook::umamusume::MpDecode::Mp)> {
    use crate::il2cpp::hook::umamusume::MpDecode;
    let bodies: Vec<Vec<u8>> = {
        let queue = BODIES.lock().unwrap_or_else(|e| e.into_inner());
        queue.iter().cloned().collect()
    };
    for (idx, body) in bodies.iter().enumerate().rev() {
        if !body.windows(key.len()).any(|w| w == key.as_bytes()) {
            continue;
        }
        let (decoded, pos) = MpDecode::decode_with_pos(body);
        match decoded {
            Some(root) => return Some((idx, root)),
            None => {
                let marker = body.get(pos).copied().unwrap_or(0);
                warn!(
                    "[resp-probe] msgpack 解码失败 idx={} len={} pos={} marker=0x{:02x}",
                    idx,
                    body.len(),
                    pos,
                    marker
                );
            }
        }
    }
    None
}

/// 育成状态快照：从最近的响应里解出 chara_info。
/// 注意 chara_info 有两处来源：
///   - `data.single_mode_load_common.chara_info`（进入育成时的全量）
///   - `data.chara_info`（每回合训练/事件后的增量响应）
/// 必须取**最新**的一条，否则会读到旧角色的数据。
pub fn single_mode_state() -> Option<crate::il2cpp::hook::umamusume::MpDecode::Mp> {
    let (_, root) = find_response_with("chara_info")?;
    Some(root)
}
