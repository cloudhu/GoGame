//! 一类目标的文案。输入是数据，输出是字符串。

use bevy::prelude::*;

use super::*;

use crate::data::GameData;
use tog_core::combat::{DamageKind, Stats};

// ── 文本生成（纯函数）──────────────────────────────────────────────────

/// 九项属性。顺序固定：玩家比较两张牌时，同一行必须是同一项。
pub(crate) fn stats_lines(s: &Stats, kind: DamageKind) -> Vec<String> {
    fn n(v: f32) -> String {
        if v.fract() < 0.05 {
            format!("{v:.0}")
        } else {
            format!("{v:.1}")
        }
    }
    let atk_label = if kind == DamageKind::Magical {
        "法攻"
    } else {
        "物攻"
    };
    vec![
        format!("血量      {}", n(s.max_hp)),
        // 本作没有法力；行动条是唯一的蓝色资源。写清楚单位，避免被读成 MP。
        format!(
            "行动条    {:.2}（约 {:.1}s / 击）",
            s.atk_speed,
            1.0 / s.atk_speed.max(0.01)
        ),
        format!("{atk_label}      {}", n(kind.offense(s))),
        format!("物防      {}", n(s.def)),
        format!("魔抗      {}", n(s.res)),
        format!("攻速      {:.2}", s.atk_speed),
        format!("暴击率    {:.0}%", s.crit_rate),
        format!("暴击效果  ×{:.2}", s.crit_dmg),
    ]
}

/// 敌方英雄。身份是可读的，属性口径必须说实话：
/// 它按本波战力摊分，不是抽中英雄那一套原型向量。
pub(crate) fn enemy_text(
    u: &crate::enemy_preview::EnemyUnit,
    preview: &crate::enemy_preview::EnemyPreview,
) -> String {
    let mut out = Vec::new();
    out.push(format!("{} · Lv{} · {} 阶", u.name, u.level, u.rank));
    out.push(format!(
        "身份  {}",
        if u.pantheon.is_empty() {
            "无五行".to_string()
        } else {
            u.pantheon.clone()
        }
    ));
    // 站位与射程并进同一行：面板行数是有预算的，而"为什么它站那儿"
    // 恰好就是射程决定的——两行分开写只会多占一行，读者还得自己连线。
    out.push(format!(
        "定位  {} · {} · 射程{}",
        u.proto_label, u.line, u.range
    ));
    out.push(format!(
        "词条  {}",
        if u.tag.is_empty() {
            "无（白板）"
        } else {
            &u.tag
        }
    ));
    // 「说明」是这张牌存在的理由：它不是数值，是**该先打谁**的线索。
    // 面板若只写定位与词条，玩家看到"弓手"也只能靠猜它烦不烦人。
    if !u.note.is_empty() {
        out.push(format!("说明  {}", u.note));
    }
    out.push(format!("战技  {}", u.art.label()));
    out.push(format!(
        "五行  {}",
        u.element.map_or("无".to_string(), |e| format!("{e:?}"))
    ));
    out.push(format!("战力  {:.0} / 全波 {:.0}", u.pv, preview.total_pv));
    // 觉醒状态与头顶牌用同一套符号：★ 金身 / ☆ 未觉醒。
    // 敌方没有合成进度条（它不是靠玩家那种三格叠卡长大的），所以只给二态。
    //
    // 但"★"有两个来源，属性含义完全不同，必须分开说：
    // BOSS 的 ★ 只是标识（属性仍按本波战力摊分），合成来的 ★ 真的乘了
    // `awake_pv_mult`。写成同一句会让玩家拿"有星但没变强"去解释另一尊
    // "有星且真的变强"的单位——两种事实长得一样，是最难纠正的一类误读。
    out.push(if u.awake_from_merge {
        "觉醒  ★ 合成觉醒（属性已乘觉醒乘区）".to_string()
    } else if u.awake {
        "觉醒  ★ 本房 BOSS 标识（不额外加成）".to_string()
    } else {
        "觉醒  ☆ 未觉醒".to_string()
    });
    if preview.boss_name.as_deref() == Some(u.name.as_str()) {
        out.push("标识  ◆ 本房 BOSS".to_string());
    }
    out.push("── 属性（按房间战力摊分）──".to_string());
    out.extend(stats_lines(&u.stats, u.kind));
    if !preview.act_name.is_empty() {
        out.push(format!("幕词条  {}", preview.act_name));
        out.push(format!("  {}", preview.act_desc));
    }
    if let Some(m) = &preview.boss_mechanic {
        out.push(format!("机制  {m}"));
    }
    out.push("属性按本波战力摊分，不随身份原型改变。".to_string());
    cap(out)
}

/// 射程的展示行。数值只从 `combat.ron` 取，不在界面这层再抄一份表。
///
/// 文案里写清口径，避免"3 格"被读成"棋盘上三行"：纵深轴上双方前排相距 1 格，
/// 所以 1 = 贴脸、3 = 能隔着两排打。
pub(crate) fn range_line(proto: tog_config::combat::ProtoKeyCfg, data: &GameData) -> String {
    let r = data.config.combat.prototype(proto).map_or(0, |p| p.range);
    if r <= 1 {
        "射程    1 格（近战：先冲到贴脸再出手）".to_string()
    } else {
        format!("射程    {r} 格（远程：隔着 {} 排也能打）", r - 1)
    }
}
