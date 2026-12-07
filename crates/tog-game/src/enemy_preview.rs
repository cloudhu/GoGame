//! 敌方阵容情报：整备期可见，且与实战共用同一份数据。
//!
//! # 为什么单独成模块
//!
//! 敌人原来是「开战那一帧按房间 PV 摊出来的一坨数值」，整备期不存在、
//! 战斗结束即销毁。玩家想据此布阵时只能看一个「敌 722」的总数——
//! 那是**结果**，不是**情报**。
//!
//! 现在把「这一波敌人是谁、多少战力、什么五行、怎么打」抽成一份纯数据
//! [`EnemyPreview`]：整备期生成给玩家看，开战时战斗单位**直接读它**。
//! 关键是后者不再自己算一遍——两处各算一次，迟早会变成
//! 「面板写着弓手、打起来是基准向量」这种查不动的偏差。
//!
//! # 敌将牌（2026-12-07）
//!
//! 身份不再从英雄卡池里抽，而是读 `config/enemy_cards.ron`：
//! 每个房有固定编成（县衙弓手 / 押纲军汉 / 老都管 / 杨志 …），
//! 每张牌自带五行、原型（→ 射程与伤害腿）、功能定位、词条。
//!
//! 属性仍按本波 PV 摊分，而且**形状也走基准向量**，不取该牌的原型。
//! 理由与上一版相同、也是被实测咬过一次的：原型的攻血分布会改胜负。
//! 同样 PV 下，三个"步兵（坦克原型）"的存活时间是三个基准向量的两倍，
//! 而面板上只写着同一个"敌 115"——那不是"敌人更有性格"，是偷偷改了曲线。
//!
//! 所以敌将牌改的是**怎么打**（射程、选靶、词条、五行），不是**多能打**。
//! 要让"高防兵"真的更耐打，改的是 `enemies.ron` 的曲线，不是这张牌。
//!
//! # 随机性
//!
//! 零随机。房号决定编成，座位决定取第几张牌（不够时循环）。
//! 玩家在整备期看到的敌人，重打时还是同一批——相克与站位应该是可规划的。

use bevy::prelude::*;
use tog_core::combat::{Stats, Unit};

use crate::data::GameData;
use crate::run::Session;

/// 一份预览对应的那一波。任一字段变化都要重新生成。
///
/// `enemy_pv` 进 key 是因为重打有神火折扣：同一个房间，重打时敌人确实更弱，
/// 面板不能沿用上一次的强度。
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct PreviewKey {
    pub room: u8,
    pub wave_no: usize,
    pub enemy_pv: u32,
}

/// 一尊敌人的完整情报。
#[derive(Clone, Debug)]
pub(crate) struct EnemyUnit {
    /// 战斗单位 id。与玩家的 `1..=6` 不重叠。
    pub id: u32,
    pub name: String,
    pub rank: u8,
    /// 三条定位轴的展示串，例如 `远程·物理·主将`。
    pub proto_label: String,
    /// 词条名（多个用「·」连），空串表示白板。
    pub tag: String,
    /// 五行名（`金`/`木`…），无五行时为空串。
    pub pantheon: String,
    pub art: tog_core::Art,
    pub element: Option<tog_core::Element>,
    /// 面板与战斗共用的最终属性。
    pub stats: Stats,
    /// 这张牌的伤害腿（含真伤覆盖）。
    pub kind: tog_core::combat::DamageKind,
    /// 功能定位（战斗里改选靶）。
    pub func: Option<tog_core::Func>,
    /// 词条（战斗里参与连携）。
    pub tags: Vec<tog_core::TagSlot>,
    /// 由 PV 反查的展示等级。
    pub level: u16,
    /// 是否金身（本房 BOSS）。
    ///
    /// **它只是标识，不参与属性乘区**：敌人属性一律按本波战力摊分，
    /// 多给一个 ×1.20 就是偷偷改平衡，而这件事在面板上根本看不出来。
    pub awake: bool,
    /// 这一尊分到的战力。
    pub pv: f32,
    pub row: u8,
    pub col: u8,
    /// 攻击距离（格）。来自该牌的原型，与玩家同一份来源。
    pub range: u8,
    /// 设定说明（面板最后一行）。
    pub note: String,
}

impl EnemyUnit {
    /// 转成战斗单位。
    ///
    /// 属性、等级、五行、射程、功能定位、词条全部直接搬过去，不重算——
    /// 这是「看的和打的是同一份」的落点。
    #[must_use]
    pub(crate) fn to_battle_unit(&self) -> Unit {
        Unit::new(
            self.id,
            tog_core::combat::Side::Enemy,
            self.level,
            self.stats,
            tog_core::combat::BoardPos::new(self.row, self.col),
        )
        .with_damage_kind(self.kind)
        .with_element(self.element)
        .with_range(self.range)
        .with_func(self.func)
        .with_tags(self.tags.clone())
    }
}

/// 整备期与战斗期共享的敌方阵容。空 `units` 表示当前没有可打的波次。
#[derive(Resource, Default)]
pub(crate) struct EnemyPreview {
    pub key: PreviewKey,
    pub units: Vec<EnemyUnit>,
    pub total_pv: f32,
    pub act_name: String,
    pub act_desc: String,
    pub boss_name: Option<String>,
    pub boss_mechanic: Option<String>,
}

impl EnemyPreview {
    /// 按战斗 id 找敌人。属性面板与受击特效都按 id 反查。
    #[must_use]
    pub(crate) fn find(&self, id: u32) -> Option<&EnemyUnit> {
        self.units.iter().find(|u| u.id == id)
    }
}

/// 由当前波次生成敌方阵容。无波次时返回 `None`。
///
/// # 为什么编成缺失时返回 `None` 而不是"用基准向量凑一队"
///
/// 凑一队会让"配置漏了一个房"表现成"这一波敌人没有名字、没有五行、
/// 属性还正常"——一个看起来像 bug、其实像正常的状态。返回 `None`
/// 会让整备面板直接空掉，而 `Config::check_enemy_cards` 在加载期就会拦住。
#[must_use]
pub(crate) fn build_enemy_preview(session: &Session, data: &GameData) -> Option<EnemyPreview> {
    let wave = session.wave()?;
    let enemy_pv = session.run.enemy_pv().unwrap_or(wave.enemy_pv) as f32;
    let seats = crate::state::ENEMY_SEATS;
    if seats.is_empty() {
        return None;
    }
    let per = enemy_pv / seats.len() as f32;
    let level = data
        .rules
        .level
        .level_for_mult(per / data.rules.base_stats.atk.max(1.0));
    let room_element = data.config.enemies.room_element(wave.room);
    // 房号 1..=15 → 幕 1..=3。房号是唯一真相，不另存一份 act。
    let act = (wave.room.saturating_sub(1) / 5) + 1;
    let modifier = data
        .config
        .enemies
        .act_modifiers
        .iter()
        .find(|m| m.act == act);
    let boss = data
        .config
        .enemies
        .bosses
        .iter()
        .find(|b| b.room == wave.room);

    let synth = &data.rules.synergy;
    let mut units = Vec::with_capacity(seats.len());
    for (j, &(row, col)) in seats.iter().enumerate() {
        let card = data.config.enemy_cards.card_at(wave.room, j)?;
        let proto = data.config.combat.prototype(card.proto)?;
        // 属性形状恒为基准向量（见文件头）。原型只借出"怎么打"的三项：
        // 射程、伤害腿（可被牌覆盖）、以及面板上的定位串。
        let model = tog_core::PowerModel::from_rules(&data.rules);
        let element = card.element.map(|e| e.to_element()).or(room_element);
        let kind = card
            .damage
            .map_or_else(|| proto.damage.to_kind(), |d| d.to_kind());
        let func = card.func.to_func();
        // 词条：id → 规则 → 槽位（次数上限来自词条自己的 `max_stack`）。
        let mut tags = Vec::new();
        for id in &card.tags {
            if let (Some(cfg), Some(tag)) = (
                data.config.factions.tag(id),
                tog_config::factions::tag_of(id),
            ) && let Some(slot) = synth.slot(tag, cfg.max_stack)
            {
                tags.push(slot);
            }
        }
        let tag_label = tags
            .iter()
            .map(|t| t.rule.tag.name())
            .collect::<Vec<_>>()
            .join("·");
        units.push(EnemyUnit {
            id: crate::state::ENEMY_ID_BASE + j as u32,
            name: card.name.clone(),
            rank: card.rank,
            proto_label: tog_core::BattleRole::of(proto.range, kind, func).label(),
            tag: tag_label,
            pantheon: element.map_or_else(String::new, |e| format!("{}系", e.name())),
            art: card.art.to_art(),
            element,
            // 属性按本波 PV 摊分，形状走基准向量：牌只改"怎么打"。
            stats: model.stats(per),
            kind,
            func: Some(func),
            tags,
            level,
            awake: j == 0 && boss.is_some(),
            pv: per,
            row,
            col,
            range: proto.range,
            note: card.note.clone(),
        });
    }

    Some(EnemyPreview {
        key: PreviewKey {
            room: wave.room,
            wave_no: session.run.wave_no(),
            enemy_pv: enemy_pv as u32,
        },
        units,
        total_pv: enemy_pv,
        act_name: modifier.map_or_else(String::new, |m| m.name.clone()),
        act_desc: modifier.map_or_else(String::new, |m| m.desc.clone()),
        boss_name: boss.map(|b| b.name.clone()),
        boss_mechanic: boss.map(|b| b.mechanic.clone()),
    })
}

/// 在切进整备 / 切进战斗时重建预览。
///
/// 两个入口都挂：整备期要给玩家看，战斗期要保证魔改 `TOG_AUTOBATTLE`
/// 跳过整备时也有数据。同一份逻辑跑两次比「只在整备期生成」更安全，
/// 代价是一次几十微秒的查表。
pub(crate) fn prepare_enemy_preview(
    session: Res<Session>,
    data: Res<GameData>,
    mut preview: ResMut<EnemyPreview>,
) {
    match build_enemy_preview(&session, &data) {
        Some(next) => {
            let names: Vec<&str> = next.units.iter().map(|u| u.name.as_str()).collect();
            println!(
                "▶ 敌情：房 {} · {} 尊 · 总战力 {:.0} · 幕「{}」 · {}",
                next.key.room,
                next.units.len(),
                next.total_pv,
                next.act_name,
                names.join(" / ")
            );
            *preview = next;
        }
        None => *preview = EnemyPreview::default(),
    }
}

/// 敌方模型标记。离开战斗 / 换房时清掉，避免上一场的敌人留在棋盘上。
#[derive(Component)]
pub(crate) struct EnemyView;

/// 模型对应的敌方单位 id。受击特效与属性面板都按 id 反查，
/// 不靠「第几个实体」——实体顺序在 despawn 之后就不再可靠。
#[derive(Component)]
pub(crate) struct EnemyMarker(pub u32);

/// 生成敌方阵列。
///
/// `marching = false` 用于整备期（原地站着），`true` 用于开战（走向河岸）。
/// 两条路径共用这一个函数，否则「整备期看到的站位」和「开战时的起点」
/// 会各由一处代码决定，改了一处就对不上。
pub(crate) fn spawn_enemy_views(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    preview: &EnemyPreview,
    shape: &crate::board::BoardShape,
    marching: bool,
) {
    let body = meshes.add(Cylinder::new(0.36, 1.3));
    let head = meshes.add(Sphere::new(0.28));
    // 敌方配色：低饱和灰紫 + 暗红余烬。敌我识别的第一信号是**饱和度**，
    // 不是色相：亮酒红会和火行的饱和红在俯视下混成一片。
    let body_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.17, 0.15, 0.18),
        emissive: LinearRgba::rgb(0.07, 0.008, 0.015),
        perceptual_roughness: 0.85,
        ..default()
    });
    let head_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.30, 0.28, 0.30),
        perceptual_roughness: 0.90,
        ..default()
    });

    for unit in &preview.units {
        let base = shape.seat(tog_core::combat::Side::Enemy, unit.row, unit.col);
        let mut root = commands.spawn((
            EnemyView,
            EnemyMarker(unit.id),
            Transform::from_translation(base).with_scale(Vec3::splat(crate::board::GOD_BASE_SCALE)),
            Visibility::default(),
        ));
        if marching {
            // 位置取自**规则层**的纵深，不再本地推一格。
            // 开战瞬间两者是同一个点，所以这一步等于"别动"——但写成
            // `front_seat` 而不是删掉，是为了让"位置只有一个来源"在代码里看得见。
            root.insert(crate::board::March(shape.front_seat(
                tog_core::combat::Unit::front_of(tog_core::combat::Side::Enemy, unit.row),
                unit.col,
            )));
        }
        // 悬停预览 + 单击钉住，与手牌 / 头顶牌走同一条通路。
        crate::inspect::attach(&mut root, crate::inspect::Target::Enemy(unit.id));
        root.with_children(|r| {
            r.spawn((
                Mesh3d(body.clone()),
                MeshMaterial3d(body_mat.clone()),
                Transform::from_xyz(0.0, 0.65, 0.0),
            ));
            r.spawn((
                Mesh3d(head.clone()),
                MeshMaterial3d(head_mat.clone()),
                Transform::from_xyz(0.0, 1.58, 0.0),
            ));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit() -> EnemyUnit {
        let data = GameData::load().expect("测试要能读到 config 目录");
        let model = data
            .config
            .combat
            .prototype_model(tog_config::combat::ProtoKeyCfg::Ranger)
            .expect("游侠原型");
        EnemyUnit {
            id: crate::state::ENEMY_ID_BASE,
            name: "县衙弓手".to_string(),
            rank: 1,
            proto_label: "远程·物理·主将".to_string(),
            tag: "霜蚀".to_string(),
            pantheon: "木系".to_string(),
            art: tog_core::Art::Swift,
            element: Some(tog_core::Element::Wood),
            stats: model.stats(100.0),
            kind: tog_core::combat::DamageKind::Physical,
            func: Some(tog_core::Func::Carry),
            tags: vec![
                data.rules
                    .synergy
                    .slot(tog_core::Tag::Frostbite, 3)
                    .expect("霜蚀在配置里"),
            ],
            level: 12,
            awake: true,
            pv: 38.0,
            row: 0,
            col: 2,
            range: 3,
            note: "测试敌".to_string(),
        }
    }

    #[test]
    fn 战斗单位直接搬预览不重算() {
        let u = unit();
        let battle = u.to_battle_unit();
        assert_eq!(battle.id, u.id);
        assert_eq!(battle.level, u.level);
        assert_eq!(
            battle.stats.max_hp, u.stats.max_hp,
            "看的和打的必须是同一组属性"
        );
        assert_eq!(battle.element, u.element);
        assert_eq!(battle.range, u.range, "射程也是「看的和打的是同一份」");
        assert_eq!(battle.func, u.func, "功能定位也必须是同一份");
        assert_eq!(battle.tags.len(), u.tags.len(), "词条也必须是同一份");
    }

    #[test]
    fn 按战斗id找敌人不会串人() {
        let mut preview = EnemyPreview::default();
        preview.units.push(unit());
        assert_eq!(preview.find(100).map(|u| u.name.as_str()), Some("县衙弓手"));
        assert!(preview.find(999).is_none());
    }

    #[test]
    fn 空预览表示当前没有可打的波次() {
        let p = EnemyPreview::default();
        assert!(p.units.is_empty());
        assert!(p.find(100).is_none());
    }
}
