use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::{
    core::{hachimi::GlobalCharReplaceConfig, Hachimi},
    il2cpp::symbols::Thread,
    il2cpp::{
        ext::{Il2CppStringExt, StringExt},
        sql,
        symbols::{get_class, get_field_from_name, get_field_value, get_method_addr, set_field_value},
        types::*,
    },
};

#[repr(i32)]
#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum UmaControllerType {
    Default = 0x0,
    Race = 0x1,
    Training = 0x2,
    EventTimeline = 0x3,
    Live = 0x4,
    LiveTheater = 0x5,
    HomeStand = 0x6,
    HomeTalk = 0x7,
    HomeWalk = 0x8,
    CutIn = 0x9,
    TrainingTop = 0xa,
    SingleRace = 0xb,
    Simple = 0xc,
    Mini = 0xd,
    Paddock = 0xe,
    Champions = 0xf,
    Orig = 0x1919810,
}

fn is_replacable(controller_type: i32) -> bool {
    if controller_type == UmaControllerType::Orig as i32 {
        return false;
    }
    !matches!(controller_type, 0x0 | 0x7 | 0x8 | 0xd)
}

fn orig_allowed(allow_orig: bool, controller_type: i32) -> bool {
    allow_orig || controller_type != UmaControllerType::Orig as i32
}

pub fn find_replacement(char_replace: &GlobalCharReplaceConfig, chara_id: i32, mini: bool) -> Option<(i32, i32)> {
    char_replace.data.iter()
        .find(|e| e.orig_char_id == chara_id && (!mini || e.replace_mini))
        .map(|e| (e.new_char_id, e.new_cloth_id))
}

const MINI_FALLBACK_DRESS_ID: i32 = 2;

fn dress_belongs_to(dress_id: i32, chara_id: i32) -> bool {
    match sql::get_dress_chara_id(dress_id) {
        0 => true,
        owner => owner == chara_id
    }
}

fn align_dress_with_chara(dress_id: &mut i32, chara_id: i32) {
    if *dress_id < 100000 {
        return;
    }

    if dress_belongs_to(*dress_id, chara_id) {
        return;
    }
    let fallback = chara_id * 100 + 1;
    if sql::get_dress_info(fallback).is_some() {
        warn!(
            "dressId {} does not belong to chara {}! Replace to {}.",
            *dress_id, chara_id, fallback
        );
        *dress_id = fallback;
    } else {
        warn!(
            "dressId {} does not belong to chara {} and {} is missing!",
            *dress_id, chara_id, fallback
        );
    }
}

const SHARED_UNIVERSAL_DRESSES: &[i32] = &[3, 9];

fn is_universal_dress(dress_id: i32) -> bool {
    if sql::is_general_purpose_dress(dress_id) {
        return true;
    }
    if SHARED_UNIVERSAL_DRESSES.contains(&dress_id) {
        return true;
    }
    // ★ 不属于任何角色的服装都是通用的。运动服（body_type 3/20/2 那几档，例如
    //   dress 6、58）在 master 里 `general_purpose` 是 0，只有 `chara_id` 为 0；
    //   旧判定只认 general_purpose，于是 Live 里运动服被当成「专属服装」，
    //   进了「目标角色里找同 head_sub」的分支，找不到就回退决胜服 ——
    //   这就是 Live 换装错乱的根因。查不到 id 时 get_dress_chara_id 返回 0，
    //   同样按通用处理（不认识的服装保持原样，不擅自改写）。
    sql::get_dress_chara_id(dress_id) == 0
}

pub fn auto_pick_dress(orig_dress_id: i32, target_chara_id: i32, preferred_dress_id: i32) -> i32 {
    let base = target_chara_id * 100;

    if orig_dress_id < 100000 {
        if is_universal_dress(orig_dress_id) {
            return orig_dress_id;
        }
        let fallback = base + 1;
        if sql::get_dress_info(fallback).is_some() {
            return fallback;
        }
        return orig_dress_id;
    }

    let want_head_sub = sql::get_head_id_from_dress_id(orig_dress_id);

    if want_head_sub == 0 && sql::get_dress_chara_id(preferred_dress_id) == target_chara_id {
        return preferred_dress_id;
    }

    if let Some(d) = (base..base + 100).find(|d| {
        sql::get_dress_chara_id(*d) == target_chara_id
            && sql::get_head_id_from_dress_id(*d) == want_head_sub
    }) {
        return d;
    }

    let fallback = base + 1;
    if sql::get_dress_info(fallback).is_some() {
        return fallback;
    }

    orig_dress_id
}

pub fn auto_pick_dress_for_track(
    orig_dress_id: i32,
    target_chara_id: i32,
    preferred_dress_id: i32,
) -> i32 {
    let base = target_chara_id * 100;
    if orig_dress_id < 100000 {
        if is_universal_dress(orig_dress_id) {
            return orig_dress_id;
        }
        let fallback = base + 1;
        if sql::get_dress_info(fallback).is_some() {
            return fallback;
        }
        return orig_dress_id;
    }

    let want_head_sub = sql::get_head_id_from_dress_id(orig_dress_id);
    if want_head_sub == 0 && sql::get_dress_chara_id(preferred_dress_id) == target_chara_id {
        return preferred_dress_id;
    }
    if let Some(d) = (base..base + 100).find(|d| {
        sql::get_dress_chara_id(*d) == target_chara_id
            && sql::get_head_id_from_dress_id(*d) == want_head_sub
    }) {
        return d;
    }
    let fallback = base + 1;
    if sql::get_dress_info(fallback).is_some() {
        return fallback;
    }
    orig_dress_id
}

static CHARA_PRELOAD_SCHEDULED: AtomicBool = AtomicBool::new(false);

fn chara_table_ready() -> bool {
    if sql::is_chara_data_ready() {
        return true;
    }

    if !CHARA_PRELOAD_SCHEDULED.swap(true, Ordering::AcqRel) {
        Thread::main_thread().schedule(|| {
            if !sql::preload_chara_data() {
                debug!("[replace] master.mdb 还没就绪，角色表稍后再加载");
            }
            CHARA_PRELOAD_SCHEDULED.store(false, Ordering::Release);
        });
    }

    false
}

static DRESS_PRELOAD_SCHEDULED: AtomicBool = AtomicBool::new(false);

fn dress_table_ready() -> bool {
    if sql::is_dress_info_ready() {
        return true;
    }

    if !DRESS_PRELOAD_SCHEDULED.swap(true, Ordering::AcqRel) {
        Thread::main_thread().schedule(|| {
            if !sql::preload_dress_info() {
                debug!("[replace] master.mdb 还没就绪，服装表稍后再加载");
            }
            DRESS_PRELOAD_SCHEDULED.store(false, Ordering::Release);
        });
    }

    false
}

/// 把目标角色的体型参数写进 CharacterBuildInfo。
///
/// 不同角色的 height/bust/skin/socks 不同，只换 chara_id 会让模型用原角色的比例。
fn sync_body_shape(this: *mut Il2CppObject, chara_id: i32) {
    let Some((height, bust, skin, socks, _scale, _shape)) = sql::get_chara_body_shape(chara_id) else {
        return;
    };
    unsafe {
        if !HEIGHT_TYPE_FIELD.is_null() {
            set_field_value(this, HEIGHT_TYPE_FIELD, &height);
        }
        if !BODY_SIZE_FIELD.is_null() {
            set_field_value(this, BODY_SIZE_FIELD, &height);   // bodySize 与 heightType 同源
        }
        if !BUST_TYPE_FIELD.is_null() {
            set_field_value(this, BUST_TYPE_FIELD, &bust);
        }
        if !SKIN_TYPE_FIELD.is_null() {
            set_field_value(this, SKIN_TYPE_FIELD, &skin);
        }
        if !SOCKS_TYPE_FIELD.is_null() {
            set_field_value(this, SOCKS_TYPE_FIELD, &socks);
        }
    }
}


/// 模式2（只换模型）适用的场景。
///
/// 迷你角色（ctrl=13）走 `mchr/mbdy/mtail` 独立资源，目标角色通常没有 →
/// 寻址失败会变成大白块，所以模式2 一律不碰它，仍交给模式1 的 mini 分支处理
/// （需要 per-entry 的 `replace_mini` + 目标服装 `have_mini`）。
fn mode2_allowed(ctrl: i32) -> bool {
    if ctrl == UmaControllerType::Mini as i32 {
        return false;
    }
    if !is_replacable(ctrl) {
        return false;
    }
    // 比赛 / 过场 / 特写：沿用模式1 的“不替换”规则
    !matches!(
        ctrl,
        x if x == UmaControllerType::Race as i32
            || x == UmaControllerType::EventTimeline as i32
            || x == UmaControllerType::CutIn as i32
    )
}

fn replace_char_controller(
    chara_id: &mut i32, dress_id: &mut i32, head_id: &mut i32,
    controller_type: i32, allow_orig: bool
) -> bool {
    let hachimi = Hachimi::instance();
    let config = hachimi.config.load();
    let char_replace = &config.replace_global_char;

    if !char_replace.enable {
        return false;
    }

    if !dress_table_ready() {
        return false;
    }

    // 服装一律允许替换（旧的 replace_universal 开关已收束掉，等价于恒 true）

    debug!(
        "[replace] 进入 ctrl={} chara={} dress={} head={}",
        controller_type, *chara_id, *dress_id, *head_id
    );

    if controller_type == UmaControllerType::Mini as i32 {
        if let Some((new_chara_id, new_dress_id)) = find_replacement(char_replace, *chara_id, true) {
            if sql::get_dress_have_mini(new_dress_id) {
                *chara_id = new_chara_id;
                *dress_id = new_dress_id;
                align_dress_with_chara(dress_id, new_chara_id);
                *head_id = sql::get_head_id_from_dress_id(*dress_id);
                return true;
            }
            warn!("dressId: {} does not have mini character!", new_dress_id);
            return false;
        }

        if !sql::get_dress_have_mini(*dress_id) {
            warn!("dressId: {} does not have mini character! Replace to {}.", *dress_id, MINI_FALLBACK_DRESS_ID);
            *dress_id = MINI_FALLBACK_DRESS_ID;
            return true;
        }
        return false;
    }

    if !is_replacable(controller_type) || !orig_allowed(allow_orig, controller_type) {
        return false;
    }

    if controller_type == UmaControllerType::EventTimeline as i32
        && crate::il2cpp::hook::umamusume::StoryTimelineData::SKIP_CUTSCENE_REPLACE.load(Ordering::Acquire)
    {
        return false;
    }

    // 过场 / 特写：默认不替换（旧的 replace_in_cutscene 开关已收束掉）
    if matches!(
        controller_type,
        x if x == UmaControllerType::EventTimeline as i32
            || x == UmaControllerType::CutIn as i32
    ) {
        return false;
    }

    // 比赛场景（ctrl=1）默认不替换：
    //   实测替换后画面出现彩色横条/色块，而且会持续污染后续场景，直到重开游戏才恢复。
    //   需要换比赛里的角色时把 config 的 replace_in_race 设为 true。
    // 比赛场景：固定不替换（旧的 replace_in_race 开关已收束掉）
    if controller_type == UmaControllerType::Race as i32 {
        return false;
    }

    if *chara_id == 9001 && controller_type == UmaControllerType::HomeStand as i32 {
        return false;
    }

    if let Some((new_chara_id, new_dress_id)) = find_replacement(char_replace, *chara_id, false) {
        // ★ mini 场景（ctrl=13）必须用「有 mini 模型」的服装。
        //   实测（hachimi.log）：dress 4/5/6 -> 904701，而 dress_data[904701].have_mini=0，
        //   mini 资源（3d/chara/mini/{mchr,mbdy,mtail}）加载不到 → 模型和图标全空白 → 软死。
        //   所以这里查目标服装的 have_mini，为 0 就跳过替换（保持原角色）。
        //   NPC（2000 段）和特殊角色（9000 段）在普通/Live 场景能正常替换，不能一刀切排除。
        if controller_type == UmaControllerType::Mini as i32
            && !sql::get_dress_have_mini(new_dress_id)
        {
            warn!(
                "[replace] mini 场景：目标服装 {}（角色 {}）没有 mini 模型，跳过替换",
                new_dress_id, new_chara_id
            );
            return false;
        }
        // 注：这里原来有个「dress_id < 1000 就当 mini 专用、非 mini 场景跳过」的判断，
        //     是错的。master.mdb 里 id < 1000 的 65 条 dress 全部 chara_id = 0，
        //     是通用服装（校服、Live 服等），不是 mini 专用。
        //     比如 dress_id=2 是通用校服（body_type=2 / use_live=1 / use_home=1），
        //     被这个判断挡掉后 _dressId 停留在 2，而资源层照样把 head 换成目标角色，
        //     骨架和资源对不上 → 剧情/Live 卡在装配阶段。
        if crate::il2cpp::hook::umamusume::SceneManager::is_race_scene_family()
            && (!chara_table_ready() || !sql::is_playable_chara(new_chara_id))
        {
            return false;
        }
        let orig = (*chara_id, *dress_id, *head_id);
        CURRENT_ORIG_DRESS.store(orig.1, Ordering::Release);
        *chara_id = new_chara_id;
        // 服装自适应统一走 `auto_pick_dress`：通用服装（运动服/泳衣/校服这类
        // chara_id=0 的）原样保留，游戏自己按新角色体型换算；角色专属服装才去
        // 目标角色里找同 head_sub 的同款。Live 与育成同一套规则。
        *dress_id = if char_replace.auto_dress {
            auto_pick_dress(orig.1, new_chara_id, new_dress_id)
        } else {
            new_dress_id
        };
        align_dress_with_chara(dress_id, new_chara_id);
        *head_id = sql::get_head_id_from_dress_id(*dress_id);
        // Live / LiveTheater：原服装与最终服装都是「通用服装 + 体型档」的大户，
        // 换装错乱（运动服 -> 决胜服）全靠这行定位，见 [live-dress]。
        if matches!(controller_type, 4 | 5) {
            info!(
                "[live-dress] ctrl={} chara {}->{} dress {}->{} auto={} pref={} orig_body_type={} orig_general={} new_general={}",
                controller_type,
                orig.0, *chara_id,
                orig.1, *dress_id,
                char_replace.auto_dress, new_dress_id,
                sql::get_body_type_from_dress_id(orig.1),
                sql::is_general_purpose_dress(orig.1),
                sql::is_general_purpose_dress(*dress_id)
            );
        }
        return true;
    }

    false
}

pub static CURRENT_CONTROLLER_TYPE: std::sync::atomic::AtomicI32 =
    std::sync::atomic::AtomicI32::new(-1);

/// 只套皮：原角色（0 = 未启用）
pub static SKIN_ORIG_CHARA: std::sync::atomic::AtomicI32 =
    std::sync::atomic::AtomicI32::new(0);
/// 只套皮：目标角色（0 = 未启用）
pub static SKIN_TARGET_CHARA: std::sync::atomic::AtomicI32 =
    std::sync::atomic::AtomicI32::new(0);


/// 替换前的原 dress_id，供 `keep_original_motion` 使用
pub static CURRENT_ORIG_DRESS: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

static mut CHARA_ID_FIELD: *mut FieldInfo = 0 as _;
static mut CARD_ID_FIELD: *mut FieldInfo = 0 as _;
static mut DRESS_ID_FIELD: *mut FieldInfo = 0 as _;
static mut CONTROLLER_TYPE_FIELD: *mut FieldInfo = 0 as _;
static mut HEAD_MODEL_SUB_ID_FIELD: *mut FieldInfo = 0 as _;
static mut MOTION_DRESS_ID_FIELD: *mut FieldInfo = 0 as _;
static mut USE_DRESS_DATA_HEAD_FIELD: *mut FieldInfo = 0 as _;
static mut BODY_MODEL_SUB_ID_FIELD: *mut FieldInfo = 0 as _;
static mut MOTION_BODY_MODEL_SUB_ID_FIELD: *mut FieldInfo = 0 as _;
// 体型参数（不同角色的身高档/胸围/肤色/袜子类型不同，不同步会导致模型比例错乱）
static mut HEIGHT_TYPE_FIELD: *mut FieldInfo = 0 as _;
static mut BODY_SIZE_FIELD: *mut FieldInfo = 0 as _;
static mut BUST_TYPE_FIELD: *mut FieldInfo = 0 as _;
static mut SKIN_TYPE_FIELD: *mut FieldInfo = 0 as _;
static mut SOCKS_TYPE_FIELD: *mut FieldInfo = 0 as _;
static mut CHARA_PATH_INFO_FIELD: *mut FieldInfo = 0 as _;
static mut CLOTH_PATH_INFO_FIELD: *mut FieldInfo = 0 as _;
/// 预解析的路径字段（在 init 阶段取，绝不能放进 Rebuild —— 会触发类懒初始化）
static mut CHARA_ARR_FIELDS: [*mut FieldInfo; 8] = [0 as _; 8];
static mut CLOTH_ARR_FIELDS: [*mut FieldInfo; 4] = [0 as _; 4];


/// il2cpp 实例方法在 native 侧签名是 `(this, args..., const MethodInfo* method)`。
/// 早期只声明 `(this)`，x1 里的 `MethodInfo*` 被本函数内部的日志/SQL 代码覆盖，
/// 转调原函数时拿到垃圾指针 → `Rebuild()` 内部 memcpy 越界（安卓实测
/// `CharacterBuildInfo_Rebuild+2320` 处 SIGSEGV，fault addr 0x792ffffff0）。
type CharacterBuildInfoRebuildFn = extern "C" fn(this: *mut Il2CppObject, method: *mut std::ffi::c_void);
extern "C" fn CharacterBuildInfo_Rebuild(this: *mut Il2CppObject, method: *mut std::ffi::c_void) {
    // 模式2（model_only）：id 保持 A，只把模型路径就地改成 B
    let mut skin2: Option<(i32, i32)> = None;
    unsafe {
        if !CHARA_ID_FIELD.is_null() {
            let mut chara_id: i32 = get_field_value(this, CHARA_ID_FIELD);
            let mut dress_id: i32 = get_field_value(this, DRESS_ID_FIELD);
            let controller_type: i32 = get_field_value(this, CONTROLLER_TYPE_FIELD);
            CURRENT_CONTROLLER_TYPE.store(controller_type, Ordering::Release);
            let mut head_model_sub_id: i32 = get_field_value(this, HEAD_MODEL_SUB_ID_FIELD);


            let model_only = Hachimi::instance()
                .config
                .load()
                .replace_global_char
                .model_only();
            let skin2_target = if model_only && mode2_allowed(controller_type) {
                mode2_target(chara_id)
            } else {
                None
            };
            let replaced = if skin2_target.is_some() {
                // 模式2：**id 照模式1 换**（资源清单必须与加载一致，否则无限加载），
                // 只把数据层查询（动作/语音/口型/互动）映射回原角色。
                skin2 = Some((chara_id, skin2_target.unwrap()));
                replace_char_controller(&mut chara_id, &mut dress_id, &mut head_model_sub_id, controller_type, false)
            } else {
                replace_char_controller(&mut chara_id, &mut dress_id, &mut head_model_sub_id, controller_type, false)
            };
            if replaced {
                if let Some((a, _)) = skin2 {
                    if let Ok(mut g) = RESTORE_TO.lock() {
                        g.get_or_insert_with(std::collections::HashMap::new)
                            .insert(this as usize, a);
                    }
                }
            }
            if replaced {
                set_field_value(this, CHARA_ID_FIELD, &chara_id);
                set_field_value(this, DRESS_ID_FIELD, &dress_id);
                set_field_value(this, HEAD_MODEL_SUB_ID_FIELD, &head_model_sub_id);
                // 游戏默认按 dress_data[dressId].head_sub_id 反推头部变体；dress 换掉之后
                // 那个值仍指向原服装的子类型（100230 -> 30），导致资源加载 chr{原角色}_30
                // 与替换后的骨架对不上。清 0 让游戏只用我们写好的 _headModelSubId。
                if !USE_DRESS_DATA_HEAD_FIELD.is_null() {
                    let no = 0i32;
                    set_field_value(this, USE_DRESS_DATA_HEAD_FIELD, &no);
                }

                // 动作 type 不做替换：剧情动作是按原角色制作的 clip，而 `chara_type` 是
                // 目标角色的动作族；两者一起换会出现「clip 是 A 的、rig/type 是 B 的」，
                // 表现为动作错位。动作要么整套跟原角色（现状），要么整套跟目标角色
                // （目标缺专属 clip 时只能回退，见 MotionReplace / StoryMotionPath）。
                // 体型参数同步：不同角色的 height/bust/skin/socks 不同，
                // 只换 chara_id 会让模型用原角色的比例，看起来「变了个样子」。
                sync_body_shape(this, chara_id);

                // 动作来源：默认跟随替换后的 dress（换成新角色动作）。
                // 打开 keep_original_motion 时保留原 dress —— 模型换新、动作沿用旧的。
                // 原 dress 值由 `replace_char_controller` 在改之前存进 CURRENT_ORIG_DRESS。
                let keep_motion = Hachimi::instance()
                    .config
                    .load()
                    .replace_global_char
                    .keep_original_motion;
                // 只套皮：动作也必须沿用原角色（motionDress 保持原值）
                let motion_dress = if keep_motion || model_only {
                    CURRENT_ORIG_DRESS.load(Ordering::Acquire)
                } else {
                    dress_id
                };
                set_field_value(this, MOTION_DRESS_ID_FIELD, &motion_dress);
                let card_id = sql::get_first_card_id(chara_id);
                let card_id = if card_id > 0 { card_id } else { -1 };
                set_field_value(this, CARD_ID_FIELD, &card_id);
            }
        }
    }

    get_orig_fn!(CharacterBuildInfo_Rebuild, CharacterBuildInfoRebuildFn)(this, method);

    if let Some((a, b)) = skin2 {
        debug!("[skin2] 模式2：id 已换成 {}（原 {}），数据层将映射回原角色", b, a);
    }

    // 只套皮：Rebuild 已把 `_charaBuildPathInfo` / `_clothBuildPathInfo` 按原角色填好。
    // 必须**在这里**换路径 —— `CreateModelLoaderResourceHash()` 要到 CreateModel 时才注册资源，
    // 注册后再换会导致加载的路径没被注册 → 永远等不到 → 无限加载。
    // 停用：在 Rebuild 回调里 `to_il2cpp_string` 会分配 il2cpp 对象、可能触发 GC，
    // 而此刻 Rebuild 正持有裸指针 → 直接崩溃。改路径字符串这条路整体放弃。
}

/// 把一个 Il2CppString 里的角色编号从 `o` 换成 `t`。

/// 按**字段名**替换路径对象里的字符串字段。不做任何内存扫描 ——
/// 之前按 8 字节步长盲扫 + 类型校验时，校验挡不住野指针，进主页直接崩。







type GetRaceDressIdFn = extern "C" fn(this: *mut Il2CppObject, is_apply_dress_change: bool, method: *mut std::ffi::c_void) -> i32;
extern "C" fn GetRaceDressId(this: *mut Il2CppObject, _is_apply_dress_change: bool, method: *mut std::ffi::c_void) -> i32 {
    let ret = get_orig_fn!(GetRaceDressId, GetRaceDressIdFn)(this, false, method);

    if ret > 100000 && ret <= 999999 {
        let chara_id = if ret / 10000 == 90 { ret % 10000 } else { ret / 100 };
        let mut new_chara_id = chara_id;
        let mut new_dress_id = ret;
        let mut new_head_id = 0;
        if replace_char_controller(&mut new_chara_id, &mut new_dress_id, &mut new_head_id, UmaControllerType::Orig as i32, true) {
            if dress_belongs_to(new_dress_id, chara_id) {
                return new_dress_id;
            }
            debug!(
                "[replace] GetRaceDressId: dress {} 不属于角色 {}，保留原值 {}",
                new_dress_id, chara_id, ret
            );
        }
    }

    ret
}


/// 模式2：从目标角色反查原角色
fn mode2_origin(target: i32) -> Option<i32> {
    let cfg = Hachimi::instance().config.load();
    let rc = &cfg.replace_global_char;
    if !rc.model_only() {
        return None;
    }
    rc.data
        .iter()
        .find(|e| e.new_char_id == target && e.orig_char_id > 0)
        .map(|e| e.orig_char_id)
}

/// 从配置里取 A -> B 的映射（仅模式2 生效）
fn mode2_target(orig: i32) -> Option<i32> {
    let cfg = Hachimi::instance().config.load();
    let rc = &cfg.replace_global_char;
    if !rc.model_only() {
        return None;
    }
    rc.data
        .iter()
        .find(|e| e.orig_char_id == orig && e.new_char_id > 0)
        .map(|e| e.new_char_id)
}

// ---- 模式2：建模后把 charaId 还原成原角色（数据层回到 A）----
static ORIG_CREATE_MODEL: AtomicUsize = AtomicUsize::new(0);
/// 确实被替换过的 buildInfo 指针 -> 建模完成后要还原的原角色
static RESTORE_TO: std::sync::Mutex<Option<std::collections::HashMap<usize, i32>>> =
    std::sync::Mutex::new(None);
type CreateModelFn = extern "C" fn(*mut Il2CppObject) -> *mut Il2CppObject;

extern "C" fn CreateModel_hook(char_info: *mut Il2CppObject) -> *mut Il2CppObject {
    let orig: CreateModelFn = unsafe { std::mem::transmute(ORIG_CREATE_MODEL.load(Ordering::Relaxed)) };
    let ret = orig(char_info);

    // 模式2：模型已按目标角色建好（资源与注册一致），把 id 还原成原角色，
    // 让后续 home/触摸/互动等按数据层查表的逻辑回到 A。
    unsafe {
        // 只还原「确实被替换过」的 buildInfo（Rebuild 里登记）。
        // 不能按 new_char_id 反查：真正的目标角色本体也会被误还原成原角色（污染其语音/动作）。
        let explicit = RESTORE_TO
            .lock()
            .ok()
            .and_then(|mut g| g.as_mut().and_then(|m| m.remove(&(char_info as usize))));
        if let Some(a) = explicit {
            if !CHARA_ID_FIELD.is_null() {
                let b: i32 = get_field_value(char_info, CHARA_ID_FIELD);
                set_field_value(char_info, CHARA_ID_FIELD, &a);
                static N: AtomicUsize = AtomicUsize::new(0);
                if N.fetch_add(1, Ordering::Relaxed) < 6 {
                    info!("[skin2] 建模完成，id 还原 {} -> {}（数据层走原角色）", b, a);
                }
            }
        }
    }
    ret
}
fn init_character_build_info(umamusume: *const Il2CppImage) {
    get_class_or_return!(umamusume, Gallop, CharacterBuildInfo);

    unsafe {
        CHARA_ID_FIELD = get_field_from_name(CharacterBuildInfo, c"_charaId");
        CARD_ID_FIELD = get_field_from_name(CharacterBuildInfo, c"_cardId");
        DRESS_ID_FIELD = get_field_from_name(CharacterBuildInfo, c"_dressId");
        CONTROLLER_TYPE_FIELD = get_field_from_name(CharacterBuildInfo, c"_controllerType");
        HEAD_MODEL_SUB_ID_FIELD = get_field_from_name(CharacterBuildInfo, c"_headModelSubId");
        MOTION_DRESS_ID_FIELD = get_field_from_name(CharacterBuildInfo, c"_motionDressId");
        USE_DRESS_DATA_HEAD_FIELD = get_field_from_name(CharacterBuildInfo, c"_isUseDressDataHeadModelSubId");
        BODY_MODEL_SUB_ID_FIELD = get_field_from_name(CharacterBuildInfo, c"_bodyModelSubId");
        MOTION_BODY_MODEL_SUB_ID_FIELD = get_field_from_name(CharacterBuildInfo, c"_motionBodyModelSubId");
        HEIGHT_TYPE_FIELD = get_field_from_name(CharacterBuildInfo, c"_heightType");
        BODY_SIZE_FIELD = get_field_from_name(CharacterBuildInfo, c"_bodySize");
        BUST_TYPE_FIELD = get_field_from_name(CharacterBuildInfo, c"_bustType");
        SKIN_TYPE_FIELD = get_field_from_name(CharacterBuildInfo, c"_skinType");
        SOCKS_TYPE_FIELD = get_field_from_name(CharacterBuildInfo, c"_socksType");
        CHARA_PATH_INFO_FIELD = get_field_from_name(CharacterBuildInfo, c"_charaBuildPathInfo");

        if let Ok(pi) = get_class(umamusume, c"Gallop", c"CharacterBuildPathInfo") {
            CHARA_ARR_FIELDS = [
                get_field_from_name(pi, c"HairTexturePathArray"),
                get_field_from_name(pi, c"FaceTexturePathArray"),
                get_field_from_name(pi, c"EyeTexturePathArray"),
                get_field_from_name(pi, c"MayuTexturePathArray"),
                get_field_from_name(pi, c"bodyTrackSuitSkinTexturePath"),
                get_field_from_name(pi, c"bodyTrackSuitFrameTexturePath"),
                get_field_from_name(pi, c"bodyTrackSuitZekkenTexturePath"),
                get_field_from_name(pi, c"bodyTexturePath"),
            ];
        }
        if let Ok(ci) = get_class(umamusume, c"Gallop", c"ClothBuildPathInfo") {
            CLOTH_ARR_FIELDS = [
                get_field_from_name(ci, c"headClothAssetPath"),
                get_field_from_name(ci, c"BustClothAssetPath"),
                get_field_from_name(ci, c"bodyClothAssetPath"),
                get_field_from_name(ci, c"tailClothAssetPath"),
            ];
        }
        CLOTH_PATH_INFO_FIELD = get_field_from_name(CharacterBuildInfo, c"_clothBuildPathInfo");
    }

    let CharacterBuildInfo_Rebuild_addr = get_method_addr(CharacterBuildInfo, c"Rebuild", 0);
    new_hook!(CharacterBuildInfo_Rebuild_addr, CharacterBuildInfo_Rebuild);

    if let Ok(ml) = get_class(umamusume, c"Gallop", c"ModelLoader") {
        let cm_addr = get_method_addr(ml, c"CreateModel", 1);
        if cm_addr != 0 {
            match Hachimi::instance().interceptor.hook(cm_addr, CreateModel_hook as *const () as usize) {
                Ok(t) => { ORIG_CREATE_MODEL.store(t, Ordering::SeqCst); debug!("[skin2] hooked ModelLoader.CreateModel @ {:#x}", cm_addr); }
                Err(e) => warn!("[cm] hook 失败: {}", e),
            }
        } else { warn!("[cm] CreateModel 地址为空"); }
    } else { warn!("[cm] ModelLoader 类未找到"); }




}

fn init_work_single_mode_chara_data(umamusume: *const Il2CppImage) {
    get_class_or_return!(umamusume, Gallop, WorkSingleModeCharaData);

    let GetRaceDressId_addr = get_method_addr(WorkSingleModeCharaData, c"GetRaceDressId", 1);
    new_hook!(GetRaceDressId_addr, GetRaceDressId);
}

pub fn init(umamusume: *const Il2CppImage) {
    init_character_build_info(umamusume);
    init_work_single_mode_chara_data(umamusume);
    if let Ok(pi) = get_class(umamusume, c"Gallop", c"CharacterBuildPathInfo") {
        unsafe {
        }
        info!("[skin] CharacterBuildPathInfo prefab 字段已解析");
    }
}
