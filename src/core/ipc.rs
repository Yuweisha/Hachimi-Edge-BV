
use rust_i18n::t;
use serde::{Deserialize, Serialize};
use tiny_http::{Header, Method, Request, Response, Server};
use crate::{core::utils::notify_error, il2cpp::{hook::umamusume::{GameSystem, SceneManager, StoryTimelineController, StoryTimelineData, UiClicker, UiQueue}, symbols::IList}};
use super::{Error, Gui, Hachimi};

pub fn start_http(listen_all: bool) {
    std::thread::spawn(move || http_thread(listen_all));
}

fn http_thread(listen_all: bool) {
    let address = if listen_all {
        "0.0.0.0:50433"
    }
    else {
        "127.0.0.1:50433"
    };

    let server = match Server::http(address) {
        Ok(v) => v,
        Err(e) => {
            error!("Failed to start HTTP server: {}", e);
            return;
        }
    };

    info!("IPC server listening on {}", address);

    for mut request in server.incoming_requests() {
        let command_response = match on_http_request(&mut request) {
            Ok(v) => v,
            Err(e) => {
                error!("Error occurred while processing command: {}", e);
                CommandResponse::error(e.to_string())
            },
        };

        let response_data = serde_json::to_string(&command_response).unwrap_or_else(|_|
            serde_json::to_string(&CommandResponse::error(
                "Failed to encode response".to_owned()
            )).unwrap()
        );

        if let Err(e) = request.respond(
            Response::from_string(response_data)
                .with_header(Header::from_bytes("content-type", "application/json").unwrap())
                .with_status_code(
                    match command_response {
                        CommandResponse::Error { .. } | CommandResponse::Ambiguous { .. } => 400,
                        _ => 200
                    }
                )
        ) {
            error!("Failed to send HTTP response: {}", e);
        }
    }
}

enum DumpOutcome {
    Error(String),
    All(String, Vec<DumpInstance>),
    One(String, bool, Vec<DumpField>),
}

#[derive(Serialize)]
pub struct ChoiceGain {
    pub kind: String,
    pub text: String,
    pub value: i32,
    pub target: i32,
}

#[derive(Serialize)]
pub struct ChoiceOption {
    pub index: i32,
    pub gains: Vec<ChoiceGain>,
}

#[derive(Serialize)]
pub struct TrainingItemInfo {
    pub command_id: i32,
    pub address: usize,
    pub has_info: bool,
    pub info_class: String,
    pub param_type: String,
    pub failure_rate: i32,
    pub horse_count: usize,
    pub tips_count: usize,
    pub soul_count: usize,
    pub value_class: String,
    pub value_fields: Vec<DumpField>,
    pub param_entries: Vec<ParamEntry>,
    pub fields: Vec<DumpField>,
}

#[derive(Serialize)]
pub struct ParamEntry {
    pub parameter_type: i32,
    pub class: String,
    pub address: usize,
    pub value: i32,
    pub value_decrypted: bool,
    pub bonus: i32,
    pub bonus_decrypted: bool,
}

#[derive(Serialize)]
pub struct DumpInstance {
    pub address: usize,
    pub fields: Vec<DumpField>,
}

#[derive(Serialize)]
pub struct DumpField {
    pub name: String,
    pub offset: usize,
    pub type_name: String,
    pub value: String,
}

#[derive(Serialize)]
pub struct StepInfo {
    target_step: i32,
    current_step: i32,
    next_button: String,
    path: String,
    listeners: usize,
}

#[derive(Serialize)]
pub struct ViewCount {
    pub name: String,
    pub count: usize,
}

#[derive(Clone)]
pub struct ClickOutcome {
    pub index: usize,
    pub name: String,
    pub path: String,
    pub before_count: usize,
    pub before_hash: u64,
    pub after_count: usize,
    pub after_hash: u64,
}

fn on_http_request(request: &mut Request) -> Result<CommandResponse, Error> {
    let method = request.method();
    if *method == Method::Get {
        return Ok(CommandResponse::HelloWorld { message: "Hachimi's IPC server is working!" });
    }
    else if *method != Method::Post {
        return Ok(CommandResponse::error("Invalid request method".to_owned()));
    }

    let headers = Headers { headers: request.headers() };
    if !headers.get("content-type").map(|t| t.eq_ignore_ascii_case("application/json")).unwrap_or(false) {
        return Ok(CommandResponse::error("Invalid content type".to_owned()));
    }

    let command: Command = serde_json::from_reader(request.as_reader())?;
    match command {
        Command::StoryGotoBlock { block_id, incremental } => {
            if block_id < -1 {
                return Ok(CommandResponse::error("Block ID cannot be smaller than -1".to_owned()));
            }

            let jumped = UiQueue::run_on_main(move || {
                let mut handle_guard = StoryTimelineController::CURRENT.lock().unwrap();
                let Some(controller) = (*handle_guard).as_ref()
                    .map(|h| h.target())
                    .filter(|c| !c.is_null() && !StoryTimelineController::get_IsFinished(*c))
                else {
                    *handle_guard = None;
                    notify_error("No current StoryTimelineController");
                    return false;
                };
                drop(handle_guard);

                let timeline_data = StoryTimelineController::get_TimelineData(controller);
                if timeline_data.is_null() {
                    notify_error("TimelineData is NULL");
                    return false;
                }

                let Some(block_list) = <IList>::new(StoryTimelineData::get_BlockList(timeline_data)) else {
                    return false;
                };

                let count = block_list.count();
                if block_id >= count {
                    notify_error(format!("Block ID out of range (max: {})", count - 1));
                    return false;
                }

                if incremental && block_id != -1 {
                    let last_block_id = StoryTimelineController::last_block_id();
                    let start = if last_block_id > block_id { 0 } else { last_block_id + 1 };
                    for i in start..=block_id {
                        StoryTimelineController::GotoBlock(controller, i, false, false, false);
                    }
                } else {
                    StoryTimelineController::GotoBlock(controller, block_id, false, false, false);
                }
                true
            });

            if jumped != Some(true) {
                return Ok(CommandResponse::error(None));
            }
        },

        Command::ReloadLocalizedData => {
            Hachimi::instance().load_localized_data();
            if let Some(mutex) = Gui::instance() {
                mutex.lock().unwrap().show_notification(&t!("notification.localized_data_reloaded"));
            }
        },

        Command::SoftReset { exec } => {
            if exec {
                UiQueue::run_on_main(|| GameSystem::SoftwareReset(GameSystem::instance()));
                if let Some(mutex) = Gui::instance() {
                    mutex.lock().unwrap().show_notification(&t!("notification.ipc_softreset_exec"));
                }
            } else { notify_error("SoftReset needs exec=true"); }
        }

        Command::DateChange => {
            UiQueue::run_on_main(|| SceneManager::execute_date_change());
        }

        Command::ListButtons => {
            let buttons = UiQueue::run_on_main(UiClicker::list).unwrap_or_default();
            let mut labels: Vec<String> = Vec::new();
            for b in buttons.iter() {
                let display = if b.label.trim().is_empty() { b.name.clone() } else { b.label.clone() };
                if display.is_empty() || labels.iter().any(|x| x == &display) {
                    continue;
                }
                labels.push(display);
            }
            let entries = buttons
                .into_iter()
                .map(|b| ButtonEntry {
                    index: b.index,
                    label: if b.label.trim().is_empty() { b.name.clone() } else { b.label },
                    name: b.name,
                    path: b.path,
                    interactable: b.interactable,
                    listeners: b.listeners,
                    alpha: b.alpha,
                    pos: b.pos,
                    class: b.class,
                    address: b.address,
                })
                .collect::<Vec<_>>();
            return Ok(CommandResponse::Buttons { count: entries.len(), labels, buttons: entries });
        }

        Command::ButtonsSignature => {
            let (count, hash) = UiQueue::run_on_main(UiClicker::signature).unwrap_or((0, 0));
            return Ok(CommandResponse::Signature { count, hash });
        }

        Command::ListAll => {
            let buttons = UiQueue::run_on_main(UiClicker::list_all).unwrap_or_default();
            let mut labels: Vec<String> = buttons.iter().map(|b| b.label.clone()).collect();
            labels.sort();
            labels.dedup();
            return Ok(CommandResponse::Buttons {
                count: buttons.len(),
                labels,
                buttons: buttons
                    .into_iter()
                    .map(|b| ButtonEntry {
                        index: b.index,
                        label: b.label,
                        name: b.name,
                        path: b.path,
                        interactable: b.interactable,
                        listeners: b.listeners,
                        alpha: b.alpha,
                        pos: b.pos,
                        class: b.class,
                        address: b.address,
                    })
                    .collect(),
            });
        }

        Command::InvokeDelegate { address, args } => {
            use crate::il2cpp::hook::umamusume::ObjDump;
            let int_args = args.unwrap_or_default();
            let result = UiQueue::run_on_main(move || ObjDump::invoke_delegate(address, &int_args));
            return Ok(match result {
                Some(Ok(ret)) => CommandResponse::Called {
                    method: format!("delegate@0x{address:x}"),
                    result: ret,
                },
                Some(Err(message)) => CommandResponse::error(message),
                None => CommandResponse::error("main thread timeout".to_owned()),
            });
        }

        Command::CallDelegateRaw { address, arg } => {
            use crate::il2cpp::hook::umamusume::ObjDump;
            let result = UiQueue::run_on_main(move || ObjDump::call_delegate_raw(address, arg));
            return Ok(match result {
                Some(Ok(ret)) => CommandResponse::Called {
                    method: format!("raw@0x{address:x}"),
                    result: ret,
                },
                Some(Err(message)) => CommandResponse::error(message),
                None => CommandResponse::error("main thread timeout".to_owned()),
            });
        }

        Command::LookupHash { name } => {
            let key = name.clone();
            let hash = UiQueue::run_on_main(move || {
                crate::il2cpp::sql::MetaData::get_hash(&key)
            })
            .flatten();
            return Ok(match hash {
                Some(h) => CommandResponse::Hash { name, hash: h },
                None => CommandResponse::error(format!("meta 里找不到: {name}")),
            });
        }

        Command::EventSystemInfo => {
            use crate::il2cpp::hook::umamusume::ObjDump;
            let info = UiQueue::run_on_main(|| {
                let mut out = String::new();
                for (asm, ns, cls) in [
                    (c"UnityEngine.UI", "UnityEngine.EventSystems", "EventSystem"),
                    (c"UnityEngine.UI", "UnityEngine.EventSystems", "StandaloneInputModule"),
                ] {
                    let Ok(image) = crate::il2cpp::symbols::get_assembly_image(asm) else {
                        out.push_str(&format!("{cls}: asm 缺失\n"));
                        continue;
                    };
                    let k = ObjDump::class_by_name(image, ns, cls);
                    if k.is_null() {
                        out.push_str(&format!("{cls}: 类缺失\n"));
                        continue;
                    }
                    let insts = ObjDump::all_instances(k);
                    out.push_str(&format!("{cls}: {} 个实例\n", insts.len()));
                    if let Some(&i) = insts.first() {
                        out.push_str(&format!("  addr=0x{:x}\n", i as usize));
                    }
                }
                out
            })
            .unwrap_or_default();
            return Ok(CommandResponse::Called {
                method: "EventSystemInfo".to_owned(),
                result: info,
            });
        }

        Command::ScreenSize => {
            use crate::il2cpp::hook::UnityEngine_CoreModule::Screen;
            let (w, h) = UiQueue::run_on_main(|| {
                (Screen::get_width(), Screen::get_height())
            })
            .unwrap_or((0, 0));
            return Ok(CommandResponse::Screen { x: w as f32, y: h as f32 });
        }

        Command::ScreenPos { address } => {
            use crate::il2cpp::hook::umamusume::InputInject;
            let pos = UiQueue::run_on_main(move || {
                InputInject::screen_pos(address as *mut crate::il2cpp::types::Il2CppObject)
            });
            return Ok(match pos {
                Some(Some((x, y))) => CommandResponse::Screen { x, y },
                _ => CommandResponse::error("screen pos unavailable".to_owned()),
            });
        }

        Command::InjectClick { x, y } => {
            use crate::il2cpp::hook::umamusume::InputInject;
            InputInject::start_click(x, y);
            // 等待注入完成（down → up → idle），最多 3 秒
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while std::time::Instant::now() < deadline {
                if InputInject::pending() == 0 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            return Ok(CommandResponse::Injected { x, y, done: InputInject::pending() == 0 });
        }

        Command::WriteInt { address, offset, value } => {
            if address == 0 {
                return Ok(CommandResponse::error("bad address".to_owned()));
            }
            let old = unsafe {
                let slot = (address as *mut u8).add(offset) as *mut i32;
                let old = *slot;
                *slot = value;
                old
            };
            return Ok(CommandResponse::IntValue { address, offset, value: old });
        }

        Command::ReadInt { address, offset } => {
            if address == 0 {
                return Ok(CommandResponse::error("bad address".to_owned()));
            }
            let value = unsafe {
                *((address as *const u8).add(offset) as *const i32)
            };
            return Ok(CommandResponse::IntValue { address, offset, value });
        }

        Command::DumpAddress { address, read_values } => {
            use crate::il2cpp::hook::umamusume::ObjDump;
            let read = read_values.unwrap_or(false);
            let dump = UiQueue::run_on_main(move || {
                let obj = address as *mut crate::il2cpp::types::Il2CppObject;
                if obj.is_null() {
                    return None;
                }
                let klass = crate::il2cpp::api::il2cpp_object_get_class(obj);
                if klass.is_null() {
                    return None;
                }
                let name = crate::il2cpp::hook::umamusume::ObjDump::class_name_of(klass);
                let parent = ObjDump::parent_class_name(klass);
                let fields = ObjDump::dump_fields_ex(klass, obj, read);
                Some((name, parent, fields))
            });
            return Ok(match dump {
                Some(Some((name, parent, fields))) => CommandResponse::Dump {
                    class: name,
                    parent,
                    has_instance: true,
                    fields: fields
                        .into_iter()
                        .map(|f| DumpField {
                            name: f.name,
                            offset: f.offset,
                            type_name: f.type_name,
                            value: f.value,
                        })
                        .collect(),
                },
                _ => CommandResponse::error("bad address".to_owned()),
            });
        }

        Command::ClickTrainingAt { command_id, times, gap_ms } => {
            use crate::il2cpp::hook::umamusume::{InputInject, ObjDump};
            let times = times.unwrap_or(1).clamp(1, 3);
            let gap = gap_ms.unwrap_or(900);
            // 1) 主线程：找到该 commandId 的训练项按钮，算屏幕坐标
            let pos = UiQueue::run_on_main(move || {
                let Ok(image) = crate::il2cpp::symbols::get_assembly_image(c"umamusume") else {
                    return Err("umamusume 程序集不可用".to_owned());
                };
                let klass = ObjDump::class_by_name(image, "Gallop", "SingleModeMainViewTrainingFooterItem");
                if klass.is_null() {
                    return Err("训练项类不存在（不在训练面板？）".to_owned());
                }
                let instances = ObjDump::all_instances(klass);
                if instances.is_empty() {
                    return Err("没有训练项实例".to_owned());
                }
                for item in instances {
                    let vm = ObjDump::read_ptr(item, 0x30);
                    if vm.is_null() {
                        continue;
                    }
                    let cid = ObjDump::read_i32(vm, 0x10);
                    if cid != command_id {
                        continue;
                    }
                    let button = ObjDump::read_ptr(item, 0x20);
                    if button.is_null() {
                        return Err(format!("commandId {command_id} 的按钮为空"));
                    }
                    // 直接读按钮 Transform 的本地坐标（相当于 ListButtons 的 pos 字段），
                    // 用实测标定的线性映射换算屏幕像素：
                    //   screen_x = 96.5 * pos.x + 528
                    //   screen_y = 96.5 * pos.y + 1173.2
                    // （Overlay Canvas 下 WorldToScreenPoint(null, ·) 会原样返回，
                    //  不可用；该映射由截图像素对齐得出）
                    let t = crate::il2cpp::hook::UnityEngine_CoreModule::Component::get_transform(button);
                    if t.is_null() {
                        return Err("取按钮 transform 失败".to_owned());
                    }
                    let mut local = crate::il2cpp::types::Vector3_t::default();
                    crate::il2cpp::hook::UnityEngine_CoreModule::Transform::get_position_Injected(
                        t,
                        &mut local,
                    );
                    const K: f32 = 96.5026;
                    const BX: f32 = 528.0;
                    const BY: f32 = 1173.2;
                    let sx = K * local.x + BX;
                    let sy = K * local.y + BY;
                    return Ok((sx as i32, sy as i32));
                }
                Err(format!("找不到 commandId {command_id} 的训练项"))
            });
            let (x, y) = match pos {
                Some(Ok(p)) => p,
                Some(Err(m)) => return Ok(CommandResponse::error(m)),
                None => return Ok(CommandResponse::error("main thread timeout".to_owned())),
            };
            // 2) 注入 times 次点击。
            //    注意：down 和 up 必须跨帧，否则同一帧里 GetMouseButtonDown 与
            //    GetMouseButtonUp 同时为真，EventSystem 会漏掉这次点击。
            for i in 0..times {
                InputInject::start_click(x, y);
                // 等 down 被消费（tick 推进到 phase=2）
                let dl = std::time::Instant::now() + std::time::Duration::from_secs(3);
                while std::time::Instant::now() < dl {
                    if InputInject::phase() >= 2 {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(16));
                }
                // 再等 up 被消费（回到 idle）
                let dl2 = std::time::Instant::now() + std::time::Duration::from_secs(3);
                while std::time::Instant::now() < dl2 {
                    if InputInject::pending() == 0 {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(16));
                }
                if i + 1 < times {
                    std::thread::sleep(std::time::Duration::from_millis(gap));
                }
            }
            return Ok(CommandResponse::Injected { x, y, done: InputInject::pending() == 0 });
        }

        Command::ClickTraining { command_id, phase, instance_index } => {
            use crate::il2cpp::hook::umamusume::ObjDump;
            let ph = phase.unwrap_or_else(|| "decide".to_owned());
            let ph_for_closure = ph.clone();
            let idx = instance_index.unwrap_or(0);
            let result = UiQueue::run_on_main(move || {
                let Ok(image) = crate::il2cpp::symbols::get_assembly_image(c"umamusume") else {
                    return Err("umamusume 程序集不可用".to_owned());
                };
                let klass = ObjDump::class_by_name(
                    image,
                    "Gallop",
                    "AbstractPartsSingleModeMainViewTrainingFooter",
                );
                if klass.is_null() {
                    return Err("训练 footer 类不存在（不在训练面板？）".to_owned());
                }
                let instances = ObjDump::all_instances(klass);
                let Some(&footer) = instances.get(idx) else {
                    return Err(format!(
                        "训练 footer 实例 #{idx} 不存在（共 {} 个）",
                        instances.len()
                    ));
                };
                ObjDump::click_training(footer, command_id, &ph_for_closure)
            });
            return Ok(match result {
                Some(Ok(ret)) => CommandResponse::Called {
                    method: format!("ClickTraining({command_id}, {ph})"),
                    result: ret,
                },
                Some(Err(message)) => CommandResponse::error(message),
                None => CommandResponse::error("main thread timeout".to_owned()),
            });
        }

        Command::CallMethod { class, method, namespace, instance_index, args } => {
            use crate::il2cpp::hook::umamusume::ObjDump;
            let ns = namespace.unwrap_or_else(|| "Gallop".to_owned());
            let idx = instance_index.unwrap_or(0);
            let int_args = args.unwrap_or_default();
            let method_name = method.clone();
            let result = UiQueue::run_on_main(move || {
                let Ok(image) = crate::il2cpp::symbols::get_assembly_image(c"umamusume") else {
                    return Err("umamusume 程序集不可用".to_owned());
                };
                let klass = ObjDump::class_by_name(image, &ns, &class);
                if klass.is_null() {
                    return Err(format!("class {ns}.{class} not found"));
                }
                let instances = ObjDump::all_instances(klass);
                let Some(target) = instances.get(idx).copied() else {
                    return Err(format!("instance #{idx} not found ({} total)", instances.len()));
                };
                ObjDump::call_method(klass, target, &method_name, &int_args)
            });
            return Ok(match result {
                Some(Ok(ret)) => CommandResponse::Called { method: method.clone(), result: ret },
                Some(Err(message)) => CommandResponse::error(message),
                None => CommandResponse::error("main thread timeout".to_owned()),
            });
        }

        Command::ChoiceReward => {
            use crate::il2cpp::hook::umamusume::{ChoiceReward, HttpResponseProbe};
            let decoded = UiQueue::run_on_main(|| {
                let Some(root) = HttpResponseProbe::find_response_with("choice_reward_array").map(|(_, r)| r)
                else {
                    return Vec::new();
                };
                ChoiceReward::decode(&root)
            })
            .unwrap_or_default();
            if decoded.is_empty() {
                return Ok(CommandResponse::error(
                    "buffer 里没有 choice_reward_array（该响应只在选择结算后出现）".to_owned(),
                ));
            }
            return Ok(CommandResponse::Choice {
                options: decoded
                    .into_iter()
                    .map(|o| ChoiceOption {
                        index: o.index,
                        gains: o
                            .gains
                            .into_iter()
                            .map(|g| ChoiceGain {
                                kind: g.kind,
                                text: g.text,
                                value: g.value,
                                target: g.target,
                            })
                            .collect(),
                    })
                    .collect(),
            });
        }

        Command::TrainingParams => {
            use crate::il2cpp::hook::umamusume::ObjDump;
            let items = UiQueue::run_on_main(|| {
                match crate::il2cpp::symbols::get_assembly_image(c"umamusume") {
                    Ok(image) => ObjDump::training_params(image),
                    Err(_) => Vec::new(),
                }
            })
            .unwrap_or_default();
            return Ok(CommandResponse::Training {
                items: items
                    .into_iter()
                    .map(|it| TrainingItemInfo {
                        command_id: it.command_id,
                        address: it.address,
                        has_info: it.has_info,
                        info_class: it.info_class,
                        param_type: it.param_type,
                        failure_rate: it.failure_rate,
                        horse_count: it.horse_count,
                        tips_count: it.tips_count,
                        soul_count: it.soul_count,
                        value_class: it.value_class,
                        value_fields: it
                            .value_fields
                            .into_iter()
                            .map(|f| DumpField {
                                name: f.name,
                                offset: f.offset,
                                type_name: f.type_name,
                                value: f.value,
                            })
                            .collect(),
                        param_entries: it
                            .param_entries
                            .into_iter()
                            .map(|e| ParamEntry {
                                parameter_type: e.parameter_type,
                                class: e.class,
                                address: e.address,
                                value: e.value,
                                value_decrypted: e.value_decrypted,
                                bonus: e.bonus,
                                bonus_decrypted: e.bonus_decrypted,
                            })
                            .collect(),
                        fields: it
                            .fields
                            .into_iter()
                            .map(|f| DumpField {
                                name: f.name,
                                offset: f.offset,
                                type_name: f.type_name,
                                value: f.value,
                            })
                            .collect(),
                    })
                    .collect(),
            });
        }

        Command::DumpClass { class, namespace, instance, all } => {
            use crate::il2cpp::hook::umamusume::ObjDump;
            let ns = namespace.unwrap_or_else(|| "Gallop".to_owned());
            let want_instance = instance.unwrap_or(true);
            let want_all = all.unwrap_or(false);
            let class_for_job = class.clone();
            let ns_for_job = ns.clone();

            // 所有 il2cpp 调用都在主线程执行
            let dump = UiQueue::run_on_main(move || {
                // 类可能在别的程序集里（如 CodeStage.AntiCheat），逐个尝试
                let assemblies: [&std::ffi::CStr; 8] = [
                    c"umamusume",
                    c"mscorlib",
                    c"CodeStage.AntiCheat",
                    c"Assembly-CSharp",
                    c"UnityEngine.UI",
                    c"UnityEngine.CoreModule",
                    c"UnityEngine.UIModule",
                    c"Plugins",
                ];
                let mut klass = std::ptr::null_mut();
                let mut used_assembly = String::new();
                for asm in assemblies {
                    let Ok(image) = crate::il2cpp::symbols::get_assembly_image(asm) else {
                        continue;
                    };
                    let k = ObjDump::class_by_name(image, &ns_for_job, &class_for_job);
                    if !k.is_null() {
                        klass = k;
                        used_assembly = asm.to_string_lossy().to_string();
                        break;
                    }
                }
                if klass.is_null() {
                    return DumpOutcome::Error(format!("class {ns_for_job}.{class_for_job} not found"));
                }
                let _ = used_assembly;
                let parent = ObjDump::parent_class_name(klass);
                let to_entries = |fields: Vec<crate::il2cpp::hook::umamusume::ObjDump::FieldDump>| {
                    fields
                        .into_iter()
                        .map(|f| DumpField {
                            name: f.name,
                            offset: f.offset,
                            type_name: f.type_name,
                            value: f.value,
                        })
                        .collect::<Vec<_>>()
                };

                if want_all {
                    let instances = ObjDump::all_instances(klass);
                    return DumpOutcome::All(
                        parent,
                        instances
                            .into_iter()
                            .map(|inst| DumpInstance {
                                address: inst as usize,
                                fields: to_entries(ObjDump::dump_fields(klass, inst)),
                            })
                            .collect(),
                    );
                }

                let obj = if want_instance {
                    ObjDump::first_instance(klass)
                } else {
                    std::ptr::null_mut()
                };
                DumpOutcome::One(parent, !obj.is_null(), to_entries(ObjDump::dump_fields(klass, obj)))
            });

            return Ok(match dump {
                Some(DumpOutcome::Error(message)) => CommandResponse::error(message),
                Some(DumpOutcome::All(parent, instances)) => CommandResponse::DumpAll {
                    class: class.clone(),
                    parent,
                    instances,
                },
                Some(DumpOutcome::One(parent, has_instance, fields)) => CommandResponse::Dump {
                    class: class.clone(),
                    parent,
                    has_instance,
                    fields,
                },
                None => CommandResponse::error("main thread timeout".to_owned()),
            });
        }

        Command::HttpBody { index, max_bytes } => {
            use crate::il2cpp::hook::umamusume::HttpResponseProbe;
            let (count, idx, data) = HttpResponseProbe::body_at(index);
            let limit = max_bytes.unwrap_or(262144).min(data.len());
            let hex: String = data[..limit]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            return Ok(CommandResponse::Body {
                count,
                index: idx,
                len: data.len(),
                truncated: limit < data.len(),
                hex,
            });
        }

        Command::SingleModeState => {
            use crate::il2cpp::hook::umamusume::{HttpResponseProbe, MpDecode};
            let Some(root) = HttpResponseProbe::single_mode_state() else {
                return Ok(CommandResponse::error("no single_mode response in buffer".to_owned()));
            };
            // chara_info 可能直接挂在 data 下（回合增量），也可能在 single_mode_load_common 里
            let ci = root
                .path(&["data", "chara_info"])
                .or_else(|| root.path(&["data", "single_mode_load_common", "chara_info"]));
            let field = |name: &str| -> Option<i64> { ci.and_then(|c| c.get(name)).and_then(|v| v.as_i64()) };
            let mut extra: Vec<(String, i64)> = Vec::new();
            if let Some(MpDecode::Mp::Map(entries)) = ci {
                for (k, v) in entries {
                    if let (Some(key), Some(num)) = (k.as_str(), v.as_i64()) {
                        if !matches!(
                            key,
                            "speed" | "stamina" | "power" | "wiz" | "guts" | "vital"
                                | "max_speed" | "max_stamina" | "max_power" | "max_wiz" | "max_guts"
                                | "turn" | "skill_point" | "motivation" | "fans"
                        ) {
                            continue;
                        }
                        extra.push((key.to_string(), num));
                    }
                }
            }
            let _ = extra;
            return Ok(CommandResponse::State {
                chara_id: field("single_mode_chara_id").map(|v| v as i32),
                card_id: field("card_id").map(|v| v as i32),
                turn: field("turn").map(|v| v as i32),
                speed: field("speed").map(|v| v as i32),
                stamina: field("stamina").map(|v| v as i32),
                power: field("power").map(|v| v as i32),
                wiz: field("wiz").map(|v| v as i32),
                guts: field("guts").map(|v| v as i32),
                vital: field("vital").map(|v| v as i32),
                max_speed: field("max_speed").map(|v| v as i32),
                max_stamina: field("max_stamina").map(|v| v as i32),
                max_power: field("max_power").map(|v| v as i32),
                max_wiz: field("max_wiz").map(|v| v as i32),
                max_guts: field("max_guts").map(|v| v as i32),
                skill_point: field("skill_point").map(|v| v as i32),
                motivation: field("motivation").map(|v| v as i32),
                fans: field("fans").map(|v| v as i32),
            });
        }

        Command::StepReport => {
            let rows = UiQueue::run_on_main(UiClicker::step_report).unwrap_or_default();
            return Ok(CommandResponse::Steps {
                steps: rows
                    .into_iter()
                    .map(|(target, current, name, path, listeners)| StepInfo {
                        target_step: target,
                        current_step: current,
                        next_button: name,
                        path,
                        listeners,
                    })
                    .collect(),
            });
        }

        Command::ClickStepNext { settle_ms } => {
            let (_before_count, before_hash) = UiQueue::run_on_main(UiClicker::signature).unwrap_or((0, 0));
            let clicked = UiQueue::run_on_main(UiClicker::click_step_next);
            let clicked = match clicked {
                Some(Ok(name)) => name,
                Some(Err(message)) => return Ok(CommandResponse::error(message)),
                None => return Ok(CommandResponse::error("main thread timeout".to_owned())),
            };
            let budget = settle_ms.unwrap_or(15000);
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(budget);
            let mut waited = 0u64;
            let mut settled = false;
            let mut last_hash = before_hash;
            let mut changed = false;
            while std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(150));
                waited += 150;
                let Some((count, hash)) = UiQueue::run_on_main(UiClicker::signature) else {
                    continue;
                };
                if hash == before_hash {
                    continue;
                }
                if changed && hash == last_hash {
                    settled = true;
                    let steps = UiQueue::run_on_main(UiClicker::real_step_name).flatten();
                    return Ok(CommandResponse::StepClicked {
                        button: clicked,
                        settled,
                        waited_ms: waited,
                        step: steps,
                        count,
                        hash,
                    });
                }
                changed = true;
                last_hash = hash;
            }
            let (count, hash) = UiQueue::run_on_main(UiClicker::signature).unwrap_or((0, 0));
            let step = UiQueue::run_on_main(UiClicker::real_step_name).flatten();
            return Ok(CommandResponse::StepClicked {
                button: clicked,
                settled,
                waited_ms: waited,
                step,
                count,
                hash,
            });
        }

        Command::CurrentView => {
            let views = UiQueue::run_on_main(UiClicker::current_views).unwrap_or_default();
            let steps = UiQueue::run_on_main(UiClicker::current_steps).unwrap_or_default();
            let real_step = UiQueue::run_on_main(UiClicker::real_step_name).flatten();
            let (count, hash) = UiQueue::run_on_main(UiClicker::signature).unwrap_or((0, 0));
            return Ok(CommandResponse::View {
                view: views.first().map(|(name, _)| name.clone()),
                step: real_step.clone().or_else(|| steps.first().map(|(name, _)| name.clone())),
                views: views
                    .into_iter()
                    .map(|(name, amount)| ViewCount { name, count: amount })
                    .collect(),
                steps: steps
                    .into_iter()
                    .map(|(name, amount)| ViewCount { name, count: amount })
                    .collect(),
                count,
                hash,
            });
        }

        Command::ClickButton { name, path, index, label, settle_ms, pick, path_contains, address, mode } => {
            let probe = {
                let name = name.clone();
                let path = path.clone();
                let label = label.clone();
                let path_contains = path_contains.clone();
                UiQueue::run_on_main(move || {
                    UiClicker::candidates(
                        name.as_deref(),
                        path.as_deref(),
                        index,
                        label.as_deref(),
                        path_contains.as_deref(),
                        address,
                    )
                })
                .unwrap_or_default()
            };
            if probe.len() > 1 && pick.is_none() {
                return Ok(CommandResponse::Ambiguous {
                    candidates: probe
                        .into_iter()
                        .map(|b| ButtonEntry {
                            index: b.index,
                            label: b.label.clone(),
                            name: b.name.clone(),
                            path: b.path.clone(),
                            interactable: b.interactable,
                            listeners: b.listeners,
                            alpha: b.alpha,
                            pos: b.pos,
                            class: b.class,
                            address: b.address,
                        })
                        .collect(),
                });
            }

            let outcome = UiQueue::run_on_main(move || {
                let (before_count, before_hash) = UiClicker::signature();
                let result = UiClicker::click_by(
                    name.as_deref(),
                    path.as_deref(),
                    index,
                    label.as_deref(),
                    path_contains.as_deref(),
                    address,
                    pick.as_deref(),
                    mode.as_deref(),
                )
                .map(|info| {
                    let (after_count, after_hash) = UiClicker::signature();
                    ClickOutcome {
                        index: info.index,
                        name: info.name,
                        path: info.path,
                        before_count,
                        before_hash,
                        after_count,
                        after_hash,
                    }
                });
                result
            });
            let mut outcome = match outcome {
                Some(Ok(v)) => v,
                Some(Err(message)) => return Ok(CommandResponse::error(message)),
                None => return Ok(CommandResponse::error("main thread timeout".to_owned())),
            };

            let budget_ms = settle_ms.unwrap_or(1500);
            let mut waited_ms: u64 = 0;
            let mut settled = false;
            if budget_ms > 0 {
                let deadline = std::time::Instant::now() + std::time::Duration::from_millis(budget_ms);
                let before_hash = outcome.before_hash;
                let mut last_hash = outcome.after_hash;
                let mut changed = false;
                let mut stable = 0u32;
                while std::time::Instant::now() < deadline {
                    std::thread::sleep(std::time::Duration::from_millis(120));
                    waited_ms += 120;
                    let Some((count, hash)) = UiQueue::run_on_main(UiClicker::signature) else {
                        continue;
                    };
                    outcome.after_count = count;
                    outcome.after_hash = hash;
                    if hash == before_hash {
                        continue;
                    }
                    // 界面确实变了：等它连续两次不再变动才算落定。
                    if changed && hash == last_hash {
                        stable += 1;
                        if stable >= 2 {
                            settled = true;
                            break;
                        }
                    } else {
                        changed = true;
                        stable = 0;
                        last_hash = hash;
                    }
                }
            }

            return Ok(CommandResponse::Clicked {
                index: outcome.index,
                name: outcome.name,
                path: outcome.path,
                before: UiSignature { count: outcome.before_count, hash: outcome.before_hash },
                after: UiSignature { count: outcome.after_count, hash: outcome.after_hash },
                settled,
                waited_ms,
                view: UiQueue::run_on_main(UiClicker::current_view).flatten(),
            });
        }
    }

    Ok(CommandResponse::Ok)
}

struct Headers<'a> {
    headers: &'a [Header]
}

impl<'a> Headers<'a> {
    fn get(&self, name: &'static str) -> Option<&'a str> {
        for header in self.headers {
            if header.field.equiv(name) {
                return Some(header.value.as_str());
            }
        }
    
        None
    }
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Command {
    StoryGotoBlock {
        block_id: i32,
        #[serde(default)]
        incremental: bool
    },
    ReloadLocalizedData,
    SoftReset {
        exec: bool
    },
    DateChange,
    ListButtons,
    ButtonsSignature,
    CurrentView,
    /// 单独查询按钮清单，可选包含未激活对象
    ListAll,
    /// 诊断：列出育成各 Step 实例的 target/current/_nextButton
    StepReport,
    /// 内存中的响应体：index 省略取最新；max_bytes 限制返回长度（hex）
    HttpBody {
        #[serde(default)]
        index: Option<usize>,
        #[serde(default)]
        max_bytes: Option<usize>
    },
    /// 育成状态数值（插件内部解析 MessagePack，不写盘）
    SingleModeState,
    /// 事件选择支及其收益（插件内解码为可读文本）
    ChoiceReward,
    /// 训练面板 5 个训练项的 TurnInfo（游戏算好的加值载体，直接读内存）
    TrainingParams,
    /// 调用委托（Action<T> 的 Invoke）：address 为委托对象地址
    InvokeDelegate {
        address: usize,
        #[serde(default)]
        args: Option<Vec<i32>>
    },
    /// 直接调委托的 method_ptr（绕过 Invoke 包装）
    CallDelegateRaw {
        address: usize,
        arg: i32
    },
    /// 用游戏自己的 meta 索引查逻辑路径 -> bundle hash
    LookupHash {
        name: String
    },
    /// UI 元素的屏幕像素坐标（用于 InjectClick）
    ScreenPos {
        /// 按钮对象地址（ListButtons 返回的 address）
        address: usize
    },
    /// 注入一次鼠标点击（屏幕像素坐标），由游戏自己的 InputModule 处理
    InjectClick {
        x: i32,
        y: i32
    },
    /// 按地址+偏移写 Int32（用于直接驱动选中项，谨慎使用）
    WriteInt {
        address: usize,
        offset: usize,
        value: i32
    },
    /// 按地址+偏移读 Int32（验证字段语义）
    ReadInt {
        address: usize,
        offset: usize
    },
    /// 按对象地址 dump（跨请求稳定的引用，用于未知类型）
    DumpAddress {
        address: usize,
        #[serde(default)]
        read_values: Option<bool>
    },
    /// 直接调用方法（绕过 UnityEvent）：class + method + 可选 int 参数
    CallMethod {
        class: String,
        method: String,
        #[serde(default)]
        namespace: Option<String>,
        /// 指定第几个场景实例（默认 0）
        #[serde(default)]
        instance_index: Option<usize>,
        #[serde(default)]
        args: Option<Vec<i32>>
    },
    /// 训练按钮（坐标点击版）：找到 commandId 对应的训练项按钮，
    /// 换算屏幕坐标后走真实触摸注入（等价真人点击，不碰 il2cpp invoke）。
    ClickTrainingAt {
        /// 训练项 commandId（101 速度 / 105 / 102 / 103 / 106）
        command_id: i32,
        /// 点击次数：1 = 选中，2 = 选中后再次点击执行（默认 1）
        #[serde(default)]
        times: Option<u32>,
        /// 两次点击之间的等待毫秒（默认 900）
        #[serde(default)]
        gap_ms: Option<u64>
    },
    /// 训练按钮：对指定 commandId 执行 select / enter / decide / force_decide
    ClickTraining {
        /// 训练项 commandId（101 速度 / 105 / 102 / 103 / 106）
        command_id: i32,
        /// select = 第一次点击（选中并置 IsApprovalDecide）
        /// decide = 第二次点击（走 OnDecideTrainingFooterItem）
        /// force_decide = 强制置 IsApprovalDecide 后执行
        #[serde(default)]
        phase: Option<String>,
        /// 多个 footer 实例时选第几个（默认 0）
        #[serde(default)]
        instance_index: Option<usize>
    },
    /// 查询 Unity 的 Screen 尺寸与 Canvas 缩放（用于坐标换算校准）
    ScreenSize,
    /// 诊断：查 EventSystem 当前实例与输入模块状态
    EventSystemInfo,
    /// 诊断：dump 指定类的字段（可选读场景实例的值）
    DumpClass {
        /// 类名（默认命名空间 Gallop）
        #[serde(default)]
        class: String,
        #[serde(default)]
        namespace: Option<String>,
        /// true 时尝试从场景取第一个实例并读出字段值
        #[serde(default)]
        instance: Option<bool>,
        /// true 时 dump 场景里该类型的全部实例
        #[serde(default)]
        all: Option<bool>
    },
    /// 点当前育成步骤的「下一步」（读 step._nextButton，不依赖控件名）
    ClickStepNext {
        #[serde(default)]
        settle_ms: Option<u64>
    },
    ClickButton {
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        index: Option<usize>,
        /// 点击后等待界面稳定的上限（毫秒）。给 0 表示只做一次即时采样。
        #[serde(default)]
        settle_ms: Option<u64>,
        /// 重名时的取用策略：first / last。缺省则返回候选列表并拒绝点击。
        #[serde(default)]
        pick: Option<String>,
        /// 用层级路径片段进一步消歧，例如 "StepCardSelect"
        #[serde(default)]
        path_contains: Option<String>,
        /// 按对象地址精确定位（跨请求稳定）
        #[serde(default)]
        address: Option<usize>,
        /// 点击方式："onclick"（默认，触发 UnityEvent.onClick）
        /// 或 "pointer"（调用 ButtonCommon.OnPointerClick，覆盖 Toggle/选中类按钮）
        #[serde(default)]
        mode: Option<String>
    }
}

#[derive(Serialize)]
#[serde(tag = "type")]
enum CommandResponse {
    Ok,

    Error {
        message: Option<String>
    },

    HelloWorld {
        message: &'static str
    },

    Buttons {
        count: usize,
        labels: Vec<String>,
        buttons: Vec<ButtonEntry>
    },

    Signature {
        count: usize,
        hash: u64
    },

    Clicked {
        index: usize,
        name: String,
        path: String,
        before: UiSignature,
        after: UiSignature,
        settled: bool,
        waited_ms: u64,
        view: Option<String>
    },

    Ambiguous {
        candidates: Vec<ButtonEntry>
    },

    Steps {
        steps: Vec<StepInfo>
    },

    Body {
        count: usize,
        index: usize,
        len: usize,
        truncated: bool,
        hex: String
    },

    Training {
        items: Vec<TrainingItemInfo>
    },

    Choice {
        options: Vec<ChoiceOption>
    },

    Hash {
        name: String,
        hash: String
    },

    Screen {
        x: f32,
        y: f32
    },

    Injected {
        x: i32,
        y: i32,
        done: bool
    },

    IntValue {
        address: usize,
        offset: usize,
        value: i32
    },

    Called {
        method: String,
        result: String
    },

    DumpAll {
        class: String,
        parent: String,
        instances: Vec<DumpInstance>
    },

    Dump {
        class: String,
        parent: String,
        has_instance: bool,
        fields: Vec<DumpField>
    },

    State {
        chara_id: Option<i32>,
        card_id: Option<i32>,
        turn: Option<i32>,
        speed: Option<i32>,
        stamina: Option<i32>,
        power: Option<i32>,
        wiz: Option<i32>,
        guts: Option<i32>,
        vital: Option<i32>,
        max_speed: Option<i32>,
        max_stamina: Option<i32>,
        max_power: Option<i32>,
        max_wiz: Option<i32>,
        max_guts: Option<i32>,
        skill_point: Option<i32>,
        motivation: Option<i32>,
        fans: Option<i32>
    },

    StepClicked {
        button: String,
        settled: bool,
        waited_ms: u64,
        step: Option<String>,
        count: usize,
        hash: u64
    },

    View {
        view: Option<String>,
        step: Option<String>,
        views: Vec<ViewCount>,
        steps: Vec<ViewCount>,
        count: usize,
        hash: u64
    }
}

#[derive(Serialize)]
pub struct ButtonEntry {
    index: usize,
    label: String,
    name: String,
    path: String,
    interactable: bool,
    listeners: usize,
    alpha: f32,
    pos: [f32; 3],
    class: String,
    address: usize
}

#[derive(Serialize)]
pub struct UiSignature {
    count: usize,
    hash: u64
}

impl CommandResponse {
    fn error(message: impl Into<Option<String>>) -> Self {
        Self::Error { message: message.into() }
    }
}