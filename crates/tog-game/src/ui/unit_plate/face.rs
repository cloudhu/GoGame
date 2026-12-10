//! 这块牌子该显示什么：名字、等级、觉醒、双方各自的色调。
//!
//! 纯函数。敌我两套配色分开，是因为玩家要在同一屏上立刻分清
//! “哪个是我的”——靠名字读太慢，靠颜色一眼就够。

use bevy::prelude::*;

use super::*;

use crate::hud::INK;
use crate::resources::board::Roster;
use crate::resources::enemy::EnemyPreview;

/// 一尊单位头顶那行字。
///
/// 己方：`关胜 Lv138 ●●○`，觉醒后 `关胜 Lv138 ★`。
/// 敌方：`帷幕守卫 Lv21 ☆`，本房 BOSS 则是 `★`。
///
/// # 敌方的觉醒为什么是二态
/// 它没有"叠同名卡"这条路，给三格进度会暗示一个不存在的成长过程——
/// 玩家会以为自己再打两张牌就能让它觉醒。所以只给 ☆/★ 两态，
/// 而 ☆ 也是诚实的一列：扫一眼就知道"这尊没金身"。
pub(crate) fn face_of(key: PlateKey, roster: &Roster, preview: &EnemyPreview) -> PlateFace {
    match key.side {
        PlateSide::Player => match roster.find(key.id).and_then(|slot| roster.gods().get(slot)) {
            Some(god) => player_face(&god.name, god.level, god.awake, god.merges),
            None => PlateFace {
                text: format!("单位 #{}", key.id),
                color: INK,
            },
        },
        PlateSide::Enemy => match preview.find(key.id) {
            Some(unit) => enemy_face(&unit.name, unit.level, unit.awake),
            // 预览是本次波次的快照，模型却由它生成——两边理论上同生同灭。
            // 真走到这里（重载配置 / 状态切换的空档），宁可显示编号也不让牌消失：
            // 牌没了，玩家会以为这一尊已经被打死了。
            None => PlateFace {
                text: format!("敌兵 #{}", key.id),
                color: ENEMY_INK,
            },
        },
    }
}

/// 己方：名字 + 等级 + 三格合成进度（觉醒后换成 ★）。
///
/// # 为什么进度用符号而不是第三条填充条
/// 牌上已经有血条与行动条两条，再加一条就三条并排——在 34px 高、88px 宽的牌上，
/// 三条填充互相稀释，谁都读不准。而且合成进度是**离散的三步**，
/// 填充条是给连续量用的；三个圆点把"还差几次"直接写成了可数的形状。
pub(crate) fn player_face(name: &str, level: u16, awake: bool, merges: u8) -> PlateFace {
    if awake {
        return PlateFace {
            text: format!("{name} Lv{level} ★"),
            color: AWAKE_INK,
        };
    }
    // 超过 3 次也只画三格：账本里可能有 4 次（觉醒后再记的那一张），
    // 但牌上画四个点会撑破 88px 的宽度，而"觉醒"本来就用 ★ 表示了。
    let done = merges.min(3);
    let pips: String = (0..3).map(|i| if i < done { '●' } else { '○' }).collect();
    PlateFace {
        text: format!("{name} Lv{level} {pips}"),
        color: INK,
    }
}

/// 敌方：名字 + 等级 + 金身标记。
pub(crate) fn enemy_face(name: &str, level: u16, awake: bool) -> PlateFace {
    let (mark, color) = if awake {
        ('★', ENEMY_AWAKE_INK)
    } else {
        ('☆', ENEMY_INK)
    };
    PlateFace {
        text: format!("{name} Lv{level} {mark}"),
        color,
    }
}
