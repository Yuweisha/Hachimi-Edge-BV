//! 事件选择支收益解码：把 `choice_reward_array` 按 master 表 + 枚举翻成可读文本。
//!
//! 数据来源全部来自反编译与 master.mdb（不是猜测）：
//! - master 表 `single_mode_event_choice_reward`：id -> (disp_type, [effect_value_type_0..2])
//! - `EffectValueType`: Value=1, Parameter=2, Character=3, Skill=4
//! - `SingleModeDefine.ParameterType`: Speed=1, Stamina=2, Power=3, Guts=4, Wiz=5,
//!   Hp=10, Motivation=20, SkillPoint=30
//!
//! 规则：type=Parameter 时 value 是参数类型，其后紧跟的 Value 是数量；
//!       type=Character 时 value 是角色 id，其后紧跟的 Value 是羁绊值。

use crate::il2cpp::hook::umamusume::MpDecode::Mp;

/// (id, disp_type, [type0, type1, type2])，来自 master.mdb 全量导出
const TABLE: &[(i32, i32, [i32; 3])] = &[
    (1, 0, [2, 1, 0]),
    (2, 0, [2, 1, 0]),
    (3, 0, [1, 0, 0]),
    (4, 0, [3, 1, 0]),
    (5, 0, [3, 1, 0]),
    (6, 1, [4, 1, 0]),
    (7, 1, [4, 0, 0]),
    (8, 0, [0, 0, 0]),
    (9, 0, [5, 0, 0]),
    (10, 0, [5, 0, 0]),
    (11, 0, [3, 0, 0]),
    (12, 0, [0, 0, 0]),
    (13, 0, [1, 0, 0]),
    (14, 0, [1, 1, 0]),
    (15, 0, [0, 0, 0]),
    (16, 0, [1, 0, 0]),
    (17, 0, [6, 0, 0]),
    (18, 0, [7, 0, 0]),
    (19, 0, [1, 0, 0]),
    (20, 0, [1, 0, 0]),
    (21, 0, [0, 0, 0]),
    (22, 0, [0, 0, 0]),
    (23, 0, [8, 1, 0]),
    (24, 0, [9, 0, 0]),
    (25, 0, [1, 0, 0]),
    (26, 0, [1, 0, 0]),
    (27, 0, [3, 1, 1]),
    (28, 0, [1, 1, 0]),
    (29, 0, [3, 1, 0]),
    (30, 0, [1, 0, 0]),
    (31, 2, [1, 4, 0]),
    (32, 2, [1, 4, 4]),
    (33, 0, [10, 1, 0]),
    (34, 0, [1, 1, 0]),
    (35, 0, [3, 1, 0]),
    (36, 0, [3, 1, 0]),
    (37, 0, [5, 0, 0]),
    (38, 0, [2, 1, 5]),
    (39, 0, [2, 1, 5]),
    (40, 0, [5, 5, 0]),
    (41, 0, [2, 1, 0]),
    (42, 0, [5, 0, 0]),
    (43, 0, [5, 0, 0]),
    (44, 0, [1, 0, 0]),
    (45, 0, [1, 0, 0]),
    (46, 0, [1, 0, 0]),
    (47, 0, [1, 0, 0]),
    (48, 0, [1, 0, 0]),
    (49, 0, [0, 0, 0]),
    (51, 0, [0, 0, 0]),
    (52, 0, [0, 0, 0]),
    (53, 0, [0, 0, 0]),
    (54, 0, [0, 0, 0]),
    (55, 0, [1, 0, 0]),
    (56, 0, [1, 0, 0]),
    (57, 0, [1, 0, 0]),
    (58, 1, [4, 1, 0]),
    (59, 0, [1, 0, 0]),
    (60, 0, [0, 0, 0]),
    (61, 0, [0, 0, 0]),
    (63, 0, [0, 0, 0]),
];

fn param_name(v: i64) -> &'static str {
    match v {
        1 => "速度",
        2 => "耐力",
        3 => "力量",
        4 => "根性",
        5 => "智力",
        10 => "体力",
        20 => "干劲",
        30 => "技能点",
        _ => "未知参数",
    }
}

#[derive(Clone, Debug)]
pub struct Gain {
    /// param / bond / skill / value
    pub kind: String,
    /// 可直接展示的中文文本
    pub text: String,
    pub value: i32,
    pub target: i32,
}

#[derive(Clone, Debug)]
pub struct ChoiceRewardOption {
    pub index: i32,
    pub gains: Vec<Gain>,
}

fn as_arr<'a>(v: &'a Mp) -> &'a [Mp] {
    match v {
        Mp::Arr(items) => items,
        _ => &[],
    }
}

fn table_of(id: i64) -> Option<[i32; 3]> {
    TABLE
        .iter()
        .find(|(tid, _, _)| *tid as i64 == id)
        .map(|(_, _, types)| *types)
}

/// 解码一条 gain_param。
/// types 与 vals 一一对应，Parameter/Character 会消费后一个 Value。
fn decode_gain(display_id: i64, vals: [i64; 3]) -> Option<Gain> {
    let types = table_of(display_id).unwrap_or([1, 0, 0]);
    let mut i = 0usize;
    while i < 3 {
        let t = types[i];
        let v = vals[i];
        match t {
            2 | 3 => {
                // Parameter / Character：后一个 Value 是数量
                let amount = if i + 1 < 3 && types[i + 1] == 1 {
                    Some(vals[i + 1] as i32)
                } else {
                    None
                };
                if t == 2 {
                    let name = param_name(v);
                    let text = match amount {
                        Some(a) => format!("{name} +{a}"),
                        None => name.to_string(),
                    };
                    return Some(Gain {
                        kind: "param".to_string(),
                        text,
                        value: amount.unwrap_or(0),
                        target: v as i32,
                    });
                } else {
                    let text = match amount {
                        Some(a) => format!("羁绊 +{a}"),
                        None => "羁绊".to_string(),
                    };
                    return Some(Gain {
                        kind: "bond".to_string(),
                        text,
                        value: amount.unwrap_or(0),
                        target: v as i32,
                    });
                }
            }
            4 => {
                return Some(Gain {
                    kind: "skill".to_string(),
                    text: format!("技能 {v}"),
                    value: vals.get(i + 1).copied().unwrap_or(0) as i32,
                    target: v as i32,
                });
            }
            1 => {
                // 纯数值（没有前置类型），跳过以免误读
                return Some(Gain {
                    kind: "value".to_string(),
                    text: format!("数值 {v}"),
                    value: v as i32,
                    target: 0,
                });
            }
            _ => {
                i += 1;
                continue;
            }
        }
    }
    None
}

/// 从响应根节点解出所有选项的收益。
pub fn decode(root: &Mp) -> Vec<ChoiceRewardOption> {
    let mut out = Vec::new();
    let array = match root.path(&["data", "choice_reward_array"]) {
        Some(v) => as_arr(v),
        None => return out,
    };
    for entry in array {
        let index = entry
            .get("select_index")
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as i32;
        let mut gains = Vec::new();
        if let Some(list) = entry.get("gain_param_array") {
            for g in as_arr(list) {
                let display_id = g.get("display_id").and_then(|v| v.as_i64()).unwrap_or(0);
                let vals = [
                    g.get("effect_value_0").and_then(|v| v.as_i64()).unwrap_or(0),
                    g.get("effect_value_1").and_then(|v| v.as_i64()).unwrap_or(0),
                    g.get("effect_value_2").and_then(|v| v.as_i64()).unwrap_or(0),
                ];
                if let Some(gain) = decode_gain(display_id, vals) {
                    gains.push(gain);
                }
            }
        }
        out.push(ChoiceRewardOption { index, gains });
    }
    out
}
