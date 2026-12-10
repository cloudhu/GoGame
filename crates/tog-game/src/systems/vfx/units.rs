//! 战斗单位 id → 实体 / 配色 / 五行 / 弹道。
//!
//! 这里是表现层唯一一张"谁是第几号"的对照表。它只查、不画：
//! 画东西的都在 `fx/` 里，读这张表是为了知道该画在哪、画成什么色。
//!
//! # 为什么全在一个包里
//!
//! 一条命中要连着问四次（实体、槽位色、五行、弹道），四次读的都是
//! `BattleSession` 与两棵查询树。分成四个包等于把同一份查表逻辑抄四遍，
//! 而它们之间没有任何一个能被单独替换。

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use super::{Ballistic, ENEMY_TINT, Grain, ballistic_of, slot_tint};
use crate::components::enemy::EnemyMarker;
use crate::components::god::GodRoot;
use crate::resources::board::Roster;
use crate::resources::enemy::EnemyPreview;
use crate::state::BattleSession;

/// 战斗单位 id → 模型实体。玩家 id 是 `player_ids` 里的槽位号，
/// 模型按英雄稳定 id 标记；两者靠 `Roster.gods()` 的顺序对齐，
/// 不靠「第几个实体」猜。
#[derive(SystemParam)]
pub(crate) struct Units<'w, 's> {
    pub(crate) session: Option<Res<'w, BattleSession>>,
    roster: Res<'w, Roster>,
    /// 敌方原型只在这里有：战斗单位不存 `proto`，而弹道形态要读它。
    preview: Option<Res<'w, EnemyPreview>>,
    gods: Query<'w, 's, (Entity, &'static GodRoot)>,
    enemies: Query<'w, 's, (Entity, &'static EnemyMarker)>,
}

impl Units<'_, '_> {
    pub(crate) fn entity(&self, unit_id: u32) -> Option<Entity> {
        if let Some((entity, _)) = self.enemies.iter().find(|(_, m)| m.0 == unit_id) {
            return Some(entity);
        }
        let slot = self
            .session
            .as_ref()?
            .player_ids
            .iter()
            .position(|&id| id == unit_id)?;
        let god = self.roster.gods().get(slot)?;
        self.gods
            .iter()
            .find(|(_, root)| root.id == god.id)
            .map(|(entity, _)| entity)
    }

    /// 这个单位出手时用什么颜色。
    ///
    /// 玩家按**上阵槽位**取色（见 `palette::PLAYER_TINTS` 上关于"为什么不用阵营色"的说明），
    /// 敌人一律赤红。查不到槽位时回落成敌方色而不是透明：
    /// 透明会让"这条特效没画出来"和"这个单位没配色"变成同一个画面。
    pub(crate) fn tint(&self, unit_id: u32) -> Color {
        if self.enemies.iter().any(|(_, m)| m.0 == unit_id) {
            return ENEMY_TINT;
        }
        self.session
            .as_ref()
            .and_then(|s| s.player_ids.iter().position(|&id| id == unit_id))
            .map_or(ENEMY_TINT, slot_tint)
    }

    /// 这个单位的五行。`None` = 没有属性（旧夹具、基础向量敌人）。
    ///
    /// 只查 `battle.units`：敌我都在里面，不需要按阵营分支——
    /// 按阵营分支会得到"敌人有五行、我方要另查一份"的两条路，
    /// 而两条路里忘一条的症状是"我方水系打出白光"。
    pub(crate) fn element(&self, unit_id: u32) -> Option<tog_core::Element> {
        let s = self.session.as_ref()?;
        let idx = s.battle.index_of(unit_id)?;
        s.battle.units.get(idx).and_then(|u| u.element)
    }

    /// 粒子形态：有五行就按五行，没有就回落到旧口径。
    pub(crate) fn grain(&self, unit_id: u32) -> Option<Grain> {
        self.element(unit_id).map(Grain::of)
    }

    /// 这个单位的属性原型。玩家查 `Roster`，敌人查整备期那份预览——
    /// 两边都是同一份来源，不在表现层另写一张"谁是弓手"的表。
    fn proto(&self, unit_id: u32) -> Option<tog_config::combat::ProtoKeyCfg> {
        if let Some(u) = self.preview.as_ref().and_then(|p| p.find(unit_id)) {
            return Some(u.proto);
        }
        let slot = self
            .session
            .as_ref()?
            .player_ids
            .iter()
            .position(|&id| id == unit_id)?;
        self.roster.gods().get(slot).map(|g| g.proto)
    }

    /// 战斗单位本体（伤害腿、射程都从它读）。
    fn battle_unit(&self, unit_id: u32) -> Option<&tog_core::combat::Unit> {
        let s = self.session.as_ref()?;
        s.battle.units.get(s.battle.index_of(unit_id)?)
    }

    /// 这个单位出手时该画什么弹道。
    ///
    /// 三类判据都来自角色本身，不来自"这一次打了多远"：
    /// 法术腿 → 曲线；游侠 → 抛射；其余远程物理 → 直射；近战 → 不画弹道。
    pub(crate) fn ballistic(&self, unit_id: u32) -> Ballistic {
        let Some(proto) = self.proto(unit_id) else {
            return Ballistic::Melee;
        };
        let Some(u) = self.battle_unit(unit_id) else {
            return Ballistic::Melee;
        };
        ballistic_of(proto, u.dmg_kind, u.range)
    }
}
