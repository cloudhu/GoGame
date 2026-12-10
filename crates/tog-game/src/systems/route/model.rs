//! model —— 路线图的数据：走过哪几站、下一站给三个什么选择。
//!
//! 纯数据 + 规则，不碰 ECS，也不画。**选路**在这里判定（[`Route::advance`] 一类），
//! 而"玩家点了哪一个"在 [`super::panel`]。

use super::*;
/// 路线上的一个位次。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    /// 幕号。
    pub act: u8,
    /// 幕内位次 1..=5。
    pub slot: u8,
    /// 房型 id（`rooms.ron` 的 `room_types[].id`）。
    pub kind: String,
    /// 房型中文名。
    pub name: String,
}

/// 已走过的路线 + 下一个待选位次。
///
/// 存"走过什么"而不是只存"走到哪"：地图要画已过站点的名字，
/// 而位次号反查不了"我在这条路上选过事件房还是战斗房"。
#[derive(Resource, Debug, Default)]
pub struct Route {
    /// 已走过的位次，按顺序。
    taken: Vec<Stop>,
    /// 下一个待选位次 `(幕, 位次)`。全部走完为 `None`。
    next: Option<(u8, u8)>,
}

/// 一个可选的去向。地图面板按它画行，选路按它装配。
#[derive(Debug, Clone)]
pub struct Offer {
    /// 房型 id。
    pub kind: String,
    /// 房型中文名。
    pub name: String,
    /// 房号（`enemies.ron` 的 `room`）。0 = 这一位没有对应的敌人房。
    pub room: u8,
    /// 要打几波。0 = 不战斗。
    pub waves: u8,
    /// 敌人总战力（0 = 不战斗）。
    pub enemy_pv: u32,
    /// 为什么选它（配置原文）。
    pub why: String,
    /// 错过的代价（配置原文）。
    pub miss: String,
    /// 即时收益，形如 `淬炼石 +150`。空表示这一站没有产出。
    pub gains: Vec<String>,
}

impl Offer {
    /// 是否是战斗位次。
    #[must_use]
    pub fn is_fight(&self) -> bool {
        self.waves > 0 && self.enemy_pv > 0
    }

    /// 一行摘要，地图面板与日志共用。
    ///
    /// 战斗房写"3 波 · 敌 137"，非战斗房写"不战斗"。收益单独一行。
    /// 两处共用同一个函数：面板说"3 波"、日志说"2 波"这种偏差
    /// 不会报错，只会让玩家以为自己记错了。
    #[must_use]
    pub fn summary(&self) -> String {
        if self.is_fight() {
            format!(
                "房 {} · {} 波 · 敌 {}",
                self.room, self.waves, self.enemy_pv
            )
        } else if self.gains.is_empty() {
            format!("房 {} · 不战斗 · 未实装", self.room)
        } else {
            format!("房 {} · 不战斗 · {}", self.room, self.gains.join(" "))
        }
    }
}

impl Route {
    /// 从第一幕第一位次开始。**不校验位次存在**：`rooms.ron` 的
    /// `acts` 为空是装配期就该炸的配置错误（`full_run` 会先报出来）。
    #[must_use]
    pub fn start(config: &Config) -> Self {
        Self {
            taken: Vec::new(),
            next: config
                .rooms
                .acts
                .iter()
                .map(|a| a.act)
                .min()
                .map(|a| (a, 1)),
        }
    }

    /// 下一个待选位次。
    #[must_use]
    pub fn next(&self) -> Option<(u8, u8)> {
        self.next
    }

    /// 是否已经走完（没有下一位）。
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.next.is_none()
    }

    /// 已走过的位次。
    #[must_use]
    pub fn taken(&self) -> &[Stop] {
        &self.taken
    }

    /// 这一站有哪几条路。
    ///
    /// 固定位次给一条，门位次按配置顺序全列出。空数组表示配置里这一位
    /// 既没有 `fixed` 也没有 `gate`——那时地图会显示"位次缺失"，
    /// 而不是安静地让玩家卡住。
    #[must_use]
    pub fn offers(&self, config: &Config) -> Vec<Offer> {
        let Some((act, slot)) = self.next else {
            return Vec::new();
        };
        let enemy = config.enemy_room(act, slot);
        config
            .slot_candidates(act, slot)
            .into_iter()
            .filter_map(|kind| {
                let rt = config.rooms.room_types.iter().find(|r| r.id == kind)?;
                let (room, pv) = enemy.unwrap_or((0, 0));
                // 战斗波数由**敌人 PV** 决定，而不是只看房型的 `waves`：
                // `rooms.ron` 说这一位是战斗房、`enemies.ron` 说这一位没有敌人
                // （`type: none`, pv 0）时，真打起来是 0 波。两处都读才不撒谎。
                let fight = pv > 0 && rt.waves > 0;
                let mut gains = Vec::new();
                if rt.reward.faith > 0 {
                    gains.push(format!("香火 +{}", rt.reward.faith));
                }
                if rt.reward.forge_stones > 0 {
                    gains.push(format!("淬炼石 +{}", rt.reward.forge_stones));
                }
                Some(Offer {
                    kind: rt.id.clone(),
                    name: rt.name.clone(),
                    room,
                    waves: if fight { rt.waves } else { 0 },
                    enemy_pv: if fight { pv } else { 0 },
                    why: rt.why_choose.clone(),
                    miss: rt.miss_out.clone(),
                    gains,
                })
            })
            .collect()
    }

    /// 记下这一站并推进到下一位。
    ///
    /// 只推进指针，**不碰 `Run`**：装配是调用方的事（它才知道 `k` 是几）。
    /// 两者分开的代价是"推进了却没装配"这种中间态——它由 `Route::next`
    /// 与 `Session::wave()` 的不一致暴露出来，而不是被一个函数吞掉。
    pub(crate) fn advance(&mut self, config: &Config, kind: &str) {
        let Some((act, slot)) = self.next else {
            return;
        };
        let name = config
            .rooms
            .room_types
            .iter()
            .find(|r| r.id == kind)
            .map_or_else(|| kind.to_string(), |r| r.name.clone());
        self.taken.push(Stop {
            act,
            slot,
            kind: kind.to_string(),
            name,
        });
        let last_act = config.rooms.acts.iter().map(|a| a.act).max().unwrap_or(act);
        let slots = config.slots_of(act).max(1);
        self.next = if slot < slots {
            Some((act, slot + 1))
        } else if act < last_act {
            Some((act + 1, 1))
        } else {
            None
        };
    }

    /// 全部走完时的结算：封盘 + 通关。
    ///
    /// # 为什么还要问一句"这一站的波次打完了吗"
    ///
    /// 地图的游标与局的游标是两条链，它们在多波房里**暂时脱钩**：
    /// 玩家在图上选了战斗房（地图随即推进到下一位），但那一段有 3 波，
    /// 局的游标还在第 1 波上。此时 `is_finished()` 已经是 `true`——
    /// 只看它就会在第 1 波打完那一刻把整局封成通关，而后面两波还没打。
    ///
    /// 所以判据是两条同时成立：**地图没有下一位，且局没有当前波**。
    /// 返回"这一下有没有封盘"，让调用方决定要不要转 `RunOver`——
    /// 一个返回 `()` 的函数会让调用方无条件转屏，而那正是上面那个 bug 的形态。
    ///
    /// 只有这一处写 `Outcome::Cleared`（`Run::settle` 在可延长的局里
    /// 永远不会自己判通关，见 `Run::with_open` 的文档）。
    pub fn finish(&self, run: &mut Run) -> bool {
        if !self.is_finished() || run.current().is_some() {
            return false;
        }
        run.close(Outcome::Cleared);
        true
    }

    /// 路线概览：`幕一 ●●◆○○   幕二 ○○○○○   幕三 ○○○○○`。
    ///
    /// 画圈而不是写名字：五个名字排一行会撑出面板，而这一行要回答的问题
    /// 是"我走到哪了"，不是"每一站叫什么"——后者在选项行里。
    #[must_use]
    pub fn overview(&self, config: &Config) -> String {
        let mut out: Vec<String> = Vec::new();
        for act in &config.rooms.acts {
            let slots = self.slots_of(config, act.act).max(1);
            let marks: String = (1..=slots)
                .map(|slot| {
                    if self.next == Some((act.act, slot)) {
                        '◆'
                    } else if self
                        .taken
                        .iter()
                        .any(|n| n.act == act.act && n.slot == slot)
                    {
                        '●'
                    } else {
                        '○'
                    }
                })
                .collect();
            out.push(format!("{} {marks}", act_name(act.act)));
        }
        out.join("   ")
    }

    /// 三幕一共几站。结局屏写"路程 7 / 15 站"用。
    #[must_use]
    pub fn station_count(&self, config: &Config) -> usize {
        config
            .rooms
            .acts
            .iter()
            .map(|a| usize::from(config.slots_of(a.act)))
            .sum()
    }

    /// 一局走到哪一句：`幕二 · 位次 3/5`。已走完时为 `三幕走完`。
    #[must_use]
    pub fn label(&self) -> String {
        self.next.map_or_else(
            || "三幕走完".to_string(),
            |(act, slot)| format!("{} · 位次 {slot}/5", act_name(act)),
        )
    }

    /// 这一位在第几站（1 起）。给"第 N 站"这类序数用。
    #[must_use]
    pub(crate) fn slots_of(&self, config: &Config, act: u8) -> u8 {
        config.slots_of(act)
    }
}

/// 幕号 → 幕名。与 `run.rs` 的 `act_name` 同一条映射。
///
/// 两处各写一份的话，地图写"幕二"、HUD 写"幕三"这种偏差不会报错。
pub(crate) fn act_name(act: u8) -> &'static str {
    match act {
        1 => "幕一",
        2 => "幕二",
        _ => "幕三",
    }
}

/// 一局的波次怎么起手：空路线 + 第一位次。
///
/// # 为什么开局就把第一位装进来
///
/// 三幕的首位都是固定战斗房（`rooms.ron` 的 `acts`，`check_rooms` 没钉这一条，
/// 但三幕都写着 `fixed: "battle"`），所以开局**没有选择**可做。
/// 不先装第一位的话，`Ready` 状态会没有当前波次——而整备页的一切
/// （自动布阵、敌方情报、开战按钮）都以那一波为前提。
///
/// 万一哪天首位改成门，这里按 `full_run` 的同一约定取第一个候选，
/// 然后进地图（`Route::has_pick`）让玩家选后面的位次。
pub fn blank_run(plan: &tog_config::run::RunPlan, config: &Config, rules: &Rules) -> Run {
    let life = config.rooms.life.max;
    Run::blank(rules.xp, &rules.level, plan.start_faith)
        .unwrap_or_else(|e| panic!("建局失败：{e}"))
        .with_flame(plan.flame)
        .with_flame_cap(plan.flame_cap)
        .with_life(life)
        .with_open()
}

/// 把开局的第一个位次装进 `run`，并让 `route` 走到下一位。
///
/// 返回装了几波。0 表示第一位次不产生战斗（配置异常，但不必 panic：
/// 那会让开局停在一张没有当前波次的整备页上——见 `resolve_first` 的调用方）。
pub fn resolve_first(config: &Config, run: &mut Run, route: &mut Route) -> usize {
    let Some((act, slot)) = route.next() else {
        return 0;
    };
    let kind = config
        .slot_candidates(act, slot)
        .first()
        .copied()
        .unwrap_or("battle")
        .to_string();
    let waves = config
        .room_waves(
            act,
            slot,
            &kind,
            u32::try_from(run.cleared_waves()).unwrap_or(0),
        )
        .unwrap_or_else(|e| {
            println!("! 开局位次装配失败（{act}/{slot}）：{e}");
            Vec::new()
        });
    let n = run.append(waves);
    route.advance(config, &kind);
    n
}

/// 一局进度的**唯一**口径：`幕一 · 位次 2/5 · 第 1/3 波 · 房 2`。
///
/// 从这里拿掉 `Session::progress_label()` 的理由：那一份读的是
/// `plan.waves`（默认路线的整局序列），而地图之后一局的真实路线可能
/// 与默认路线不同（比如在分叉口走了事件房）——两套口径迟早对不上，
/// 症状是"地图上写着位次 4，HUD 上写着第 9 波"。
#[must_use]
pub fn progress_label(session: &Session, route: &Route) -> String {
    let mut label = route.label();
    if let Some(w) = session.wave() {
        label.push_str(&format!(" · 第 {}/{} 波 · 房 {}", w.index, w.total, w.room));
    }
    label
}
