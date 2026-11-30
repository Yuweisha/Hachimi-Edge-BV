use std::collections::hash_map::DefaultHasher;
use std::ffi::c_void;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::il2cpp::{
    api::{il2cpp_class_get_method_from_name, il2cpp_class_get_type, il2cpp_object_new, il2cpp_runtime_invoke, il2cpp_type_get_object},
    ext::Il2CppStringExt,
    hook::UnityEngine_CoreModule::{Component, GameObject, Object, Transform},
    symbols::{get_assembly_image, get_class, get_method_addr, Array},
    types::*,
};

static BUTTON_CLASS: AtomicUsize = AtomicUsize::new(0);
static GET_ON_CLICK_ADDR: AtomicUsize = AtomicUsize::new(0);
static INVOKE_ADDR: AtomicUsize = AtomicUsize::new(0);
static INTERACTABLE_ADDR: AtomicUsize = AtomicUsize::new(0);
static ON_POINTER_CLICK_METHOD: AtomicUsize = AtomicUsize::new(0);
static ON_POINTER_DOWN_METHOD: AtomicUsize = AtomicUsize::new(0);
static ON_POINTER_UP_METHOD: AtomicUsize = AtomicUsize::new(0);
static POINTER_DATA_CLASS: AtomicUsize = AtomicUsize::new(0);
static POINTER_DATA_CTOR: AtomicUsize = AtomicUsize::new(0);
static EVENT_SYSTEM_CURRENT: AtomicUsize = AtomicUsize::new(0);
static GET_CANVAS_GROUP_ADDR: AtomicUsize = AtomicUsize::new(0);
static CANVAS_ALPHA_ADDR: AtomicUsize = AtomicUsize::new(0);
static SM_START_VIEW_CLASS: AtomicUsize = AtomicUsize::new(0);
static SM_STEP_BASE_CLASS: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Debug)]
pub struct ButtonInfo {
    pub index: usize,
    pub name: String,
    pub path: String,
    pub label: String,
    /// Selectable.interactable：false 表示 UI 上呈灰色、点了不生效
    pub interactable: bool,
    /// UnityEvent.onClick 上 AddListener() 注册的运行时监听器数量
    pub listeners: usize,
    /// 自身 CanvasGroup 透明度；-1 表示没有 CanvasGroup
    pub alpha: f32,
    /// 世界坐标（用于判断该控件是否在屏幕内）
    pub pos: [f32; 3],
    /// 对象实际类名（用于判断是否是 ButtonCommon 的子类）
    pub class: String,
    /// 对象地址（跨请求稳定的引用）
    pub address: usize,
}

fn label_for(name: &str, path: &str) -> String {
    // 同一控件名在不同父级下语义完全不同，优先按上下文判定。
    if name.starts_with("FooterButtonBase") {
        // 底栏按钮同名但语义由**直接父节点**决定，按路径段精确比对，
        // 不用 contains（"XxxCharacterRootYyy" 之类会被误判）。
        let segments: Vec<&str> = path.split('/').collect();
        if let Some(pos) = segments
            .iter()
            .position(|seg| seg.starts_with("FooterButtonBase"))
        {
            if pos > 0 {
                let page = match segments[pos - 1] {
                    "CharacterRoot" => "角色页",
                    "GachaRoot" => "抽卡页",
                    "MyPageRoot" => "主页",
                    "RaceRoot" => "赛事页",
                    "StoryRoot" => "剧情页",
                    _ => "底栏按钮",
                };
                return page.to_string();
            }
        }
        return "底栏按钮".to_string();
    }
    let mapped = match name {
        "StartButton" => "开始",
        "MenuButton" => "菜单",
        "ViewerIdButton" => "玩家ID",
        "TeamRankButton" => "队伍评级",
        "InfoButton" | "InfoButton2" | "Info" => "信息",
        "SkipButton" => "跳过",
        "AllSkipButton" => "全部跳过",
        "AllSettingsButton" => "全部设置",
        "AllReceiveButton" => "全部领取",
        "ReceiveButton" => "领取",
        "DecideButton" => "确定",
        "DecideFavoriteButton" => "确定收藏",
        "SelectButton" => "选择",
        "BackButton" | "HomeBackButton" => "返回",
        "CloseButton" => "关闭",
        "NextButton" => "下一步",
        "PrevButton" => "上一步",
        "RightArrow" => "右箭头",
        "LeftArrow" => "左箭头",
        "UpDownButton" => "升降序",
        "SortButton" => "排序",
        "HomeTrainingButton" | "TrainingButton" => "育成训练",
        "ConstWalkingTop" | "PartsCampaignWalkingButton" => "散步",
        "ShopButton" => "商店",
        "TheaterButton" => "Live剧场",
        "MissionButton" => "任务",
        "Present" => "礼物",
        "News" => "公告",
        "CharacterButton" => "角色",
        "CharacterButtonCard" | "CharacterButtonSupportCard" => "角色卡",
        "Item" => "道具",
        "Profile" => "个人资料",
        "Option" => "设置",
        "Photo" => "摄影",
        "Friend" => "好友",
        "TrophyRoom" => "奖杯室",
        "Honor" => "称号",
        "Achievement" => "成就",
        "JewelBuy" => "宝石购买",
        "DataTransition" => "数据迁移",
        "AccountLink" => "账号绑定",
        "Serial" => "序列号",
        "Support" => "客服",
        "Help" => "帮助",
        "Title" => "称号",
        "DressChangeTop" => "换装",
        "TipsCharaTop" => "角色提示",
        "TipsComicTop" => "漫画提示",
        "DirectoryTop" => "名录",
        "ButtonTrainingReport" => "训练报告",
        "ButtonMiniGame" => "小游戏",
        "ButtonTrainerSkill" => "训练师技能",
        "PracticeRaceButton" => "练习赛",
        "RoomMatchButton" => "房间赛",
        "DailyRaceButton" => "每日赛",
        "DailyLegendRaceButton" => "传奇赛",
        "EventRaceButton" => "活动赛",
        "ExhibitionButton" => "表演赛",
        "TopDailyProgramButton" => "今日赛程",
        "BulkCardButton" | "BulkPieceButton" => "批量选择",
        "RetireButton" => "退役",
        "FavoriteButton" => "收藏",
        "SlotExtensionButton" => "栏位扩展",
        "GoddessStatueButton" => "女神像",
        "SettingButton" | "SettingsButton" => "设置",
        "ResetButton" | "ButtonReset" => "重置",
        "RecoverButton" => "恢复",
        "TransitionButton" => "转移",
        "ChallengeButton" => "挑战",
        "On" => "开",
        "Off" => "关",
        "JukeboxNotifyButton" => "点歌通知",
        "LeftNotifyButton" => "左侧通知",
        "RightNotifyButton" => "右侧通知",
        "JukeboxIcon" => "点歌图标",
        "PosterIcon" => "海报",
        "CharacterTapArea" => "角色点击区",
        "UpBorder" | "UpOne" | "DownOne" | "DownMin" => "数值调整",
        "BannerItem" | "BannerItem(Clone)" => "横幅",
        "IconBase" | "IconBase(Clone)" => "图标",
        "InputBlock" => "输入屏蔽",
        "Bg" | "BgPlate" => "背景",
        "SkillIcon" | "SkillIcon_1" | "SkillIcon_2" | "SkillIcon_3" | "SkillIcon_4" => "技能图标",
        "Contents" => "内容",
        "LinkButton" => "链接",
        "LikeButton" => "点赞",
        "HistoryButton" => "历史",
        "RequestButton" => "点歌请求",
        "SetlistButton" => "歌单",
        "JukeBoxPowerButton" => "播放开关",
        "JacketButton" => "封面",
        "TouchButton" => "触摸",
        "PosterHome" => "海报",
        "0_Button_Menu" | "1_Button_ItemRequest" | "2_Button_ReserveList"
        | "3_Button_SingleModeInfo" | "4_Button_Log" | "5_Button_FactorList"
        | "6_Button_Jukebox" => "侧边栏",
        "DisplayOrientationButton" => "显示方向",
        "TopmostButton" => "窗口置顶",
        "MaximizeWindowButton" => "最大化",
        _ => "",
    };
    if !mapped.is_empty() {
        return mapped.to_string();
    }
    // 未在映射表里的控件：只按明确的前缀家族命名，其余原样返回。
    // 不做 contains 模糊匹配 —— 否则 "XxxStoryYyy" 这类会被误标成「剧情」。
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("utx_btn_announce") {
        return "公告".to_string();
    }
    if lower.starts_with("utx_btn_plus") {
        return "充值".to_string();
    }
    if lower.starts_with("utx_btn_home") {
        return "主页按钮".to_string();
    }
    name.to_string()
}

fn init_pointer_support() {
    let Ok(image) = get_assembly_image(c"UnityEngine.UI") else {
        warn!("[uiclick] UnityEngine.UI 程序集未找到，pointer 模式不可用");
        return;
    };
    if let Ok(class) = get_class(image, c"UnityEngine.EventSystems", c"PointerEventData") {
        unsafe {
            POINTER_DATA_CLASS.store(class as usize, Ordering::Release);
        }
        let ctor = il2cpp_class_get_method_from_name(class, c".ctor".as_ptr(), 1);
        if !ctor.is_null() {
            POINTER_DATA_CTOR.store(ctor as usize, Ordering::Release);
        }
    } else {
        warn!("[uiclick] PointerEventData 未找到");
    }
    if let Ok(class) = get_class(image, c"UnityEngine.EventSystems", c"EventSystem") {
        let addr = get_method_addr(class, c"get_current", 0);
        if addr != 0 {
            EVENT_SYSTEM_CURRENT.store(addr, Ordering::Release);
        }
    }
    info!(
        "[uiclick] pointer 支持: data={:#x} ctor={:#x} eventSystem={:#x}",
        POINTER_DATA_CLASS.load(Ordering::Acquire),
        POINTER_DATA_CTOR.load(Ordering::Acquire),
        EVENT_SYSTEM_CURRENT.load(Ordering::Acquire),
    );
}

pub fn init(umamusume: *const Il2CppImage) {
    let Ok(k) = get_class(umamusume, c"Gallop", c"ButtonCommon") else {
        warn!("[uiclick] ButtonCommon 未找到");
        return;
    };
    unsafe {
        BUTTON_CLASS.store(k as usize, Ordering::Release);
    }
    let addr = get_method_addr(k, c"get_onClick", 0);
    if addr == 0 {
        warn!("[uiclick] ButtonCommon.get_onClick 地址为空");
        return;
    }
    GET_ON_CLICK_ADDR.store(addr, Ordering::Release);
    let pointer_click = il2cpp_class_get_method_from_name(k, c"OnPointerClick".as_ptr(), 1);
    if !pointer_click.is_null() {
        ON_POINTER_CLICK_METHOD.store(pointer_click as usize, Ordering::Release);
    }
    let pointer_down = il2cpp_class_get_method_from_name(k, c"OnPointerDown".as_ptr(), 1);
    if !pointer_down.is_null() {
        ON_POINTER_DOWN_METHOD.store(pointer_down as usize, Ordering::Release);
    }
    let pointer_up = il2cpp_class_get_method_from_name(k, c"OnPointerUp".as_ptr(), 1);
    if !pointer_up.is_null() {
        ON_POINTER_UP_METHOD.store(pointer_up as usize, Ordering::Release);
    }
    let interactable = get_method_addr(k, c"get_interactable", 0);
    if interactable != 0 {
        INTERACTABLE_ADDR.store(interactable, Ordering::Release);
    }
    info!(
        "[uiclick] ButtonCommon.get_onClick @ {:#x} interactable @ {:#x}",
        addr, interactable
    );
    if let Ok(view_class) = get_class(umamusume, c"Gallop", c"SingleModeStartView") {
        unsafe {
            SM_START_VIEW_CLASS.store(view_class as usize, Ordering::Release);
        }
    }
    if let Ok(step_class) = get_class(umamusume, c"Gallop", c"SingleModeStartStepBase") {
        unsafe {
            SM_STEP_BASE_CLASS.store(step_class as usize, Ordering::Release);
        }
    }
    let canvas_group = get_method_addr(k, c"get_CanvasGroup", 0);
    if canvas_group != 0 {
        GET_CANVAS_GROUP_ADDR.store(canvas_group, Ordering::Release);
        if let Ok(ui_image) = get_assembly_image(c"UnityEngine.UIModule") {
            if let Ok(cg) = get_class(ui_image, c"UnityEngine", c"CanvasGroup") {
                let alpha = get_method_addr(cg, c"get_alpha", 0);
                if alpha != 0 {
                    CANVAS_ALPHA_ADDR.store(alpha, Ordering::Release);
                }
            }
        }
    }
    init_pointer_support();
}

fn type_object(class: *mut Il2CppClass) -> *mut Il2CppObject {
    unsafe {
        let ty = il2cpp_class_get_type(class);
        if ty.is_null() {
            std::ptr::null_mut()
        } else {
            il2cpp_type_get_object(ty)
        }
    }
}

fn button_class() -> *mut Il2CppClass {
    BUTTON_CLASS.load(Ordering::Acquire) as *mut Il2CppClass
}

fn text_of(value: *mut Il2CppString) -> String {
    if value.is_null() {
        return String::new();
    }
    unsafe { &*value }.as_utf16str().to_string()
}

fn object_path(object: *mut Il2CppObject) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut transform = Component::get_transform(object);
    while !transform.is_null() {
        let go = Component::get_gameObject(transform);
        if !go.is_null() {
            parts.push(text_of(Object::get_name(go)));
        }
        transform = Transform::get_parent(transform);
        if parts.len() > 32 {
            break;
        }
    }
    parts.reverse();
    parts.join("/")
}

type InteractableFn = extern "C" fn(this: *mut Il2CppObject) -> bool;

type AlphaFn = extern "C" fn(this: *mut Il2CppObject) -> f32;

/// 读按钮自身 CanvasGroup 的 alpha；没有 CanvasGroup 返回 -1（未知）。
fn read_alpha(object: *mut Il2CppObject) -> f32 {
    let get_group = GET_CANVAS_GROUP_ADDR.load(Ordering::Acquire);
    let get_alpha = CANVAS_ALPHA_ADDR.load(Ordering::Acquire);
    if get_group == 0 || get_alpha == 0 {
        return -1.0;
    }
    let f: OnClickFn = unsafe { std::mem::transmute(get_group) };
    let group = f(object);
    if group.is_null() {
        return -1.0;
    }
    let a: AlphaFn = unsafe { std::mem::transmute(get_alpha) };
    a(group)
}

fn read_interactable(object: *mut Il2CppObject) -> bool {
    let addr = INTERACTABLE_ADDR.load(Ordering::Acquire);
    if addr == 0 {
        return true;
    }
    let f: InteractableFn = unsafe { std::mem::transmute(addr) };
    f(object)
}

type OnClickFn = extern "C" fn(this: *mut Il2CppObject) -> *mut Il2CppObject;

/// 读 UnityEvent 的 m_Calls.m_RuntimeCalls.size（AddListener 的监听器数量）。
/// 布局：event+0x10 -> InvokableCallList, +0x18 -> List<BaseInvokableCall>, +0x18 -> size
fn read_listener_count(object: *mut Il2CppObject) -> usize {
    let addr = GET_ON_CLICK_ADDR.load(Ordering::Acquire);
    if addr == 0 || object.is_null() {
        return 0;
    }
    let f: OnClickFn = unsafe { std::mem::transmute(addr) };
    let event = f(object);
    if event.is_null() {
        return 0;
    }
    unsafe {
        let calls = *((event as *const u8).add(0x10) as *const usize);
        if calls == 0 {
            return 0;
        }
        let runtime = *((calls as *const u8).add(0x18) as *const usize);
        if runtime == 0 {
            return 0;
        }
        // List<T> 布局：items(0x10) size(int32 @0x18) version(0x1c)
        *((runtime as *const u8).add(0x18) as *const u32) as usize
    }
}

fn collect(include_inactive: bool) -> Vec<(*mut Il2CppObject, ButtonInfo)> {
    let class = button_class();
    if class.is_null() {
        return Vec::new();
    }
    let ty = type_object(class);
    if ty.is_null() {
        return Vec::new();
    }
    let arr: Array<*mut Il2CppObject> = Object::FindObjectsOfType(ty, include_inactive);
    let items = unsafe { arr.as_slice() };
    let mut out = Vec::with_capacity(items.len());
    for (index, object) in items.iter().enumerate() {
        if object.is_null() {
            continue;
        }
        let name = text_of(Object::get_name(*object));
        if name.is_empty() {
            continue;
        }
        let path = object_path(*object);
        let label = label_for(&name, &path);
        let interactable = read_interactable(*object);
        let listeners = read_listener_count(*object);
        let alpha = read_alpha(*object);
        let class_name = unsafe {
            let klass = crate::il2cpp::api::il2cpp_object_get_class(*object);
            if klass.is_null() {
                String::new()
            } else {
                let name = crate::il2cpp::api::il2cpp_class_get_name(klass);
                if name.is_null() {
                    String::new()
                } else {
                    std::ffi::CStr::from_ptr(name).to_string_lossy().to_string()
                }
            }
        };
        let mut pos_vec = Vector3_t::default();
        let tf = Component::get_transform(*object);
        if !tf.is_null() {
            Transform::get_position_Injected(tf, &mut pos_vec);
        }
        out.push((
            *object,
            ButtonInfo {
                index,
                name,
                path,
                label,
                interactable,
                listeners,
                alpha,
                pos: [pos_vec.x, pos_vec.y, pos_vec.z],
                class: class_name,
                address: *object as usize,
            },
        ));
    }
    // 按层级路径排序后重新编号：FindObjectsOfType 的返回顺序不保证稳定，
    // 外部拿 index 当引用时必须跨请求可复现。
    out.sort_by(|a, b| a.1.path.cmp(&b.1.path));
    for (i, (_, info)) in out.iter_mut().enumerate() {
        info.index = i;
    }
    out
}

/// 当前场景里**激活**的按钮（includeInactive=false），外部驱动默认用这个。
pub fn list() -> Vec<ButtonInfo> {
    collect(false).into_iter().map(|(_, info)| info).collect()
}

/// 包含未激活对象，仅用于排查隐藏 UI。
pub fn list_all() -> Vec<ButtonInfo> {
    collect(true).into_iter().map(|(_, info)| info).collect()
}

/// 从按钮层级路径里提取「当前界面」候选名：
/// 取 GameCanvas 之下的 `Xxx(Clone)` 段，优先名字里带 View / Dialog 的最后一个。
pub fn current_views() -> Vec<(String, usize)> {
    use std::collections::HashMap;
    let mut counter: HashMap<String, usize> = HashMap::new();
    for info in list() {
        let mut segment = "";
        for part in info.path.split('/') {
            if part.ends_with("(Clone)")
                && (part.contains("View") || part.contains("Dialog"))
                && !part.starts_with("MainCanvas")
                && !part.starts_with("DialogCanvas")
                && !part.starts_with("RightUIRoot")
            {
                segment = part;
            }
        }
        if segment.is_empty() {
            continue;
        }
        let name = segment.trim_end_matches("(Clone)").to_string();
        *counter.entry(name).or_insert(0) += 1;
    }
    let mut views: Vec<(String, usize)> = counter.into_iter().collect();
    views.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    views
}

/// 同 View 内的分步切换（例如 SingleModeStartStepCardSelect / ...RouteSelect）。
pub fn current_steps() -> Vec<(String, usize)> {
    use std::collections::HashMap;
    let mut counter: HashMap<String, usize> = HashMap::new();
    for info in list() {
        let mut segment = "";
        for part in info.path.split('/') {
            if part.contains("Step") && part.ends_with("(Clone)") {
                segment = part;
            }
        }
        if segment.is_empty() {
            continue;
        }
        let name = segment.trim_end_matches("(Clone)").to_string();
        *counter.entry(name).or_insert(0) += 1;
    }
    let mut steps: Vec<(String, usize)> = counter.into_iter().collect();
    steps.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    steps
}

/// 读 SingleModeStartView._stepUIRoot（0x58）所指对象的类名 —— 这是育成开局
/// 当前步骤的真值（四个 step 的预制体都常驻场景，只有这个字段指向真身）。
/// 诊断：列出所有 Step 实例及其 _nextButton / TargetStep / ViewController.CurrentStep。
/// 返回 (target_step, current_step, next_button_name, next_button_path, listeners)
pub fn step_report() -> Vec<(i32, i32, String, String, usize)> {
    let mut out = Vec::new();
    let step_class = SM_STEP_BASE_CLASS.load(Ordering::Acquire) as *mut Il2CppClass;
    if step_class.is_null() {
        return out;
    }
    let step_ty = type_object(step_class);
    if step_ty.is_null() {
        return out;
    }
    // 传基类 Type，Unity 会返回所有派生实例
    let arr: Array<*mut Il2CppObject> = Object::FindObjectsOfType(step_ty, true);
    let items = unsafe { arr.as_slice() };
    for step in items.iter().copied() {
        if step.is_null() {
            continue;
        }
        let target_step = unsafe { *((step as *const u8).add(0x30) as *const i32) };
        let controller = unsafe { *((step as *const u8).add(0x28) as *const usize) } as *mut Il2CppObject;
        let current_step = if controller.is_null() {
            -999
        } else {
            unsafe { *((controller as *const u8).add(0xa0) as *const i32) }
        };
        let next_button = unsafe { *((step as *const u8).add(0x20) as *const usize) } as *mut Il2CppObject;
        let (name, path, listeners) = if next_button.is_null() {
            ("<null>".to_string(), String::new(), 0)
        } else {
            (
                text_of(Object::get_name(next_button)),
                object_path(next_button),
                read_listener_count(next_button),
            )
        };
        out.push((target_step, current_step, name, path, listeners));
    }
    out
}

/// 取当前育成步骤对象（SingleModeStartStepBase 实例）。
fn step_object() -> Option<*mut Il2CppObject> {
    let view_class = SM_START_VIEW_CLASS.load(Ordering::Acquire) as *mut Il2CppClass;
    let step_class = SM_STEP_BASE_CLASS.load(Ordering::Acquire) as *mut Il2CppClass;
    if view_class.is_null() || step_class.is_null() {
        return None;
    }
    let view_ty = type_object(view_class);
    if view_ty.is_null() {
        return None;
    }
    let arr: Array<*mut Il2CppObject> = Object::FindObjectsOfType(view_ty, false);
    let items = unsafe { arr.as_slice() };
    let view = items.iter().copied().find(|v| !v.is_null())?;
    let root = unsafe { *((view as *const u8).add(0x58) as *const usize) } as *mut Il2CppObject;
    if root.is_null() {
        return None;
    }
    let step_ty = type_object(step_class);
    if step_ty.is_null() {
        return None;
    }
    let count = Transform::get_childCount(root);
    let candidates: Vec<*mut Il2CppObject> = if count > 0 {
        (0..count).map(|i| Transform::GetChild(root, i)).collect()
    } else {
        vec![root]
    };
    // 精确判定：只有真正挂了 SingleModeStartStepBase 组件、且处于激活状态的那个
    // 才是当前步骤；不能拿“最后一个子对象”凑。
    for child in candidates.into_iter().rev() {
        if child.is_null() {
            continue;
        }
        let go = Component::get_gameObject(child);
        if go.is_null() || !GameObject::get_activeSelf(go) {
            continue;
        }
        let component = GameObject::GetComponent(go, step_ty);
        if !component.is_null() {
            return Some(component);
        }
    }
    None
}

/// 当前步骤「下一步」按钮：取 TargetStep == ViewController.CurrentStep 的那个
/// Step 实例的 _nextButton（0x20）。不依赖控件名，也不依赖层级顺序。
pub fn step_next_button() -> Option<*mut Il2CppObject> {
    let step_class = SM_STEP_BASE_CLASS.load(Ordering::Acquire) as *mut Il2CppClass;
    if step_class.is_null() {
        return None;
    }
    let step_ty = type_object(step_class);
    if step_ty.is_null() {
        return None;
    }
    let arr: Array<*mut Il2CppObject> = Object::FindObjectsOfType(step_ty, true);
    let items = unsafe { arr.as_slice() };
    let mut fallback: Option<*mut Il2CppObject> = None;
    for step in items.iter().copied() {
        if step.is_null() {
            continue;
        }
        let target = unsafe { *((step as *const u8).add(0x30) as *const i32) };
        let controller = unsafe { *((step as *const u8).add(0x28) as *const usize) } as *mut Il2CppObject;
        if controller.is_null() {
            continue;
        }
        let current = unsafe { *((controller as *const u8).add(0xa0) as *const i32) };
        let button = unsafe { *((step as *const u8).add(0x20) as *const usize) } as *mut Il2CppObject;
        if button.is_null() {
            continue;
        }
        if target == current {
            return Some(button);
        }
        if fallback.is_none() {
            fallback = Some(button);
        }
    }
    fallback
}

/// 当前步骤编号（ViewController.CurrentStep）。
pub fn current_step_index() -> Option<i32> {
    let step_class = SM_STEP_BASE_CLASS.load(Ordering::Acquire) as *mut Il2CppClass;
    if step_class.is_null() {
        return None;
    }
    let step_ty = type_object(step_class);
    if step_ty.is_null() {
        return None;
    }
    let arr: Array<*mut Il2CppObject> = Object::FindObjectsOfType(step_ty, true);
    let items = unsafe { arr.as_slice() };
    for step in items.iter().copied() {
        if step.is_null() {
            continue;
        }
        let controller = unsafe { *((step as *const u8).add(0x28) as *const usize) } as *mut Il2CppObject;
        if controller.is_null() {
            continue;
        }
        return Some(unsafe { *((controller as *const u8).add(0xa0) as *const i32) });
    }
    None
}

pub fn click_step_next() -> Result<String, String> {
    let button = step_next_button().ok_or_else(|| "当前没有可用的下一步按钮".to_owned())?;
    let name = text_of(Object::get_name(button));
    if !click(button) {
        return Err(format!("调用 '{name}' 的 onClick 失败"));
    }
    Ok(name)
}

pub fn real_step_name() -> Option<String> {
    let class = SM_START_VIEW_CLASS.load(Ordering::Acquire) as *mut Il2CppClass;
    if class.is_null() {
        return None;
    }
    let ty = type_object(class);
    if ty.is_null() {
        return None;
    }
    let arr: Array<*mut Il2CppObject> = Object::FindObjectsOfType(ty, false);
    let items = unsafe { arr.as_slice() };
    let view = items.iter().copied().find(|v| !v.is_null())?;
    // _stepUIRoot (0x58) 是当前 step 的容器；取它第一个子对象的 GameObject 名，
    // 例如 "SingleModeStartStepCardSelect(Clone)"。
    let step_root = unsafe { *((view as *const u8).add(0x58) as *const usize) } as *mut Il2CppObject;
    if step_root.is_null() {
        return None;
    }
    let count = Transform::get_childCount(step_root);
    if count <= 0 {
        // 容器本身就是当前 step（RectTransform 挂在 step 预制体根上）
        let go = Component::get_gameObject(step_root);
        if go.is_null() {
            return None;
        }
        return Some(text_of(Object::get_name(go)));
    }
    let child = Transform::GetChild(step_root, count - 1);
    if child.is_null() {
        return None;
    }
    let go = Component::get_gameObject(child);
    if go.is_null() {
        return None;
    }
    Some(text_of(Object::get_name(go)))
}

pub fn current_view() -> Option<String> {
    current_views().into_iter().next().map(|(name, _)| name)
}

pub fn signature() -> (usize, u64) {
    let buttons = list();
    let mut hasher = DefaultHasher::new();
    for b in &buttons {
        b.name.hash(&mut hasher);
        b.path.hash(&mut hasher);
    }
    (buttons.len(), hasher.finish())
}

fn click(button: *mut Il2CppObject) -> bool {
    if button.is_null() {
        return false;
    }
    // 优先用实际类（含子类重写）的 get_onClick
    let event = unsafe {
        let method = resolve_method(button, c"get_onClick".as_ptr(), 0);
        if !method.is_null() {
            let ret = il2cpp_runtime_invoke(
                method,
                button as *mut c_void,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            ret
        } else {
            let getter = GET_ON_CLICK_ADDR.load(Ordering::Acquire);
            if getter == 0 {
                return false;
            }
            let f: extern "C" fn(*mut Il2CppObject) -> *mut Il2CppObject =
                std::mem::transmute(getter);
            f(button)
        }
    };
    if event.is_null() {
        return false;
    }
    let invoke = unsafe {
        let klass = *(event as *const *mut Il2CppClass);
        if klass.is_null() {
            return false;
        }
        let cached = INVOKE_ADDR.load(Ordering::Acquire);
        if cached != 0 {
            cached
        } else {
            let m = il2cpp_class_get_method_from_name(klass, c"Invoke".as_ptr(), 0);
            if m.is_null() {
                return false;
            }
            INVOKE_ADDR.store(m as usize, Ordering::Release);
            m as usize
        }
    };
    unsafe {
        il2cpp_runtime_invoke(
            invoke as *const MethodInfo,
            event as *mut c_void,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
    }
    true
}

fn resolve(
    name: Option<&str>,
    path: Option<&str>,
    index: Option<usize>,
    label: Option<&str>,
    path_contains: Option<&str>,
    address: Option<usize>,
) -> Result<Vec<(*mut Il2CppObject, ButtonInfo)>, String> {
    let buttons = collect(false);
    if buttons.is_empty() {
        return Err("no buttons in the current scene".to_owned());
    }

    // 给了地址就直接按地址定位（跨请求稳定的引用），不再要求其它选择器
    let mut matches: Vec<(*mut Il2CppObject, ButtonInfo)> = if let Some(addr) = address {
        let found: Vec<_> = buttons
            .into_iter()
            .filter(|(ptr, _)| *ptr as usize == addr)
            .collect();
        if found.is_empty() {
            return Err(format!("no button at address 0x{addr:x}"));
        }
        found
    } else {
        match (label, name, path, index) {
            (Some(l), _, _, _) if !l.is_empty() => {
                buttons.into_iter().filter(|(_, b)| b.label == l).collect()
            }
            (_, Some(n), _, _) if !n.is_empty() => {
                buttons.into_iter().filter(|(_, b)| b.name == n).collect()
            }
            (_, _, Some(p), _) if !p.is_empty() => {
                buttons.into_iter().filter(|(_, b)| b.path == p).collect()
            }
            (_, _, _, Some(i)) => buttons.into_iter().filter(|(_, b)| b.index == i).collect(),
            _ => return Err("label, name, path, index or address is required".to_owned()),
        }
    };

    if let Some(frag) = path_contains.filter(|v| !v.is_empty()) {
        matches.retain(|(_, b)| b.path.contains(frag));
        if matches.is_empty() {
            return Err(format!("no button matching path fragment '{frag}'"));
        }
    }

    if matches.is_empty() {
        let what = label
            .filter(|v| !v.is_empty())
            .map(|v| format!("label '{v}'"))
            .or_else(|| name.filter(|v| !v.is_empty()).map(|v| format!("name '{v}'")))
            .or_else(|| path.filter(|v| !v.is_empty()).map(|v| format!("path '{v}'")))
            .or_else(|| index.map(|v| format!("index {v}")))
            .unwrap_or_default();
        return Err(format!("no button matching {what}"));
    }

    Ok(matches)
}

fn pick(
    name: Option<&str>,
    path: Option<&str>,
    index: Option<usize>,
    label: Option<&str>,
    path_contains: Option<&str>,
    address: Option<usize>,
    pick_mode: Option<&str>,
) -> Result<(*mut Il2CppObject, ButtonInfo), String> {
    let mut matches = resolve(name, path, index, label, path_contains, address)?;
    if matches.len() > 1 {
        match pick_mode {
            Some("first") => return Ok(matches.remove(0)),
            Some("last") => return Ok(matches.pop().unwrap()),
            _ => {}
        }
        let sample: Vec<String> = matches
            .iter()
            .take(8)
            .map(|(_, b)| format!("#{} {}", b.index, b.name))
            .collect();
        return Err(format!(
            "{} buttons matched, use name/path/index or pick=first|last; candidates: {}",
            matches.len(),
            sample.join(", ")
        ));
    }
    Ok(matches.remove(0))
}

/// 供外部 UI 探测候选（不改状态）。
pub fn candidates(
    name: Option<&str>,
    path: Option<&str>,
    index: Option<usize>,
    label: Option<&str>,
    path_contains: Option<&str>,
    address: Option<usize>,
) -> Vec<ButtonInfo> {
    resolve(name, path, index, label, path_contains, address)
        .map(|list| list.into_iter().map(|(_, info)| info).collect())
        .unwrap_or_default()
}

/// 走 ButtonCommon.OnPointerClick(null)：绕过 UnityEvent，直接触发按钮自身的
/// 点击流程（含 Toggle 选中、音效、动画与回调）。eventData 传 null 是安全的：
/// UIManager.IsSameTappedButton 对 null 直接返回 true，其余用法都只是转交给可选回调。
type GetCurrentFn = extern "C" fn() -> *mut Il2CppObject;

fn invoke_one(method: *const MethodInfo, object: *mut Il2CppObject, arg: *mut Il2CppObject) -> bool {
    if method.is_null() {
        return false;
    }
    let mut slot: *mut c_void = arg as *mut c_void;
    let mut args: [*mut c_void; 1] = [&mut slot as *mut *mut c_void as *mut c_void];
    let mut exception: *mut Il2CppException = std::ptr::null_mut();
    unsafe {
        il2cpp_runtime_invoke(method, object as *mut c_void, args.as_mut_ptr(), &mut exception);
    }
    if !exception.is_null() {
        warn!("[uiclick] 调用抛异常");
        return false;
    }
    true
}

/// 构造 PointerEventData(EventSystem.current)，pointerId 置 -1（鼠标）。
fn make_pointer_data() -> *mut Il2CppObject {
    let class = POINTER_DATA_CLASS.load(Ordering::Acquire) as *const Il2CppClass;
    if class.is_null() {
        return std::ptr::null_mut();
    }
    let event_system = unsafe {
        let addr = EVENT_SYSTEM_CURRENT.load(Ordering::Acquire);
        if addr == 0 {
            std::ptr::null_mut()
        } else {
            let f: GetCurrentFn = std::mem::transmute(addr);
            f()
        }
    };
    let object = unsafe { il2cpp_object_new(class) };
    if object.is_null() {
        return std::ptr::null_mut();
    }
    let ctor = POINTER_DATA_CTOR.load(Ordering::Acquire) as *const MethodInfo;
    if !ctor.is_null() && !event_system.is_null() {
        invoke_one(ctor, object, event_system);
    }
    // pointerId 位于 PointerEventData + 0x100（按本构建反编译确认）
    unsafe {
        *((object as *mut u8).add(0x100) as *mut i32) = -1;
    }
    object
}


/// 从对象实际类沿父类链查找同名同参方法。
/// il2cpp_runtime_invoke 不做虚分派，直接调基类实现会绕过子类重写。
fn resolve_method(
    object: *mut Il2CppObject,
    name: *const std::os::raw::c_char,
    argc: i32,
) -> *const MethodInfo {
    use crate::il2cpp::api::{il2cpp_class_get_parent, il2cpp_object_get_class};
    if object.is_null() {
        return std::ptr::null();
    }
    let mut klass = unsafe { il2cpp_object_get_class(object) };
    let mut depth = 0;
    while !klass.is_null() && depth < 12 {
        let m = il2cpp_class_get_method_from_name(klass, name, argc);
        if !m.is_null() {
            return m;
        }
        klass = unsafe { il2cpp_class_get_parent(klass) };
        depth += 1;
    }
    std::ptr::null()
}

/// 只调 OnPointerClick(null)：UIManager.IsSameTappedButton 对 null 直接返回 true，
/// 因此可以跳过"指针 id 是否一致"的检查（Down/Up 需要 eventData，会崩，故不调）。
fn click_null_event(object: *mut Il2CppObject) -> bool {
    let mut method = resolve_method(object, c"OnPointerClick".as_ptr(), 1);
    if method.is_null() {
        method = ON_POINTER_CLICK_METHOD.load(Ordering::Acquire) as *const MethodInfo;
    }
    if method.is_null() {
        return false;
    }
    let mut slot: *mut c_void = std::ptr::null_mut();
    let mut args: [*mut c_void; 1] = [&mut slot as *mut *mut c_void as *mut c_void];
    let mut exception: *mut Il2CppException = std::ptr::null_mut();
    unsafe {
        il2cpp_runtime_invoke(method, object as *mut c_void, args.as_mut_ptr(), &mut exception);
    }
    if !exception.is_null() {
        warn!("[uiclick] OnPointerClick(null) 抛异常");
        return false;
    }
    true
}


/// 通过 MethodInfo 的 methodPointer 直接调用，绕过 il2cpp_runtime_invoke 的调用桩。
/// 真实点击走的就是这条路径，因此行为与真人一致（也会触发已安装的 hook）。
fn click_via_method_pointer(object: *mut Il2CppObject, event_data: *mut Il2CppObject) -> bool {
    let method = resolve_method(object, c"OnPointerClick".as_ptr(), 1);
    if method.is_null() {
        return false;
    }
    // IL2CPP MethodInfo: +0x0 = methodPointer
    let method_ptr = unsafe { *(method as *const usize) };
    if method_ptr == 0 {
        return false;
    }
    let f: extern "C" fn(*mut Il2CppObject, *mut Il2CppObject) =
        unsafe { std::mem::transmute(method_ptr) };
    f(object, event_data);
    true
}

fn click_pointer(object: *mut Il2CppObject) -> bool {
    let data = make_pointer_data();
    // pointerId / clickCount 与真实鼠标保持一致
    if !data.is_null() {
        unsafe {
            *((data as *mut u8).add(0x100) as *mut i32) = -1;
            *((data as *mut u8).add(0x138) as *mut i32) = 1;
        }
    }
    // 优先走 methodPointer（与真实点击同一路径）
    if click_via_method_pointer(object, data) {
        return true;
    }
    let mut down = resolve_method(object, c"OnPointerDown".as_ptr(), 1);
    let mut up = resolve_method(object, c"OnPointerUp".as_ptr(), 1);
    let mut click = resolve_method(object, c"OnPointerClick".as_ptr(), 1);
    if down.is_null() {
        down = ON_POINTER_DOWN_METHOD.load(Ordering::Acquire) as *const MethodInfo;
    }
    if up.is_null() {
        up = ON_POINTER_UP_METHOD.load(Ordering::Acquire) as *const MethodInfo;
    }
    if click.is_null() {
        click = ON_POINTER_CLICK_METHOD.load(Ordering::Acquire) as *const MethodInfo;
    }
    if down.is_null() || click.is_null() {
        return false;
    }
    if !invoke_one(down, object, data) {
        return false;
    }
    if !up.is_null() {
        invoke_one(up, object, data);
    }
    invoke_one(click, object, data)
}

pub fn click_by(
    name: Option<&str>,
    path: Option<&str>,
    index: Option<usize>,
    label: Option<&str>,
    path_contains: Option<&str>,
    address: Option<usize>,
    pick_mode: Option<&str>,
    mode: Option<&str>,
) -> Result<ButtonInfo, String> {
    let (button, info) = pick(name, path, index, label, path_contains, address, pick_mode)?;
    let ok = match mode {
        Some("pointer") => click_pointer(button),
        Some("click_null") => click_null_event(button),
        _ => click(button),
    };
    if !ok {
        return Err(format!("failed to invoke click of '{}'", info.name));
    }
    Ok(info)
}

pub fn is_ready() -> bool {
    GET_ON_CLICK_ADDR.load(Ordering::Acquire) != 0
}
