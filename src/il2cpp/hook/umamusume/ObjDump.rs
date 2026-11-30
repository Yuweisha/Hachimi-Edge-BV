//! 对象/类结构探测：给逆向用，列出类型字段（可选读出实例值）。
//! 只读，不改任何状态。

use std::ffi::CStr;

use crate::il2cpp::{
    api::{
        il2cpp_class_get_fields, il2cpp_class_get_name, il2cpp_class_get_parent,
        il2cpp_field_get_flags, il2cpp_field_get_name, il2cpp_field_get_offset,
        il2cpp_field_get_type, il2cpp_type_get_name,
    },
    hook::UnityEngine_CoreModule::{Object, Transform, Component},
    ext::Il2CppStringExt,
    symbols::{get_class, Array},
    types::*,
};

#[derive(Clone, Debug)]
pub struct FieldDump {
    pub name: String,
    pub offset: usize,
    pub type_name: String,
    pub value: String,
}

pub fn class_name_of(klass: *mut Il2CppClass) -> String {
    if klass.is_null() { String::new() } else { cstr(unsafe { il2cpp_class_get_name(klass) }) }
}

fn cstr(ptr: *const std::os::raw::c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr).to_string_lossy().to_string() }
}

fn type_name_of(ty: *const Il2CppType) -> String {
    if ty.is_null() {
        return String::new();
    }
    // 不释放：il2cpp_type_get_name 走 il2cpp 自己的分配器，用 libc free 会崩；
    // 这里只在诊断路径上调用，泄漏可忽略。
    unsafe {
        let ptr = il2cpp_type_get_name(ty);
        if ptr.is_null() {
            String::new()
        } else {
            CStr::from_ptr(ptr).to_string_lossy().to_string()
        }
    }
}

fn read_value(object: *mut Il2CppObject, offset: usize, type_name: &str) -> String {
    if object.is_null() || offset == 0 {
        return String::new();
    }
    unsafe {
        let base = (object as *const u8).add(offset);
        match type_name {
            "System.Int32" | "System.UInt32" => {
                format!("{}", *(base as *const i32))
            }
            "System.Int64" | "System.UInt64" => {
                format!("{}", *(base as *const i64))
            }
            "System.Int16" => format!("{}", *(base as *const i16)),
            "System.Byte" | "System.SByte" => format!("{}", *base),
            "System.Single" => format!("{}", *(base as *const f32)),
            "System.Double" => format!("{}", *(base as *const f64)),
            "System.Boolean" => format!("{}", *base != 0),
            _ => {
                // 值类型 struct 与引用类型在这里无法安全区分：只打印原始 8 字节，
                // 绝不对它做 il2cpp_object_get_class（那样会崩，实测导致游戏进程退出）。
                let raw = *(base as *const usize);
                if raw == 0 {
                    "null".to_string()
                } else if type_name == "System.String" {
                    let raw_str = &*(raw as *mut Il2CppString);
                    raw_str.as_utf16str().to_string()
                } else {
                    format!("0x{raw:x}")
                }
            }
        }
    }
}

/// 列出类的全部字段；object 非空时顺带读值。
pub fn dump_fields(class: *mut Il2CppClass, object: *mut Il2CppObject) -> Vec<FieldDump> {
    dump_fields_ex(class, object, true)
}

/// read_values=false 时只列结构（名字/偏移/类型），不读内存 —— 对未知结构更安全。
pub fn dump_fields_ex(
    class: *mut Il2CppClass,
    object: *mut Il2CppObject,
    read_values: bool,
) -> Vec<FieldDump> {
    let mut out = Vec::new();
    if class.is_null() {
        return out;
    }
    let mut iter: *mut std::ffi::c_void = std::ptr::null_mut();
    loop {
        let field = unsafe { il2cpp_class_get_fields(class, &mut iter) };
        if field.is_null() {
            break;
        }
        let name = cstr(unsafe { il2cpp_field_get_name(field) });
        let offset = unsafe { il2cpp_field_get_offset(field) };
        let ty = unsafe { il2cpp_field_get_type(field) };
        let type_name = type_name_of(ty);
        let flags = unsafe { il2cpp_field_get_flags(field) };
        let is_static = (flags & 0x0010) != 0;
        let value = if is_static {
            "<static>".to_string()
        } else if !read_values || object.is_null() {
            String::new()
        } else {
            read_value(object, offset, &type_name)
        };
        out.push(FieldDump {
            name,
            offset,
            type_name,
            value,
        });
    }
    out
}

pub fn class_by_name(image: *const Il2CppImage, namespace: &str, name: &str) -> *mut Il2CppClass {
    let ns = std::ffi::CString::new(namespace).unwrap_or_default();
    let nm = std::ffi::CString::new(name).unwrap_or_default();
    match get_class(image, ns.as_c_str(), nm.as_c_str()) {
        Ok(class) => class,
        Err(_) => std::ptr::null_mut(),
    }
}

/// 在场景里找该类型（含派生）的第一个实例；找不到返回 null。
pub fn first_instance(class: *mut Il2CppClass) -> *mut Il2CppObject {
    if class.is_null() {
        return std::ptr::null_mut();
    }
    unsafe {
        let ty = crate::il2cpp::api::il2cpp_class_get_type(class);
        if ty.is_null() {
            return std::ptr::null_mut();
        }
        let ty_obj = crate::il2cpp::api::il2cpp_type_get_object(ty);
        if ty_obj.is_null() {
            return std::ptr::null_mut();
        }
        let arr: Array<*mut Il2CppObject> = Object::FindObjectsOfType(ty_obj, true);
        let items = arr.as_slice();
        items
            .iter()
            .copied()
            .find(|v| !v.is_null())
            .unwrap_or(std::ptr::null_mut())
    }
}

/// 场景里该类型的全部实例。
pub fn all_instances(class: *mut Il2CppClass) -> Vec<*mut Il2CppObject> {
    if class.is_null() {
        return Vec::new();
    }
    unsafe {
        let ty = crate::il2cpp::api::il2cpp_class_get_type(class);
        if ty.is_null() {
            return Vec::new();
        }
        let ty_obj = crate::il2cpp::api::il2cpp_type_get_object(ty);
        if ty_obj.is_null() {
            return Vec::new();
        }
        let arr: Array<*mut Il2CppObject> = Object::FindObjectsOfType(ty_obj, true);
        arr.as_slice().to_vec()
    }
}

/// 尝试从按钮对象向上找指定类型的组件（用于拿到 item / viewModel）。
pub fn component_upwards(object: *mut Il2CppObject, class: *mut Il2CppClass) -> *mut Il2CppObject {
    if object.is_null() || class.is_null() {
        return std::ptr::null_mut();
    }
    let ty = unsafe { crate::il2cpp::api::il2cpp_class_get_type(class) };
    if ty.is_null() {
        return std::ptr::null_mut();
    }
    let ty_obj = unsafe { crate::il2cpp::api::il2cpp_type_get_object(ty) };
    if ty_obj.is_null() {
        return std::ptr::null_mut();
    }
    let mut tf = Component::get_transform(object);
    let mut depth = 0;
    while !tf.is_null() && depth < 8 {
        let go = Component::get_gameObject(tf);
        if !go.is_null() {
            let comp = crate::il2cpp::hook::UnityEngine_CoreModule::GameObject::GetComponent(go, ty_obj);
            if !comp.is_null() {
                return comp;
            }
        }
        tf = Transform::get_parent(tf);
        depth += 1;
    }
    std::ptr::null_mut()
}

pub fn parent_class_name(class: *mut Il2CppClass) -> String {
    if class.is_null() {
        return String::new();
    }
    let parent = unsafe { il2cpp_class_get_parent(class) };
    if parent.is_null() {
        String::new()
    } else {
        cstr(unsafe { il2cpp_class_get_name(parent) })
    }
}

pub fn read_ptr(object: *mut Il2CppObject, offset: usize) -> *mut Il2CppObject {
    if object.is_null() {
        return std::ptr::null_mut();
    }
    unsafe { *((object as *const u8).add(offset) as *const usize) as *mut Il2CppObject }
}

pub fn read_i32(object: *mut Il2CppObject, offset: usize) -> i32 {
    if object.is_null() {
        return 0;
    }
    unsafe { *((object as *const u8).add(offset) as *const i32) }
}

fn find_method_upwards(
    object: *mut Il2CppObject,
    name: *const std::os::raw::c_char,
    argc: i32,
) -> *const MethodInfo {
    if object.is_null() {
        return std::ptr::null();
    }
    unsafe {
        let mut klass = crate::il2cpp::api::il2cpp_object_get_class(object);
        let mut depth = 0;
        while !klass.is_null() && depth < 12 {
            let m = crate::il2cpp::api::il2cpp_class_get_method_from_name(klass, name, argc);
            if !m.is_null() {
                return m;
            }
            klass = crate::il2cpp::api::il2cpp_class_get_parent(klass);
            depth += 1;
        }
    }
    std::ptr::null()
}

/// 每个训练项的 TurnInfo（游戏已算好的加值载体）。
/// 返回 (TrainingCommandId, item 地址, TurnInfo 是否为空, TurnInfo 类名, 字段)
pub struct TrainingItem {
    pub command_id: i32,
    pub address: usize,
    pub has_info: bool,
    pub info_class: String,
    pub param_type: String,
    pub failure_rate: i32,
    pub value_class: String,
    pub value_fields: Vec<FieldDump>,
    pub param_entries: Vec<ParamValue>,
    /// 参与该训练的支援卡角色（TrainingHorseList）数量
    pub horse_count: usize,
    /// 其中带 hint(IsTips) 的数量
    pub tips_count: usize,
    /// 其中 IsSoulExplode / IsSpSoulExplode（友情/彩圈）的数量
    pub soul_count: usize,
    pub fields: Vec<FieldDump>,
}

pub struct ParamValue {
    pub parameter_type: i32,
    pub class: String,
    pub address: usize,
    pub value: i32,
    pub value_decrypted: bool,
    pub bonus: i32,
    pub bonus_decrypted: bool,
}

pub fn training_params(image: *const Il2CppImage) -> Vec<TrainingItem> {
    use crate::il2cpp::symbols::IList;
    let mut out = Vec::new();
    let footer_class = class_by_name(image, "Gallop", "AbstractPartsSingleModeMainViewTrainingFooter");
    if footer_class.is_null() {
        return out;
    }
    let footers = all_instances(footer_class);
    let Some(footer) = footers.into_iter().find(|f| !f.is_null()) else {
        return out;
    };
    let list_ptr = read_ptr(footer, 0x48);
    let Some(list) = IList::<*mut Il2CppObject>::new(list_ptr) else {
        return out;
    };
    let count = list.count();
    for i in 0..count {
        let Some(item) = list.get(i) else { continue };
        if item.is_null() {
            continue;
        }
        let vm = read_ptr(item, 0x30);
        let command_id = read_i32(vm, 0x10);

        let mut fields = Vec::new();
        let mut has_info = false;
        let mut info_class = String::new();
        let mut param_type = String::new();
        let mut last_error = String::new();
        let mut failure_rate: i32 = -1;
        let mut value_class = String::new();
        let mut value_fields = Vec::new();
        let mut param_entries: Vec<ParamValue> = Vec::new();
        let mut horse_count: usize = 0;
        let mut tips_count: usize = 0;
        let mut soul_count: usize = 0;

        // GetTurnInfo 定义在 item._playerBase（SingleModeMainViewTrainingFooterItemA2UBase）上
        let player = read_ptr(item, 0x38);
        let target = if player.is_null() { item } else { player };
        let method = find_method_upwards(target, c"GetTurnInfo".as_ptr(), 1);
        if !method.is_null() {
            let param_ty = unsafe { crate::il2cpp::api::il2cpp_method_get_param(method, 0) };
            param_type = type_name_of(param_ty);
            // 反编译证据：方法体内部用 object_new+写 0x10 自行装箱，说明参数是值类型枚举
            // （il2cpp 反编译把值类型参数显示成 object）。这里按值传递。
            let mut arg: i32 = command_id;
            let mut args: [*mut std::ffi::c_void; 1] =
                [&mut arg as *mut i32 as *mut std::ffi::c_void];
            info!(
                "[trainprobe] id={} param={} target=0x{:x} method=0x{:x}",
                command_id, param_type, target as usize, method as usize
            );
            let mut exception: *mut Il2CppException = std::ptr::null_mut();
            let raw = unsafe {
                crate::il2cpp::api::il2cpp_runtime_invoke(
                    method,
                    target as *mut std::ffi::c_void,
                    args.as_mut_ptr(),
                    &mut exception,
                )
            };
            info!(
                "[trainprobe] id={} -> ret=0x{:x} exc={}",
                command_id, raw as usize, !exception.is_null()
            );
            if exception.is_null() && !raw.is_null() {
                has_info = true;
                unsafe {
                    let klass = crate::il2cpp::api::il2cpp_object_get_class(raw);
                    info_class = cstr(il2cpp_class_get_name(klass));
                    // TurnInfo 结构未知，先只列字段，避免对值类型的错误解引用导致崩溃
                    fields = dump_fields_ex(klass, raw, false);
                    // +0x58 TrainingFailureRate（普通 Int32）
                    failure_rate = *((raw as *const u8).add(0x58) as *const i32);
                    // 参与训练的支援卡（+0x60 TrainingHorseList）
                    let horses = *((raw as *const u8).add(0x60) as *const usize)
                        as *mut Il2CppObject;
                    if !horses.is_null() {
                        if let Some(list) = IList::<*mut Il2CppObject>::new(horses) {
                            let n = list.count();
                            horse_count = n as usize;
                            for i in 0..n {
                                let Some(h) = list.get(i) else { continue };
                                if h.is_null() {
                                    continue;
                                }
                                // ObscuredBool 布局：currentCryptoKey(byte @+0) + hiddenValue(int @+4)
                                // 解密：hidden ^ key
                                let obscured_bool = |base: usize| -> bool {
                                    unsafe {
                                        let key = *((h as *const u8).add(base) as *const u8) as i32;
                                        let hidden =
                                            *((h as *const u8).add(base + 4) as *const i32);
                                        (hidden ^ key) != 0
                                    }
                                };
                                // IsTips @0x38, IsSoulExplode @0x64, IsSpSoulExplode @0x70
                                if obscured_bool(0x38) {
                                    tips_count += 1;
                                }
                                if obscured_bool(0x64) || obscured_bool(0x70) {
                                    soul_count += 1;
                                }
                            }
                        }
                    }

                    // 主加值字典（+0x48）：用 get_Item(ParameterType) 取值，不依赖内部布局
                    let dic = *((raw as *const u8).add(0x48) as *const usize) as *mut Il2CppObject;
                    if !dic.is_null() {
                        let dclass = crate::il2cpp::api::il2cpp_object_get_class(dic);
                        let get_item =
                            crate::il2cpp::api::il2cpp_class_get_method_from_name(dclass, c"get_Item".as_ptr(), 1);
                        if !get_item.is_null() {
                            for pt in 1..=5i32 {
                                let mut key: i32 = pt;
                                let mut args: [*mut std::ffi::c_void; 1] =
                                    [&mut key as *mut i32 as *mut std::ffi::c_void];
                                let mut exc: *mut Il2CppException = std::ptr::null_mut();
                                let val = crate::il2cpp::api::il2cpp_runtime_invoke(
                                    get_item,
                                    dic as *mut std::ffi::c_void,
                                    args.as_mut_ptr(),
                                    &mut exc,
                                );
                                if exc.is_null() && !val.is_null() {
                                    let vk = crate::il2cpp::api::il2cpp_object_get_class(val);
                                    if !vk.is_null() {
                                        let vname = cstr(il2cpp_class_get_name(vk));
                                        if value_class.is_empty() {
                                            value_class = vname.clone();
                                            value_fields = dump_fields_ex(vk, val, false);
                                        }
                                        // ParamsIncDecInfo: +0x10 Value / +0x24 BonusValue（均为 ObscuredInt 内联）
                                        // ObscuredInt 布局: currentCryptoKey(+0) hiddenValue(+4)
                                        let read_obscured = |base: usize| -> (i32, bool) {
                                            unsafe {
                                                let key =
                                                    *((val as *const u8).add(base) as *const i32);
                                                let hidden = *((val as *const u8)
                                                    .add(base + 4)
                                                    as *const i32);
                                                if key == 0 {
                                                    (hidden, false)
                                                } else {
                                                    (hidden ^ key, true)
                                                }
                                            }
                                        };
                                        let (value, value_ok) = read_obscured(0x10);
                                        let (bonus, bonus_ok) = read_obscured(0x24);
                                        param_entries.push(ParamValue {
                                            parameter_type: pt,
                                            class: vname,
                                            address: val as usize,
                                            value,
                                            value_decrypted: value_ok,
                                            bonus,
                                            bonus_decrypted: bonus_ok,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                info_class = if exception.is_null() {
                    "info=null".to_string()
                } else {
                    "exception".to_string()
                };
            }
        } else {
            info_class = "method not found".to_string();
        }


        out.push(TrainingItem {
            command_id,
            address: item as usize,
            has_info,
            info_class,
            param_type,
            failure_rate,
            value_class,
            value_fields,
            param_entries,
            horse_count,
            tips_count,
            soul_count,
            fields,
        });
    }
    out
}

/// 直接调用实例方法（绕过 UnityEvent）。目前支持 0~1 个 int 参数。
pub fn call_method(
    class: *mut Il2CppClass,
    object: *mut Il2CppObject,
    method_name: &str,
    int_args: &[i32],
) -> Result<String, String> {
    if class.is_null() {
        return Err("class not found".to_owned());
    }
    let obj = if object.is_null() {
        first_instance(class)
    } else {
        object
    };
    if obj.is_null() {
        return Err("instance not found".to_owned());
    }
    let name = std::ffi::CString::new(method_name).map_err(|_| "bad name".to_owned())?;
    let argc = int_args.len() as i32;

    // 沿父类链找方法
    let mut klass = unsafe { crate::il2cpp::api::il2cpp_object_get_class(obj) };
    let mut method: *const MethodInfo = std::ptr::null();
    let mut depth = 0;
    while !klass.is_null() && depth < 12 {
        let m = crate::il2cpp::api::il2cpp_class_get_method_from_name(klass, name.as_ptr(), argc);
        if !m.is_null() {
            method = m;
            break;
        }
        klass = unsafe { crate::il2cpp::api::il2cpp_class_get_parent(klass) };
        depth += 1;
    }
    if method.is_null() {
        return Err(format!("method {method_name}/{argc} not found"));
    }

    let mut values: Vec<i32> = int_args.to_vec();
    let mut args: Vec<*mut std::ffi::c_void> = values
        .iter_mut()
        .map(|v| v as *mut i32 as *mut std::ffi::c_void)
        .collect();
    let mut exception: *mut Il2CppException = std::ptr::null_mut();
    let ret = unsafe {
        crate::il2cpp::api::il2cpp_runtime_invoke(
            method,
            obj as *mut std::ffi::c_void,
            if args.is_empty() { std::ptr::null_mut() } else { args.as_mut_ptr() },
            &mut exception,
        )
    };
    if !exception.is_null() {
        return Err("exception".to_owned());
    }
    Ok(format!("ret=0x{:x}", ret as usize))
}

/// 直接调用委托（Action<T> 等）的 Invoke。
/// delegate 对象的实际类型就是 Action`1 的实例，Invoke(T) 是它的方法。
/// 把 i32 装箱成 System.Object，然后调用 `class.method(object)`。
/// 训练 footer 的 OnClickTrainingFooterItem / OnDownTrainingFooterItem 参数都是 boxed Int32。
pub fn call_method_boxed_int(
    target: *mut Il2CppObject,
    method_name: &str,
    value: i32,
) -> Result<String, String> {
    if target.is_null() {
        return Err("target is null".to_owned());
    }
    let mscorlib = crate::il2cpp::symbols::get_assembly_image(c"mscorlib")
        .map_err(|_| "mscorlib unavailable".to_owned())?;
    let int32_class = crate::il2cpp::symbols::get_class(mscorlib, c"System", c"Int32")
        .map_err(|_| "System.Int32 not found".to_owned())?;

    let mut raw = value;
    let boxed = unsafe {
        crate::il2cpp::api::il2cpp_value_box(int32_class, &mut raw as *mut i32 as *mut std::ffi::c_void)
    };
    if boxed.is_null() {
        return Err("value_box failed".to_owned());
    }

    let name = std::ffi::CString::new(method_name).map_err(|_| "bad name".to_owned())?;

    // 沿父类链找 1 参方法
    let mut klass = unsafe { crate::il2cpp::api::il2cpp_object_get_class(target) };
    let mut method: *const MethodInfo = std::ptr::null();
    let mut depth = 0;
    while !klass.is_null() && depth < 12 {
        let m = crate::il2cpp::api::il2cpp_class_get_method_from_name(klass, name.as_ptr(), 1);
        if !m.is_null() {
            method = m;
            break;
        }
        klass = unsafe { crate::il2cpp::api::il2cpp_class_get_parent(klass) };
        depth += 1;
    }
    if method.is_null() {
        return Err(format!("method {method_name}/1 not found"));
    }

    let mut arg = boxed as *mut std::ffi::c_void;
    let mut args: Vec<*mut std::ffi::c_void> = vec![&mut arg as *mut _ as *mut std::ffi::c_void];
    let mut exception: *mut Il2CppException = std::ptr::null_mut();
    let ret = unsafe {
        crate::il2cpp::api::il2cpp_runtime_invoke(
            method,
            target as *mut std::ffi::c_void,
            args.as_mut_ptr(),
            &mut exception,
        )
    };
    if !exception.is_null() {
        return Err("method threw exception".to_owned());
    }
    Ok(format!("ret=0x{:x}", ret as usize))
}

/// 计算某个 footer 实例的 commandId 对应的训练项数量/选中态，
/// 并按 phase 触发对应函数：
///  - select: OnDownTrainingFooterItem(commandId) → SelectTrainingFooterItem + 置 IsApprovalDecide
///  - decide: OnClickTrainingFooterItem(commandId) → OnDecideTrainingFooterItem
///  - force_decide: 先 WriteInt(footer+0x50, 1) 再 OnClickTrainingFooterItem(commandId)
pub fn click_training(footer: *mut Il2CppObject, command_id: i32, phase: &str) -> Result<String, String> {
    if footer.is_null() {
        return Err("training footer not found".to_owned());
    }
    match phase {
        "select" => call_method_boxed_int(footer, "OnDownTrainingFooterItem", command_id),
        "enter" => call_method_boxed_int(footer, "OnEnterTrainingFooterItem", command_id),
        "decide" => call_method_boxed_int(footer, "OnClickTrainingFooterItem", command_id),
        "force_decide" => {
            let p = footer as *mut u8;
            unsafe { *(p.add(0x50) as *mut u8) = 1 };
            call_method_boxed_int(footer, "OnClickTrainingFooterItem", command_id)
        }
        other => Err(format!("unknown phase: {other}")),
    }
}

pub fn invoke_delegate(address: usize, int_args: &[i32]) -> Result<String, String> {
    if address == 0 {
        return Err("bad address".to_owned());
    }
    let del = address as *mut Il2CppObject;
    let klass = unsafe { crate::il2cpp::api::il2cpp_object_get_class(del) };
    if klass.is_null() {
        return Err("bad delegate".to_owned());
    }
    let invoke = crate::il2cpp::api::il2cpp_class_get_method_from_name(
        klass,
        c"Invoke".as_ptr(),
        int_args.len() as i32,
    );
    if invoke.is_null() {
        return Err(format!("Invoke/{} not found", int_args.len()));
    }
    let mut values: Vec<i32> = int_args.to_vec();
    let mut args: Vec<*mut std::ffi::c_void> = values
        .iter_mut()
        .map(|v| v as *mut i32 as *mut std::ffi::c_void)
        .collect();
    let mut exception: *mut Il2CppException = std::ptr::null_mut();
    let ret = unsafe {
        crate::il2cpp::api::il2cpp_runtime_invoke(
            invoke,
            del as *mut std::ffi::c_void,
            if args.is_empty() { std::ptr::null_mut() } else { args.as_mut_ptr() },
            &mut exception,
        )
    };
    if !exception.is_null() {
        return Err("delegate exception".to_owned());
    }
    Ok(format!("ret=0x{:x}", ret as usize))
}

/// 直接调用委托的底层函数指针（绕过 IL2CPP 的 Invoke 包装）。
/// IL2CPP Delegate 布局：+0x10 method_ptr, +0x18 invoke_impl, +0x20 m_target, +0x28 method
pub fn call_delegate_raw(address: usize, arg: i32) -> Result<String, String> {
    if address == 0 {
        return Err("bad address".to_owned());
    }
    unsafe {
        let del = address as *const u8;
        let method_ptr = *(del.add(0x10) as *const usize);
        let target = *(del.add(0x20) as *const usize);
        if method_ptr == 0 {
            return Err("method_ptr is null".to_owned());
        }
        // x64: rcx = target, edx = arg
        let f: extern "C" fn(*mut std::ffi::c_void, i32) =
            std::mem::transmute(method_ptr);
        f(target as *mut std::ffi::c_void, arg);
        Ok(format!(
            "called method_ptr=0x{method_ptr:x} target=0x{target:x} arg={arg}"
        ))
    }
}
