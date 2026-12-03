//! 「实机 → 量具」的对账文件。
//!
//! # 为什么需要它
//!
//! 2026-12-03 撞出一对矛盾的数：量具里 **3 尊 122 打 294 能过（血线 24%）**，
//! 实机里 **5 尊 225 打 294 全灭**。总战力高 1.84 倍的那一方反而输，
//! 说明两边算的根本不是同一支队伍——而只要"两边各自装配一遍"，
//! 这个分歧就会一直存在，且每次都以"量具太乐观"或"曲线太陡"收场，
//! 永远查不到真正的原因。
//!
//! 分歧的具体来源在装配链上有一串：原型向量、战技切出、装备驻留、天赋乘区、
//! 五行、阵位、等级。任何一处写反，症状都是"数字对不上"，而数字对不上
//! 没法归因——它不指向是哪一处。
//!
//! # 这份文件解决什么
//!
//! 实机在 `begin_battle` 把**已经装配好的单位**原样写下来（属性是绝对值，
//! 不是推导式），量具读回来直接 `Battle::new`。于是"装配"这一整段被跳过，
//! 两边跑的是**同一批单位**——剩下的差异只可能来自引擎（步长、超时、判定），
//! 而那是一个可以用"同一批单位、两种步长"分别跑一遍来定位的问题。
//!
//! # 不存什么
//!
//! 不存 `BattleRules`：量具与实机都通过本 crate 读同一份 `config/combat.ron`，
//! 规则参数不存在第二份。**环境变量覆盖（`SIM_CRUSH` 等）仍然生效**——
//! 那是刻意保留的：要量的正是"改一个规则参数会怎样"。
//!
//! 不存战斗过程：导出发生在开战前，`hp` 满、计数器归零，所以重建出来的单位
//! 与实机那一刻逐位相同。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tog_core::combat::{BoardPos, DamageKind, Element, Side, Stats, Unit};
use tog_core::gear::GearTrigger;

/// 一场战斗的双方快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartyFile {
    /// 写出方与版本的说明行，只为人看的。
    pub writer: String,
    /// 房间号。
    pub room: u8,
    /// 房间类型（`战斗` / `精英` / `BOSS`），只为人看的。
    pub kind: String,
    /// 波次序号与总数。
    pub index: u8,
    /// 波次总数。
    pub total: u8,
    /// 面板上的"我方 N"（逐人 PV 之和）。
    pub team_pv: f32,
    /// 这一波实际用的敌方总战力（重打时已含神火折扣）。
    pub enemy_pv: f32,
    /// 全部单位：玩家方在前，敌方在后（顺序与 `begin_battle` 的构造顺序一致）。
    pub units: Vec<UnitSnap>,
}

/// 一个单位的**最终**状态。
///
/// 属性是绝对值而不是"PV + 倍率"：对账要的是"实机这尊神到底有多强"，
/// 而不是"它按哪条公式该有多强"。后者是待查的对象，不是前提。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitSnap {
    /// 显示名（神名 / 敌兵编号），只为人看的。
    pub label: String,
    /// 单位编号。
    pub id: u32,
    /// 敌我。
    pub side: Side,
    /// 等级（只影响碾压判定与显示，属性已是绝对值）。
    pub level: u16,
    /// 阵位。
    pub pos: BoardPos,
    /// 属性。
    pub stats: Stats,
    /// 伤害走哪条腿。
    pub dmg_kind: DamageKind,
    /// 五行。`None` = 不带属性。
    pub element: Option<Element>,
    /// 触发器列表（战技在 0，装备从 1 起）。空的与"没穿装备"等价。
    pub triggers: Vec<GearTrigger>,
}

impl UnitSnap {
    /// 从已装配的 [`Unit`] 取快照。
    ///
    /// 只取"整场不变"的部分：`hp` / `atb` / 暴击计数 / 触发计数都不取，
    /// 因为导出发生在开战前，它们必然处于初值。**若将来有一天要在战斗中导出，
    /// 这几个字段必须一起带上**，否则读回来的是一支满血的队伍。
    #[must_use]
    pub fn capture(label: impl Into<String>, unit: &Unit) -> Self {
        Self {
            label: label.into(),
            id: unit.id,
            side: unit.side,
            level: unit.level,
            pos: unit.pos,
            stats: unit.stats,
            dmg_kind: unit.dmg_kind,
            element: unit.element,
            triggers: unit.gear.triggers.clone(),
        }
    }

    /// 重建单位。与 [`Self::capture`] 互逆。
    #[must_use]
    pub fn rebuild(&self) -> Unit {
        Unit::new(self.id, self.side, self.level, self.stats, self.pos)
            .with_damage_kind(self.dmg_kind)
            .with_element(self.element)
            .with_gear(self.triggers.clone())
    }
}

impl PartyFile {
    /// 写成 RON。文件不存在则创建，存在则覆盖。
    ///
    /// # Errors
    /// 目录不可写或序列化失败时返回 [`PartyError`]。
    pub fn save(&self, path: &Path) -> Result<(), PartyError> {
        let text = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())?;
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
        {
            std::fs::create_dir_all(dir).map_err(|source| PartyError::Io {
                path: dir.to_path_buf(),
                source,
            })?;
        }
        std::fs::write(path, text).map_err(|source| PartyError::Io {
            path: path.to_path_buf(),
            source,
        })
    }

    /// 读回。
    ///
    /// # Errors
    /// 文件缺失或 RON 解析失败时返回 [`PartyError`]。
    pub fn load(path: &Path) -> Result<Self, PartyError> {
        let text = std::fs::read_to_string(path).map_err(|source| PartyError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let file: Self = ron::from_str(&text).map_err(|source| PartyError::Decode {
            path: path.to_path_buf(),
            source: Box::new(source),
        })?;
        Ok(file)
    }

    /// 按敌我拆成两份，顺序保持不变。
    #[must_use]
    pub fn split(&self) -> (Vec<&UnitSnap>, Vec<&UnitSnap>) {
        self.units.iter().partition(|u| u.side == Side::Player)
    }
}

/// 对账文件的读写错误。
#[derive(Debug, thiserror::Error)]
pub enum PartyError {
    /// 文件读写失败。
    #[error("读写 {path} 失败：{source}")]
    Io {
        /// 出错的路径。
        path: PathBuf,
        /// 底层 IO 错误。
        #[source]
        source: std::io::Error,
    },
    /// 序列化失败。
    #[error("对账文件序列化失败：{0}")]
    Encode(#[from] ron::Error),
    /// 解析失败。
    #[error("解析 {path} 失败：{source}")]
    Decode {
        /// 出错的路径。
        path: PathBuf,
        /// RON 错误（含行列号）。
        /// 装箱的理由与 `ConfigError::Parse` 相同：`SpannedError` 体积较大。
        #[source]
        source: Box<ron::error::SpannedError>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use tog_core::combat::Stats;

    /// 一份只为测试的基准属性（值不重要，重要的是往返不丢精度）。
    fn stats(atk: f32) -> Stats {
        Stats {
            atk,
            mag: 3.5,
            max_hp: 740.0,
            def: 21.0,
            res: 12.0,
            atk_speed: 0.85,
            crit_rate: 25.0,
            crit_dmg: 1.5,
            pen: 0.1,
        }
    }

    fn unit(id: u32, side: Side, pos: BoardPos) -> Unit {
        Unit::new(id, side, 115, stats(105.0), pos)
            .with_damage_kind(DamageKind::Magical)
            .with_element(Some(Element::Metal))
            .with_gear(vec![GearTrigger::new(
                tog_core::gear::Trigger::EveryNthHit(4),
                tog_core::gear::Burst::HitMult(1.8),
            )])
    }

    fn sample() -> PartyFile {
        PartyFile {
            writer: "test".to_string(),
            room: 5,
            kind: "BOSS".to_string(),
            index: 9,
            total: 9,
            team_pv: 225.0,
            enemy_pv: 294.0,
            units: vec![
                UnitSnap::capture("关胜", &unit(1, Side::Player, BoardPos::new(0, 3))),
                UnitSnap::capture("敌兵0", &unit(100, Side::Enemy, BoardPos::new(0, 2))),
            ],
        }
    }

    /// 往返之后逐字段相同——这条是整份文件的**唯一**理由。
    ///
    /// 若它红，说明快照漏了字段（那一项会在量具里悄悄退回默认值），
    /// 而症状会是"量具重放实机阵容，结果却不一样"。
    #[test]
    fn 快照往返逐字段不变() {
        let file = sample();
        let back = file.units[0].rebuild();

        assert_eq!(back.id, 1);
        assert_eq!(back.side, Side::Player);
        assert_eq!(back.level, 115);
        assert_eq!(back.pos, BoardPos::new(0, 3));
        assert_eq!(back.stats, stats(105.0));
        assert_eq!(back.dmg_kind, DamageKind::Magical);
        assert_eq!(back.element, Some(Element::Metal));
        assert_eq!(back.gear.triggers.len(), 1);
    }

    /// 五行缺失必须保持"缺失"，不能被补成某一行。
    ///
    /// `None` 是一个**合法值**（基础向量敌人、旧夹具）。若往返时被填成
    /// `Some(Metal)`，量具就会凭空多出一个 ×1.15 的相克乘区。
    #[test]
    fn 无五行往返之后仍然无五行() {
        let bare = Unit::new(1, Side::Enemy, 1, stats(100.0), BoardPos::new(0, 0));
        let snap = UnitSnap::capture("敌兵", &bare);
        assert_eq!(snap.element, None);
        assert_eq!(snap.rebuild().element, None);
    }

    /// 走一遍真实文件：写盘 → 读回 → 与原结构相等。
    #[test]
    fn 落盘再读回与内存一致() {
        let dir = std::env::temp_dir().join("tog-party-test");
        let path = dir.join("boss.ron");
        let file = sample();

        file.save(&path).expect("写对账文件");
        let back = PartyFile::load(&path).expect("读对账文件");
        assert_eq!(back, file);
        let _ = std::fs::remove_file(&path);
    }
}
