# 赛马娘 UI / IPC 自动化地图

> 本文档记录通过 Hachimi IPC（`POST http://127.0.0.1:50433/`）驱动游戏 UI 的实测结果。
> 所有条目都来自本机 Windows Steam 版实测，标注 ✅ 的为已验证，⚠️ 的为部分验证或存在限制，❓ 的为待确认。
> **新发现一律追加到第 6 节，不要改写历史结论；结论被推翻时在该条下补"更正"。**

---

## 1. IPC 命令一览

| 命令 | 参数 | 返回 | 说明 |
|---|---|---|---|
| `ListButtons` | — | `{count, labels[], buttons[{index,label,name,path,interactable,listeners,alpha,pos}]}` | 只列**激活**（`includeInactive=false`）的 ButtonCommon |
| `ListAll` | — | 同上 | 含未激活对象，用于排查隐藏 UI（数量通常是激活态的 4–8 倍） |
| `CurrentView` | — | `{view, step, views[], steps[], count, hash}` | `view` 取路径里出现最多的 `*View(Clone)`/`*Dialog*(Clone)`；`step` 目前由 `_stepUIRoot` 推断，**不可靠**，以 `StepReport` 为准 |
| `StepReport` | — | `{steps[{target_step,current_step,next_button,path,listeners}]}` | 育成开局四个 Step 实例的真值，`target_step == current_step` 的那个才是当前步骤 |
| `ClickButton` | `label` / `name` / `path` / `index` / `path_contains` / `pick` / `mode` / `settle_ms` | `Clicked{index,name,path,before,after,settled,waited_ms,view}` / `Ambiguous{candidates}` / `Error` | 定位优先级 `label > name > path > index`，其余为附加过滤 |
| `ClickStepNext` | `settle_ms` | `StepClicked{button,settled,waited_ms,step,count,hash}` | 点当前育成步骤的 `_nextButton`（不依赖控件名），**推进育成流程用这个** |
| `ButtonsSignature` | — | `{count,hash}` | 按钮集合指纹，用于判断界面是否变化 |
| `DateChange` | — | `Ok` | 调 `Gallop.DateChange.ExecuteDateChangeProcess` |

`ClickButton` 的 `mode`：

- `onclick`（默认）—— `UnityEvent.onClick.Invoke()`，走按钮注册的监听器
- `pointer` —— 构造 `PointerEventData(EventSystem.current)`（`pointerId=-1`），依次调 `OnPointerDown → OnPointerUp → OnPointerClick`

`settle_ms` 语义：点击后轮询 `ButtonsSignature`，**必须先观测到 hash 与点击前不同**，之后连续两次采样不变才 `settled=true`；超时未变化返回 `settled=false`。默认 1500ms。

**index 稳定性**：`ListButtons` 的 index 按 `path` 字典序重排后编号，跨请求一致 ✅。但 **path 完全相同的控件（如训练面板 5 个训练项）排序不可靠**，此时用 `pos[0]`（世界 x）区分。

---

## 2. 界面流转（已验证路径）

```
TitleView ──StartButton──▶ HomeView ──育成训练(HomeTrainingButton)──▶ SingleModeStartView
                                                                          │
        ┌─────────────────────────────────────────────────────────────────┘
        │  CurrentStep: 0 → 1 → 2 → 3   （每次 ClickStepNext）
        ▼
 RouteSelect(0) 剧本选择 → CardSelect(1) 角色卡 → SuccessionSelect(2) 继承 → EquipSelect(3) 支援卡编成
        │
        └──ObjectSwitchButton（=育成开始）──▶ DialogSingleModeStartConfirmEntrySelectMode
                                                   │ ButtonRight (onclick)
                                                   ▼
                                      DialogSingleModeStartConfirmEntry
                                                   │ ButtonCenter
                                                   ▼
                                    StoryView（开场剧情；SkipButton / ButtonCenter / CheckScreenTap）
                                                   │
                                                   ▼
                            SingleModeMainView ──TrainingButton──▶ SingleModeMainViewTrainingFooterItem
```

✅ 全链路实测通过，育成已实际开局。

---

## 3. 各界面按钮清单

### 3.1 TitleView（标题）— 13 个按钮，7 个唯一 label

| label | name | 备注 |
|---|---|---|
| 开始 | `StartButton` | ✅ 点击进入主页，13→27 按钮 |
| 菜单 | `MenuButton` | ✅ 打开菜单 |
| 玩家ID | `ViewerIdButton` | |
| 侧边栏 | `0_Button_Menu` 等 | |
| 显示方向 / 窗口置顶 / 最大化 | `DisplayOrientationButton` / `TopmostButton` / `MaximizeWindowButton` | Steam 版专用 |

### 3.2 HomeView（主页）— 80 个激活按钮

底栏 5 个入口，`name` 全部是 `FooterButtonBase(Clone)`，**必须按直接父节点判定语义**（精确段比对，不可用 contains）：

| 父节点 | label | 含义 |
|---|---|---|
| `CharacterRoot` | 角色页 | 角色列表入口 |
| `GachaRoot` | 抽卡页 | 抽卡入口 |
| `MyPageRoot` | 主页 | 主页 |
| `RaceRoot` | 赛事页 | 赛事入口 |
| `StoryRoot` | 剧情页 | 剧情入口 |

其他关键按钮：

| label | name | 备注 |
|---|---|---|
| 育成训练 | `HomeTrainingButton` | ✅ 进入育成开局流程 |
| 返回 | `BackButton` | ✅ 通用返回，106→79 按钮 |
| 队伍评级 | `TeamRankButton` | |
| 充值 ×3 | `utx_btn_plus_00` | 宝石 / RP / TP |
| 菜单 | `0_Button_Menu` | ⚠️ 侧边栏图标，onClick 与 pointer 均无效果 |

### 3.3 RouteSelect（剧本选择）— Step 0

| label | name | 备注 |
|---|---|---|
| 下一步（下项） | `NextButton` | ✅ 经 `ClickStepNext` 点击有效；path `OverSafeAreaContentsRoot/SingleModeStartStepRouteSelect(Clone)/NextButton` |
| 左/右箭头 | `LeftArrow` / `RightArrow` | 切换剧本 |
| 剧本一览 | `ScenarioListButton` | |
| 详情 | `DetailButton` | |
| 剧本提示 | `ScenarioTipsButton` | |
| 训练师技能 | `Button` | `PartsTrainerSkillMiniButton` |
| 适性辅助 / 继承生成 / 活动 | `RaceFitAssistButton` / `GenerateSuccessionOnlyButton` / `CampaignButton` | |

### 3.4 CardSelect（角色卡选择）— Step 1

| 控件 | 备注 |
|---|---|
| `CharacterButtonCard` ×25 | 角色卡，同名同 path，**只能按 index/pos 区分**；onClick 点击后按钮集合不变（选中态不改结构） |
| `CharacterButtonCard (1)`～`(4)` | 卡片内子按钮 |
| `SortButton` / `UpDownButton` | 排序 / 升降序 |
| `ButtonS00` | 名字筛选 |
| `CharaTouch` | 角色触摸区 |
| `NextButton` | Step 1 的下项，path `ContentsRoot/StepRoot/SingleModeStartStepCardSelect(Clone)/NextButton` |

### 3.5 SuccessionSelect（继承）— Step 2

| 控件 | 备注 |
|---|---|
| `CharaTouch` | 角色触摸区 |
| `NextButton` | path `.../PartsSingleModeStartSuccessionSelect/ContentsRoot/BottomListSmall/NextButton`，✅ `ClickStepNext` 有效 |
| `NextButton`（L=0） | `PartsSingleModeStartSuccessionDetail` 内，未绑定回调，勿用 |

### 3.6 EquipSelect（支援卡编成）— Step 3

| label | name | 备注 |
|---|---|---|
| （育成开始） | `ObjectSwitchButton` | ✅ 实际是"育成开始"，弹出开局确认框；也是该 Step 的 `_nextButton`（游戏自身如此绑定） |
| 效果一览 | `ButtonM01` | ✅ 点击打开 `DialogSupportCardDeckEffectList` |
| 左/右箭头 | `LeftArrow` / `RightArrow` | 切换支援卡组 |
| 自动编队 / 重置 | `AutoButton` / `ResetButton` ×10 | 每个卡组项各一套 |
| 卡组名编辑 | `DeckNameEditButton` ×10 | |
| 租借卡组 | `RentalDeckSelectButton` | |

### 3.7 开局确认对话框

两层：

1. `DialogSingleModeStartConfirmEntrySelectMode`（16 个按钮，全部是只读展示：角色 / 继承 / 支援卡卡片）
2. `DialogSingleModeStartConfirmEntry`（14 个）

确认按钮是 `DialogCommon` 的**通用 Footer 按钮**，不是业务命名：

| label | name | path 片段 | 备注 |
|---|---|---|---|
| — | `ButtonRight` | `DialogCommon(Clone)/Mask/CircleMask/ContentsRoot/Big/Base/Footer/Buttons/ButtonRight` | ✅ `onclick` 有效（右手边=确定） |
| — | `ButtonLeft` | 同上 `ButtonLeft` | 取消 |
| — | `ButtonCenter` | 同上 `ButtonCenter` | ✅ 用于推进剧情中的提示框 |

⚠️ 同一套 Footer 按钮在 `DialogCommonLandscapeMode(Clone)` 下也存在但 `listeners=0`，**必须用 `path_contains` 限定到 `DialogCommon(Clone)`**。

⚠️ 时序：对话框刚弹出时点击可能无效，等待其动画结束（约 1–3 秒）再点。

### 3.8 StoryView（剧情）

| label | name | 备注 |
|---|---|---|
| 跳过 | `SkipButton` | ✅ 跳过剧情 |
| 触摸 | `TouchSprite` | 点击继续 |
| — | `CheckScreenTap` | 点击屏幕继续 |
| — | `StoryAutoHighSpeedButton` | 高速自动播放 |
| — | `ButtonCenter` | 剧情中的通用提示框确认 |

### 3.9 SingleModeMainView（育成主界面）

| label | name | 备注 |
|---|---|---|
| 育成训练 | `TrainingButton` | ✅ 打开训练面板 |
| 休息 | `HolidayButton` | |
| 比赛 | `RaceButton` | |
| 外出 | `OutingButton` | |
| 医院 | `HospitalButton` | |
| 技能 | `SkillButton` | |
| 详情 | `DetailBuitton`（注意拼写） | |
| — | `AdviceButton` | |
| — | `AutoPlayButton` | 游戏自带自动育成 |
| — | `SingleModeMainViewMotivationButton` | 干劲 |
| — | `OBJ_mc_turncounter01` | 回合计数，可用于读当前回合 |

### 3.10 训练面板（SingleModeMainViewTrainingFooterItem）

5 个训练项，控件名全部为 `Button`，path 完全一致，靠 `pos[0]` 区分横向位置：

| index 相对 | pos[0] | 推测 |
|---|---|---|
| 最左 | 1.99 | 速度 |
| — | 0.99 | 耐力 |
| 中 | 0.00 | 力量 |
| — | −0.99 | 根性 |
| 最右 | −1.99 | 智力 |

（左右顺序待用游戏内文案核对 ❓）

⚠️ **`onclick` 与 `pointer` 两种模式点击均无效**（返回成功、不抛异常、界面不变）。与遮罩/菜单图标同类，交互不经过 `ButtonCommon.onClick`。

---

## 4. 点击机制与已知限制

### 4.1 能点动的（✅）

- View 级业务按钮：`StartButton`、`HomeTrainingButton`、`BackButton`、`MenuButton`
- 育成步骤的 `_nextButton`（经 `ClickStepNext`）
- `ObjectSwitchButton`、`ButtonM01`
- `DialogCommon` 的 `ButtonRight` / `ButtonCenter`（`onclick`，且需等动画结束）

### 4.2 点不动的（⚠️）

| 控件 | 现象 | 判断 |
|---|---|---|
| `InputBlock`（弹窗遮罩） | `listeners=0`，点击无反应 | 关闭逻辑在 Dialog 的"点击外部"判定，不在按钮上 |
| `0_Button_Menu`（侧边栏菜单图标） | `listeners=1`，onClick/pointer 均无效 | 交互不经过 ButtonCommon 回调 |
| 训练面板 5 个 `Button` | `listeners=1`，两种模式均无效 | 同上，疑似 `ISelectHandler` 或自定义 Pointer 处理 |
| `DialogCommonLandscapeMode` 下的 Footer 按钮 | `listeners=0` | 未使用的副本，勿选 |

### 4.3 环境限制

- **`PrintWindow` 抓后台窗口返回旧帧**，不能用于验证界面；提到前台会被其他窗口遮挡（QQ 等）。验证只能靠 `ButtonsSignature` / `CurrentView` / `StepReport`。
- **残留 View**：切换场景后旧 View 的对象可能仍留在场景里（`SingleModeStartView` 在回到主页后仍能被枚举到），会导致"当前界面"误判。判断当前界面优先用 `StepReport`，其次看 `views` 分布。
- GC 崩溃（`Collecting from unknown thread`）已修复：IPC 的 HTTP 线程不得直接调 il2cpp，必须经 `UiQueue::run_on_main` 投递到 `GameSystem_Update` 执行。

---

## 5. 待查清单

1. ~~训练面板 5 个训练项的组件实际类型~~ → 已确认：`ButtonCommon`，交互走 `SingleModeMainViewTrainingFooterItem.OnClickButton`，依赖 `_onClickButton`(0x48) 非空。待查：该字段在场景实例里是否为 null。
2. 训练项与被点后的确认流程（选择训练 → 确认 → 结算）需要哪些按钮。
3. ~~读育成状态~~ → 已解决：`SingleModeState`（内存解析 MessagePack）。~~训练加值~~ → 已解决：`TrainingParams`（读 TurnInfo）。仍缺：技能点 +11 的来源字段、`BonusParamIncDecInfoDic` 的 key=0 情况。
4. 事件选择（育成中随机事件的选项按钮）。
5. 比赛流程的按钮序列。
6. 关闭弹窗的统一手段（遮罩点击 / EventSystem 注入）。
7. 安卓端是否同样适用（`il2cpp_runtime_invoke` 路径未在安卓验证）。

---

## 6. 变更记录（新发现追加在此）

格式：`### YYYY-MM-DD 主题` + 结论 + 证据（命令 / 返回值 / 日志片段）。

### 2026-11-29 Android mods：两个坑已定位（时机 + 遍历），剩 SIGBUS

**坑一：加载时机（已解决）**

必须在 `on_hooking_finished` 之后、游戏开始加载资源之前加载 mod bundle。
放在 `LoadAsset_Internal` 里惰性加载 → 游戏原 bundle 已注册 → 同名加载抛
`Il2CppExceptionWrapper`（未捕获 → `abort`，Android 独有；Windows 不抛）。

```rust
// src/core/hachimi.rs: on_hooking_finished 末尾
hachimi_impl::on_hooking_finished(self);
crate::il2cpp::hook::UnityEngine_AssetBundleModule::AssetBundle::load_mods_once();
```

修好后：`[mods] 已加载 1 个 bundle，索引 1 个 asset`，进程稳定、不再 abort。

**坑二：LoadAsset 里遍历所有 mod bundle（已解决）**

不要在每个 `LoadAsset_Internal` 里对每个 mod bundle 都调一次原函数——
Android 上该调用很慢，几百次后主线程 8 秒无心跳（`[stall]`），整屏卡死。
改为**加载时用 `GetAllAssetNames()` 建「asset 名(小写) → bundle 指针」索引**，
`LoadAsset` 只查表，命中才调一次原函数。

**剩余问题：命中后 SIGBUS**

命中替换时（点 StartButton 加载 1017）崩：

```
signal 7 (SIGBUS), code 1 (BUS_ADRALN), fault addr 0xf983aa43fe35a783
最后日志：OnPointerClick btn=StartButton
```

即 `orig(mod_bundle, name, type_)` 返回/使用过程中出现对齐错误（野指针或类型不匹配）。
疑似：Android 上对「手动 `LoadFromFile` 加载的 bundle」调用 `LoadAsset` 得到的引用不可用，
需与 RanKaeder 的完整实现逐行对比（它可能有对 `AssetBundleRequest` / `GetResult` 的特殊处理）。

**设备状态**：已回滚 `libmain_orig.so`（6,728 原版 stub），游戏正常。

### 2026-11-28 ✅ mods 松散 AB 替换已跑通（关键在“每次现取”）

**结论先行**：不需要抢跑、不需要改 bundle 名、不需要 hook AssetBundleStream。
照着 `RanKaeder/Hachimi`（v0.32.0-mods）的写法就能工作。

**可用实现**（`src/il2cpp/hook/UnityEngine_AssetBundleModule/AssetBundle.rs`）：

```rust
// 1. 启动后（GameSystem_Update 第 120 帧）扫描 {data_dir}/mods 递归，
//    每个无扩展名文件用 AssetBundle.LoadFromFile 加载，
//    bundle 用 GCHandle 永久持有（MOD_HANDLES），并登记裸指针（MOD_BUNDLE_PTRS）。
// 2. LoadAsset_Internal hook：每次都遍历所有 mod bundle 现场尝试加载：
for bundle in MOD_BUNDLE_PTRS {
    let asset = orig(bundle, name, type_);
    if !asset.is_null() { return asset; }   // 命中即返回 mod 资源
}
// 3. 未命中 → 走原函数
```

实测日志：

```
[mods] 已加载 6 个 bundle，索引 6 个 asset
[mods] 命中 mod 资源
```

**为什么之前全部失败、这样就能成**：

| 我原来的做法 | 正确做法 | 后果差异 |
|---|---|---|
| 启动时建 `asset 名 → asset 指针` 索引 | **每次 LoadAsset 现场对 mod bundle 调 LoadAsset** | 索引在 meta/资源未就绪时建成空表；且 `GCHandle::clone()` 后原句柄被 Drop → 句柄释放、bundle 失效 → 卡死 |
| 命中索引直接返回缓存指针 | 由 Unity 现取，返回当前有效对象 | 无失效指针 |
| 加 `enable_bundles` 开关默认禁用 | 默认启用 | 之前根本没加载 |

**关键教训**：`GCHandle` 带 `Drop`，`clone()` 不是引用计数——复制后丢弃原值会 `gchandle_free`，bundle 随之失效。要长期持有必须把它移进全局容器（`Mutex<Vec<GCHandle>>`），索引里只存裸指针。

**目录**：Windows `<游戏目录>/hachimi/mods`；Android `/sdcard/Android/media/<包名>/hachimi/mods`（`game.data_dir.join("mods")`）。
**mod 文件要求**：从游戏解出的 AB 原件，无扩展名，文件名即对象名（如 `pfb_bdy1017_00`），可含子目录。

### 2026-11-28 游戏 AB 加载完整链路（含加密与嵌套结构）

**结构**（UnityPy 实测解密后的 `pfb_bdy1017_00` 包）：

```
UnityFS (BundleFile, flags=0x243，块信息+数据都 LZ4)
  └─ CAB-944c6c49e318a5b5fedcb0d484494ca3  (SerializedFile)
       GameObject×125, Transform×125, Mesh×1, Animator×1, Avatar×1,
       SkinnedMeshRenderer×1, MonoScript×1, MonoBehaviour×1, AssetBundle×1
       ← 没有 Material / Texture2D（材质纹理在其他 bundle，跨包依赖）
```

mod 的同类包是 2.2MB，CAB 里多 2 Material + 9 Texture2D（自包含）。

**磁盘加密**（对比同一文件 256 字节处）：

```
磁盘原始 : 61 78 f7 20 bf 79 b9 a2 49 3a a1 77 68 af 11 1c   ← 密文
umafs 解密: 00 15 01 00 80 37 00 00 80 ff ff ff 49 00 16      ← 明文
头部 256B 两种都是 "UnityFS..."（明文头是设计，客户端靠它识别格式）
```

**加载链路**（`_Cyan/Cyan/Loader/AssetLoader.cs` `LoadOne`，RVA 0x625E660）：

```csharp
string path = resolver.GetLocalPath(request+0x10, request+0x18);
if (request+0x28 != 0) {                        // 有解密器
    var s = new Cute.AssetBundle.AssetBundleStream(path, key);
    bundle = AssetBundle.LoadFromStream(s);     // ← 加密包走这里（实测主力路径）
} else {
    bundle = AssetBundle.LoadFromFile(path);    // 只有 Hachimi 自己的包和极少数走这里
}
handle+0x30 = bundle;
AssetHandle.CreateNameCache(bundle);
```

**解密实现**（`Cute.AssetBundle.AssetBundleStream`）：

```csharp
headerSize = 256;
keys: byte[] (+0x70, 88 字节) = baseKeys[11] × 8 展开，每字节 ^= (key >> (j*8)) & 0xFF
Read(): base.Read() 后，对 256 字节之后的每字节 ^= keys[绝对下标 % 88]
key = 0 不能禁用（派生后仍等于 baseKeys）
```

**为什么直接替换文件不行**（三个独立原因）：

1. 磁盘是密文，mod 是明文 → 游戏用 `AssetBundleStream` 读会把明文再 XOR 一次，数据毁；
2. 用 `LoadFromFile` 绕过解密能读到正确数据，但两者的 `m_AssetBundleName`
   （`3d/chara/body/bdy1017_00/pfb_bdy1017_00`）完全相同 → Unity 全局按名去重，
   第二次加载拿不到有效句柄 → 实测卡死在 `[mods] 覆盖 asset` 之后；
3. `AssetBundleStream..ctor` **无法 hook**（MinHook 返回 `MH_ERROR_NOT_EXECUTABLE`，构造函数没有独立可执行入口）。

**唯一剩下的插入点**：`AssetBundleStream.Read(byte[], int, int)`（Slot 33，有 override 实体）。
思路：首次 Read 时用基类 `FileStream.get_Name()` 拿路径判断是否命中 mod，命中则把 `keys`(+0x70) 清零，
使 XOR 失效 → 明文直通；同时游戏只会把这个包加载一次，不存在同名冲突。

### 2026-11-28 mod 资源替换：两套路径 + 卡死根因

**卡死根因（实测日志 + 数据）**

- 日志：`[mods] 覆盖 asset: .../pfb_bdy1017_00.prefab` 之后**所有日志停止**（主线程卡死）。
- 数据（UnityPy 解析 mod 文件）：

  ```
  m_AssetBundleName: 3d/chara/body/bdy1017_00/pfb_bdy1017_00   ← 与游戏内 bundle 同名
  m_Dependencies: []
  ```

- 结论：**同名 AssetBundle 不能再加载一份**，且依赖列表为空（shader 是跨包引用），Unity 解析引用时死等。
- 另修一个自身 bug：`GCHandle` 的 `Drop` 会 `gchandle_free`，原先 `handle.clone()` 后丢弃原句柄 → 句柄被释放、bundle 失效。改为 `MOD_HANDLES` 永久持有、索引只存裸指针。

**当前实现（默认安全的纹理路径）**

```
mods/ 目录（Windows: <游戏目录>/hachimi/mods；Android: /sdcard/Android/media/<包名>/hachimi/mods）
  1. 递归扫 *.png → 索引「文件名(去扩展名,小写) → 路径」
  2. hook LoadAsset_Internal：返回的 asset 若是 Texture2D，名字命中索引 →
     Texture2D::load_image_file(asset, png) —— 复用翻译贴图那套，直接写进已加载纹理
  3. AssetBundle 覆盖默认关闭（同名冲突），需在 mods 放 `enable_bundles` 空文件才启用
```

**实测**：导出 4 张 `tex_bdy1017_00_{diff,base,shad_c,ctrl}.png` 到 mods：

```
[mods] 已加载 0 个 bundle，索引 0 个 asset     ← AB 覆盖按预期跳过
[mods] 索引 4 张松散纹理
```

命中替换的日志（`[mods] 替换纹理 ...`）待进 Live 选中 1017/1060 验证。

**模型（Mesh）替换的路**：贴图能直写是因为它是像素数据；prefab/Mesh 必须经序列化系统。
若要保持"松散文件"而不重打包 AB，只能离线把 mod 转成 PNG + mesh 二进制 + material.json，
运行时构造 `Mesh`/`Material` 写进已加载 prefab 的 `SkinnedMeshRenderer`（骨骼名需与原骨架一致）。

### 2026-11-27 外部 mod 资源覆盖（跨平台）

需求：把自制的 AssetBundle（如 `pfb_bdy1060_50`）放到 mod 目录，运行时覆盖游戏内同名资源。

**目录（两平台共用 `game.data_dir`）**

- Windows：`<游戏目录>/hachimi/mods`
- Android：`/sdcard/Android/media/<包名>/hachimi/mods`

**实现**（`src/il2cpp/hook/UnityEngine_AssetBundleModule/AssetBundle.rs`）

```rust
static MOD_ASSETS: FnvHashMap<String, (GCHandle /*bundle*/, usize /*asset*/)>
fn load_mods_once()              // 懒加载：首次 LoadAsset_Internal 时扫描 mods/ 递归
  每个文件 -> LoadFromFile_Internal -> GetAllAssetNames() -> 建索引
  asset 名取最后一段、去 .prefab、转小写（游戏传的是完整路径）
hook LoadAsset_Internal: 命中索引直接返回外部 asset，否则原函数
```

`GetAllAssetNames()` 的 icall 已加入 init。

**实测**：放入 `pfb_bdy1017_00`、`pfb_bdy1060_50` 与 4 个 `tex_*_wet`：

```
[mods] 已加载 6 个 bundle，索引 6 个 asset
```

覆盖命中（`[mods] 覆盖 asset:`）尚未验证——需要进入实际加载这两个角色的界面（Live/育成）。

**样本自包含性（UnityPy 解析）**

`pfb_bdy1060_50`：Mesh×5、SkinnedMeshRenderer×5、Material×1、Shader×1、Texture2D×5、Avatar×1、Animator×2、GameObject/Transform×291。
`pfb_bdy1017_00`：Mesh×2、Material×2、SkinnedMeshRenderer×1、MeshRenderer×1、Texture2D×9、Avatar×1、Animator×1。
→ 材质/网格/纹理/Avatar 都在包内，替换后不会白模（唯一待确认：Shader 是否引用游戏内置）。

### 2026-11-27 训练项点击的真实入口：vtable 虚方法（新线索）

反编译 `AbstractPartsSingleModeMainViewTrainingFooter.CreateTrainingFooterItem`：

```csharp
// 给每个训练项按钮注入三个回调
object onClick  = new Action<object>(this, (this.getClass() + 0x280)[0]);  // ← vtable slot
object onDown   = new Action<object>(this, OnDownTrainingFooterItem);
object onEnter  = new Action<object>(this, OnEnterTrainingFooterItem);
item.SetButtonEvent(onClick, onDown, onEnter);
```

要点：

1. **click 回调用的是 `this.getClass() + 0x280` 处的虚方法**（运行时 vtable 解析），不是具名方法；
   `OnDown` / `OnEnter` 才是具名方法。这解释了为什么反编译里搜不到 "OnClickTrainingFooterItem"。
2. 基类只有两个显式 virtual（`TrainingCommandPowerUpSeId`、`CreateOpenTrainingFooterItemSequence`），
   说明 0x280 处的方法来自更深层基类或派生类重写，反编译树里没有对应文件。
3. `IsApprovalDecide`(+0x50) 实测写入生效（false→true 可写），但**单独把它置 true 并不会让
   `onSelect` 委托开始提交**——说明它不是提交开关。

**下一步（唯一剩下可试的）**：读 footer 对象 `klass->vtable[0x280/8]` 得到真实 methodPointer，
按 `Action<TrainingCommandId>` 的签名直接调用。若成功，即可等价于真实点击。

**当前仍采用分工方案**：训练项人工点击，其余全部由 IPC 驱动。

### 2026-11-26 注入路线结论：通路未打通（保持半自动）

反编译确认（`GallopStandaloneInputModule`）：

- 鼠标**坐标**走 `GallopInput.mousePosition()`（游戏自定义静态方法，icall 包装），
  **不是** `UnityEngine.Input.mousePosition`
- 鼠标**按键**走 `Input.GetMouseButtonDown(0)`
- 另有 `GallopInput.NativeCursorPosition()`（原生光标）

因此 hook `UnityEngine.Input.get_mousePosition` 对坐标无效。已把注入点接进 Hachimi 本来就有的
`GallopInput.mousePosition` hook（含 `Screen.height - y` 翻转），但实测：

```
InjectClick(960,200) → {"type":"Injected","done":true}
日志：[input-inject] 无输出
界面：TitleView 保持不动
```

即注入状态机/坐标都没有真正作用到游戏输入。另 `ScreenPos`
（`RectTransformUtility.WorldToScreenPoint`，位于 **UnityEngine.UIModule** 而非 UnityEngine.UI）
调用**会导致游戏崩溃**——Windows x64 下 `Vector2` 返回 / `Vector3` 传参的调用约定与 IL2CPP 桩不匹配，
已放弃该方法。

**结论：注入路线暂不可用。** 采用分工方案：

- 能点的（导航、开局步骤、弹窗、事件选项）→ 老 IPC `ClickButton`
- 点不动的（训练面板 5 个训练项）→ **由人操作**，API 负责读状态、算加值、给建议

### 2026-11-26 方案 A 第一步：Input 注入骨架（未打通）

新增模块 `InputInject.rs`：

- hook `UnityEngine.Input` 的 4 个接口（全部安装成功）：
  `get_mousePosition`、`GetMouseButton`、`GetMouseButtonDown`、`GetMouseButtonUp`
- `{"type":"InjectClick","x":960,"y":700}` → 设置注入坐标与 down 相位，
  由 `GameSystem_Update` 每帧推进 down → up → idle（`InputInject::tick`）
- 另新增 `ClickProbe`（hook `ButtonCommon.OnPointerClick` + `TrainingFooterItem.OnClickButton`）与
  `ReadInt` / `WriteInt`（按地址±偏移读写 i32）

**当前结果（未打通）**：

- `InjectClick` 返回 `{"type":"Injected","done":true}`，但：
  - 日志里**没有** `[input-inject] phase=down/up` 记录
  - 界面无反应（TitleView 保持不动）
- 说明注入没有真正作用到游戏输入读取上。两个待验证方向：
  1. hook 是否真的被调用（加计数器确认，而不是靠日志）
  2. 游戏可能用的是新版 Input System（`UnityEngine.InputSystem`）而非 `InputLegacyModule`
- `ScreenPos`（`RectTransformUtility.WorldToScreenPoint`）调用**导致游戏崩溃**，`Vector2` 返回值 ABI 处理有误，暂不可用。

**已知坑**：`il2cpp_runtime_invoke` 不经过 `methodPointer`，所以 API 调用不会触发已安装的 hook；
判断"hook 是否被调用"必须用真实点击做对照。

### 2026-11-26 训练项不可自动化的最终结论（含 hook 证据）

**新增工具**：`ReadInt` / `WriteInt`（按地址±偏移读写 i32）、`ClickProbe`（hook `ButtonCommon.OnPointerClick` 与
`SingleModeMainViewTrainingFooterItem.OnClickButton`，打印真实点击参数）。

**关键实测**：

1. `viewModel + 0x18 = SelectedCommandId`，默认值 `101`（= 速度），确认这是"选中项"的真值字段。
2. `mode:"pointer"` 点训练项**能改 `_isSelect`**（第5个→第2个），但**再点同一项不会执行训练**（turn 不变）。
3. 装好 hook 后，我用 API 点击 → **hook 一条日志都没有**；真人点击则会有。
   → 说明 `il2cpp_runtime_invoke` 走的是虚拟机调用桩，不经过 `methodPointer`；改成直接读
   `MethodInfo+0x0`(methodPointer) 调用，**仍然没有触发 hook，也没有效果**。
4. 训练面板选中后**没有**出现"决定"按钮（按钮集合与选中前完全一致）。

**结论**：训练项的提交逻辑在 `ButtonCommon` 内部的指针状态机里（需要真实的 down→up→click 序列、
`eligibleForClick`、`pointerId` 与 `UIManager` 一致等），单纯调用 `OnPointerClick` 或委托都无法进入。
对比：`StoryViewChoiceButton`（`listeners=0`）用 `pointer` 一次就生效，说明两者实现不同，不能一概而论。

**要打通只剩两条路**：

- A. 完整 EventSystem 注入：`EventSystem.RaycastAll` + `ExecuteEvents` + 自行驱动 `PointerInputModule` 的阶段
  （按下/抬起/点击），成功率未知，工作量 1–2 天。
- B. 系统级鼠标注入（`SendInput`）：可靠，但要求窗口在前台，违背"挂后台训练"的初衷。

**当前可用闭环（半自动）**：真人完成训练点击 → API 读取状态/加值 → 决策建议 → 其余（事件选项、
开局推进、弹窗确认、导航）全部自动。这条路径今天已验证可跑通完整回合。

### 2026-11-26 最终更正：委托调用不产生任何网络副作用

决定性实验（记录 `hachimi.log` 大小，调用后等 8 秒）：

```
onSelect(105) -> {"type":"Called","result":"ret=0x0"}     调用"成功"
log size 96465 -> 96465   delta = 0                       没有任何新日志、没有 exec_command
```

结论：

1. `InvokeDelegate(_onSelectTrainingFooterItem, [105])` **执行了但没有效果**：
   不发网络请求、不改 `_isSelect`、不改界面。
2. 之前记录的 `14:07:42 exec_command` 与 `14:08:08 exec_command → 2502`，
   **不能归因于委托调用**（同轮实验证明调用不产生请求），应是当时用户的界面操作。
3. 参数域已确认是 `command_id`（101–106）：传 `1`/`3` 会抛 `delegate exception`，传 `101`/`105` 不抛。

**到目前为止确凿的边界**：

| 交互类型 | API 能否驱动 |
|---|---|
| 导航按钮（开始/育成/返回/菜单/训练面板入口） | ✅ onclick |
| 开局步骤推进 `_nextButton` | ✅ ClickStepNext |
| `DialogCommon` 确认/取消 | ✅ onclick |
| 事件选项 `StoryViewChoiceButton` | ✅ pointer |
| **训练面板 5 个训练项** | ❌ 四种方式全部无效且无副作用 |

训练项的 onClick 监听器、`OnClickButton()`、`_onSelect`/`_onDecide` 委托都调不动，
说明业务提交挂在 `ButtonCommon.OnPointerClick` 的状态机之后（还需满足指针 id、按下时间等前置条件），
不是简单的委托回调。**要自动化必须补全 EventSystem 那一段（RaycastAll + ExecuteEvents），
或改用系统级输入注入（但那会破坏"后台运行"的前提）。**

### 2026-11-26 更正：InvokeDelegate(onSelect) 实际无效

之前记录的「`_onSelectTrainingFooterItem` 是训练执行入口」被后续实测推翻，特此更正：

- 在训练面板刚打开、未选中任何项时调用 `InvokeDelegate(onSelect, [101])`：
  返回 `ret=0x0`、无异常，但 **40 秒内 view 未变化**，且 `item._isSelect` 仍是默认的第 5 个（没有切到 101 对应项）。
- 现场只有一个 footer 实例（`all=true` 确认为 1 个），排除了“操作了废弃实例”的可能。
- 之前那次“耐力训练被推进”应归因于用户当时的界面点击，而非委托调用。

**当前确凿结论**：训练项无法通过 API 驱动（`onclick` / `pointer` / `OnClickButton()` / `onSelect` 委托 全部无效）；
只有真人点击有效。事件选项相反——`pointer` 有效。

若继续攻训练项，下一个方向是直接读 `Action<T>` 的 `method_ptr`(+0x10) / `target`(+0x20) 调用底层函数指针，
绕开 `il2cpp_runtime_invoke` 对委托 `Invoke` 的处理。

### 2026-11-26 事件选项：pointer 模式有效 + 收益到账验证

- `StoryViewChoiceButton01/02`（`Choice/` 下）**`listeners=0`**：
  - `mode:"onclick"` → 无效（界面不变）
  - **`mode:"pointer"` → 有效**（`DialogSingleModeStoryChoiceReward` → `SingleModeMainView`）
- 与训练项相反：训练项 pointer 无效、委托有效；事件选项 pointer 有效。
  说明两者业务入口不同，**不要假设一套方法通吃，逐个验证**。

实测闭环（turn 4）：

```
ChoiceReward 读出：选项1 = 羁绊+5、干劲+1、体力+20、智力+10
pointer 点选选项1 → 回到 SingleModeMainView
SingleModeState：vital 39→59 (+20)、wiz 123→133 (+10)、motivation 3→4 (+1)
```

三项全部精确到账，`ChoiceReward` 的解码与真实结算一致。

### 2026-11-26 事件选择支收益：插件内规整化输出（ChoiceReward）

```json
{"type":"ChoiceReward"}
→ {"type":"Choice","options":[
     {"index":1,"gains":[{"kind":"bond","text":"羁绊 +5","value":5,"target":1138},
                         {"kind":"param","text":"干劲 +1","value":1,"target":20},
                         {"kind":"param","text":"体力 +20","value":20,"target":10},
                         {"kind":"param","text":"智力 +10","value":10,"target":5}]},
     {"index":2,"gains":[{"kind":"bond","text":"羁绊 +5","value":5,"target":1138},
                         {"kind":"param","text":"干劲 +1","value":1,"target":20},
                         {"kind":"param","text":"智力 +5","value":5,"target":5},
                         {"kind":"skill","text":"技能 203982","value":1,"target":203982}]}]}
```

`kind`：`bond`(羁绊) / `param`(五维/体力/干劲/技能点) / `skill`(技能) / `value`。
`target`：param 是 `ParameterType` 编码，bond 是角色 id，skill 是技能 id。

**解码规则（全部来自 master.mdb + 反编译枚举）**

1. 响应：`data.choice_reward_array[i].gain_param_array[j] = {display_id, effect_value_0/1/2}`
2. `display_id` → master 表 `single_mode_event_choice_reward.id`（61 行，已全量内嵌进
   `src/il2cpp/hook/umamusume/ChoiceReward.rs` 的 `TABLE` 常量，运行时不再读 mdb）
   该行给出 `effect_value_type_0/1/2`。
3. `MasterSingleModeEventChoiceReward.EffectValueType`：
   `None=0, Value=1, Parameter=2, Character=3, Skill=4, CharacterEffect=5, Training=6, Turn=7`
4. `SingleModeDefine.ParameterType`：
   `Speed=1, Stamina=2, Power=3, Guts=4, Wiz=5, Hp=10, Motivation=20, SkillPoint=30`
5. **配对规则**：`type=Parameter(2)` 时该值是参数类型、紧随其后的 `Value(1)` 是数量；
   `type=Character(3)` 时该值是角色 id、紧随其后的 `Value(1)` 是羁绊值。

例：`display_id=1, v0=20, v1=1` → master 行 `[Parameter, Value, None]` → `20`=Motivation(干劲)、`1`=数量 → **干劲 +1**。
`display_id=4, v0=1138, v1=5` → 行 `[Character, Value, None]` → 角色 1138、羁绊 **+5**。

**限制**：`choice_reward_array` 只在 `single_mode_festa/get_choice_reward`（选择结算）后出现，
所以命令只能在**选择之后**回读；选择前的预览需要 master 的 story/choice 定义表。

### 2026-11-26 训练执行的正确入口：InvokeDelegate(onSelect)

**结论：训练面板用 `footer._onSelectTrainingFooterItem` 直接驱动，不要点按钮。**

```json
{"type":"InvokeDelegate","address":<footer._onSelectTrainingFooterItem 的十进制地址>,"args":[105]}
→ {"type":"Called","method":"delegate@0x...","result":"ret=0x0"}
```

实测：调用前 `item select=[F,F,F,F,T]`，调用后 `[F,F,F,T,F]`（切到耐力），并且**训练立即提交**——
日志出现 `single_mode_festa/exec_command`，属性/体力/技能点随之变化。

**关键时序（Festa 剧本）**：`onSelect` 一次就完成"选中 + 提交"，**不要再调 `onDecide`**。
实测多调一次 `onDecide` 导致对已完成回合重复提交，服务器返回 **2502 网络错误**
（日志：两次 `exec_command`，第二次被拒）。出错后只能重启游戏，进度不会损坏（服务端以第一次为准）。

**对比：为什么点击不行而委托行**

- `UnityEvent.onClick.Invoke()` / 手工 `PointerEventData` → 无任何状态变化
- `SingleModeMainViewTrainingFooterItem.OnClickButton()` → 返回 `ret=0x0`，仍无变化
- `footer._onSelectTrainingFooterItem.Invoke(command_id)` → **生效**
- `DialogCommon.ButtonRight`（onclick）→ **生效**（纯 UnityEvent 监听，无状态机）

说明 `ButtonCommon` 的点击路径受内部指针状态机（`_isPressCancelled`/`IsLock()`/`IsSameTappedButton`/`_touchTime`）影响，
而业务回调本身没问题——直接调委托即可绕过。

### 2026-11-26 SingleModeState 读取修正（曾读错角色）

- 现象：返回 `chara_id 197 / card_id 100901` 的旧数据，与界面上的角色（199 / 113401）不符。
- 原因：`chara_info` 有两处来源——`data.single_mode_load_common.chara_info`（进育成时的全量）
  与 `data.chara_info`（每回合训练/事件后的增量）。原实现只找前者，命中缓冲里的旧响应。
- 修正：从新到旧找含 `chara_info` 的响应，解析时优先 `data.chara_info`，回落 `single_mode_load_common.chara_info`。
- 修正后实测：`chara_id 199, turn 4, speed 206, stamina 160, power 113, wiz 123, guts 141, vital 39, skill_point 323`。

### 2026-11-26 训练项：真人点击有效，API 点击无效（实测对比）

真人操作（用户手动，回合 1）：

| 状态 | `IsApprovalDecide` | item `_isSelect` | view |
|---|---|---|---|
| 点之前 | false | [F, F, F, F, **T**]（速度） | SingleModeMainViewTrainingFooterItem(38) |
| 点一次（力量） | **true** | [F, F, **T**, F, F] | SingleModeMainView(41) |
| 点两次 | 执行训练，进入下一回合 | — | — |

API 尝试过的四条路径，全部返回成功但状态不变：

1. `ClickButton` onclick（`UnityEvent.onClick.Invoke`）
2. `ClickButton` address 精确定位（按钮地址与 `item._button` 5/5 匹配）
3. `mode:"pointer"`（构造 `PointerEventData(EventSystem.current)`，Down→Up→Click）
4. 直接 `CallMethod` 调 `SingleModeMainViewTrainingFooterItem.OnClickButton()`（绕过 UnityEvent，`ret=0x0` 无异常）

结论：业务入口不在 `ButtonCommon` 的 `onClick` 上，也不在 `OnClickButton` 里那条 `_onClickButton.Invoke`；真人点击必然经过 `ButtonCommon.OnPointerClick` 的前置状态机（`_isPressCancelled` / `IsLock()` / `IsSameTappedButton(eventData)` / `_touchTime`），而我们构造的 `PointerEventData.pointerId` 与 `UIManager` 内部记录不一致，导致走到"取消"分支。

**待验证**：`footer._onDecideTrainingFooterItem` / `_onSelectTrainingFooterItem` 是 `Action<TrainingCommandId>`（实测非 null），
用新加的 `InvokeDelegate {address, args:[command_id]}` 直接调用它们，应等价于"选中/确认"两步。

**训练项 ↔ command_id 映射**（按加值反推，回合 1）：
`101=速度(速度+18/力量+4)`、`105=耐力(耐力+12/根性+3)`、`102=力量(耐力+9/力量+12)`、`103=根性(速度+2/力量+2/根性+13)`、`106=智力(速度+2/智力+8)`。
注意 `FindObjectsOfType` 返回的实例顺序**不等于** UI 从左到右的顺序，必须用 command_id 判定。

### 2026-11-26 训练加值读取打通（TrainingParams）

命令：

```json
{"type":"TrainingParams"}
→ {"type":"Training",
   "items":[{"command_id":101,"failure_rate":0,
             "param_entries":[{"parameter_type":1,"value":18,"bonus":0}, ...]}]}
```

实测输出（回合 1，全 F 属性）：

| command_id | 加值 | 失败率 |
|---|---|---|
| 101 | 速度 +18、力量 +4 | 0% |
| 105 | 耐力 +12、根性 +3 | 0% |
| 102 | 耐力 +9、力量 +12 | 0% |
| 103 | 速度 +2、力量 +2、根性 +13 | 0% |
| 106 | 速度 +2、智力 +8 | 0% |

`ParameterType`：1=速度 2=耐力 3=力量 4=根性 5=智力。

**数据链路（全部按反编译/元数据，未猜测）**

```
AbstractPartsSingleModeMainViewTrainingFooter (+0x48 List<Item>)
  → SingleModeMainViewTrainingFooterItem (+0x30 _viewModel, +0x38 _playerBase)
  → viewModel (+0x10 TrainingCommandId)
  → _playerBase.GetTurnInfo(TrainingCommandId)      // 参数是值类型枚举（反编译显示为 object 是误显示）
  → TurnInfo
```

`TurnInfo` 结构（`DumpClass class=TurnInfo` 实测）：

| 偏移 | 字段 | 类型 |
|---|---|---|
| +0x10 | `_commandType` | ObscuredInt |
| +0x24 | `_commandId` | ObscuredInt |
| +0x38 | `IsEnable` | ObscuredBool |
| **+0x48** | **`ParamIncDecInfoDic`** | `Dictionary<ParameterType, ParamsIncDecInfo>` |
| **+0x50** | **`BonusParamIncDecInfoDic`** | 同上 |
| **+0x58** | **`TrainingFailureRate`** | `Int32`（未加密，直接读） |
| +0x60 | `TrainingHorseList` | `List<TrainingHorse>` |
| +0x68 | `SubCommandPartnerArray` | `Int32[]` |
| +0x70 | `ArcGlobalExp` | ObscuredInt |
| +0x88 | `LivePerformanceIncDecInfoDic` | `Dictionary<Performance, Int32>` |

`ParamsIncDecInfo`（+0x10 `Value`、+0x24 `BonusValue`，均为内联 `ObscuredInt`）。
`ObscuredInt` 布局（`Plugins/CodeStage/AntiCheat/ObscuredTypes/ObscuredInt.cs`）：
`currentCryptoKey(+0)`、`hiddenValue(+4)`、`inited(+8)`、`fakeValue(+12)`、`fakeValueActive(+16)`；
解密 `Decrypt(value, key) = value ^ key`（key 为 0 时用全局 static `cryptoKey`）。

**已知差异**：截图里速度训练显示「+20 速度 / 其他 +2 / 技能点 +11」，本次读到 +18。差 2 的候选来源：
`BonusParamIncDecInfoDic`（本次 bonus 读出 0 且 key=0 未初始化）或技能点另有字段。
技能点（+11）在 `TurnInfo` 里没有独立字段，**待查**。

**用法（MCP）**：`SingleModeState` 读现状 → `TrainingParams` 读 5 个选项的收益/失败率 → 决策 → 点训练项或直接调 `_onDecideTrainingFooterItem`。

### 2026-11-26 响应体改为内存通道（不落盘）

- 取消 `hachimi/http_bodies` 落盘，改为进程内环形缓冲（120 条 / 48MB 上限）。
- 新增 IPC：
  - `{"type":"HttpBody","index":4,"max_bytes":20000}` → `{count,index,len,truncated,hex}`（hex 便于外部自解析）
  - `{"type":"SingleModeState"}` → 插件内部解析 MessagePack 后直接返回育成数值，**不写盘**
- `SingleModeState` 实测输出：

  ```json
  {"chara_id":197,"card_id":100901,"turn":1,
   "speed":193,"stamina":119,"power":124,"wiz":129,"guts":157,
   "vital":100,"max_speed":2264,"max_stamina":1850,"max_power":1816,
   "max_wiz":1809,"max_guts":1700,"skill_point":290,"motivation":3,"fans":1}
  ```

- **坑**：自研 MessagePack 解码器最初漏了 **negative fixint（0xe0–0xff，-32..-1）**，导致整份 17800B 响应解析失败在 `value → 0xec → "failure_rate"` 处。游戏用负数表示未定值，必须支持。

### 2026-11-26 训练加值的来源（本地计算，不在 HTTP 里）

- 进育成只发了 `single_mode_festa/load`，其响应只有 `single_mode_load_common` 和 `festa_data_set`，**没有训练加值字段**。加值由客户端算。
- 反编译链路：

  ```
  AbstractSingleModeMainScenarioController.SetupTrainingParamInfo(trainingCommandId)
    → GetTurnInfo(trainingCommandId)          // 单例链 → GetTrainingTurnInfo(id)
    → TurnInfo 对象: +0x48 = paramInfoDic（主涨幅）, +0x50 = bonusParamInfoDic（加成）
    → 分发给 SingleModeMainViewTrainingStatusParameter.OnSelectTraining(trainingCommandId, paramInfoDic, bonusParamInfoDic)
  ```

- 也就是说：**要拿「速度 +20 / 其他 +2 / 技能点 +11 / 失败率 0%」这些值，应读 `TurnInfo` 的 `paramInfoDic`（内存），或直接把 TurnInfo 里的数据经 IPC 返回**，而不是从 HTTP 响应里找。
- 训练项点击无效（`_onClickButton` 为 null）与此无关：那是 UI 回填回调，不影响数据层的 `GetTrainingTurnInfo`。

### 2026-11-26 抓包响应是 MessagePack，育成数值可直接读

- **结论**：`HttpHelper.DecompressResponse` 的输出是 **MessagePack 二进制**，不是 JSON。日志里只能看到键名（可打印字节），数值是二进制。（`{` = fixmap，`ad 72 65 73 70 6f 6e 73 65 5f 63 6f 64 65` = `"response_code"`）
- **落盘**：`HttpResponseProbe` 现在把解压后的完整 body 写到 `hachimi/http_bodies/<序号>_<字节数>.bin`，上限 400 条，可用 `msgpack.unpackb(raw, strict_map_key=False)` 直接解析。
- **证据**：`0004_17800.bin` → `data.single_mode_load_common.chara_info`：

  ```
  single_mode_chara_id = 197      card_id = 100901      chara_grade = 1
  speed = 193   stamina = 119   power = 124   wiz = 129   guts = 157
  vital = 100   turn = 1        skill_point = 290
  max_speed = 2264  max_stamina = 1850  max_power = 1816  max_wiz = 1809  max_guts = 1700
  default_max_* = 1200
  ```

  与游戏内截图（速度 193/2264、技能点 290）完全一致。
- **含义**：外部 UI / 训练决策**不需要读游戏内存里的 UI 数值**，直接解析 HTTP 响应更可靠。`0001_1552988.bin` 是 `load/index`（user_info / tp_info / rp_info / coin_info / trained_chara）。

### 2026-11-26 训练项点击无效的原因（已定位到代码）

- `SingleModeMainViewTrainingFooterItem.OnClickButton()` 逻辑：

  ```csharp
  void OnClickButton() {
      obj5?.SetMotionPlay("DownOutOn");          // 只播按钮动画
      if (this._onClickButton != null) {          // 外部回调由 Controller 通过 SetButtonEvent 注入
          this._onClickButton.Invoke((viewModel + 0x10) 的值);
      }
  }
  ```

- 也就是说：`_onClickButton`（字段 0x48）为 null 时，点击**只播动画、不产生任何业务效果**，表现就是「Clicked 但界面不变」。
- 待确认：场景里 5 个 `SingleModeMainViewTrainingFooterItem(Clone)` 的 `_onClickButton` 是否为 null（若是，说明它们是预制体缓存而非活跃实例，需要换定位方式）。
- 玩家实测：训练项需**点两次**——第一次选中（按钮样式变「决定」），第二次执行。两次都不改变按钮集合，因此 `settled=false` 属正常，不能作为失败判据。

### 2026-11-26 首次建档

- 完成标题 → 主页 → 育成四步 → 开局确认 → 剧情 → 育成主界面 → 训练面板的全链路实测。
- 确认步骤推进的正确做法是读 `SingleModeStartStepBase._nextButton`（0x20）并按 `ViewController.CurrentStep`（0xa0）匹配，而不是按控件名找 `NextButton`。
- `EquipSelect` 的 `_nextButton` 指向 `ObjectSwitchButton`，即"育成开始"。
- 底栏 5 个 `FooterButtonBase(Clone)` 必须按直接父节点判定语义。
- 记录三类点不动的控件（遮罩 / 菜单图标 / 训练项）。
