//! 单局装配：把「房 / 波 / 敌人 / 香火」四张表拼成一条定长序列。
//!
//! # 为什么要单独一层
//! 一局的形状由四处数据共同决定：
//! - `rooms.ron` 的 `acts`：三幕 × 五个位次，哪几位是固定房型、哪几位是门
//! - `rooms.ron` 的 `room_types`：每种房型打几波
//! - `enemies.ron` 的 `rooms`：每个房号的敌人总战力
//! - `economy.ron` 的 `faith`：第 k 波给多少香火、每种房额外给多少
//!
//! 这四处**任何一处改了，一局的形状都会变**，而它们分散在三个文件里。
//! 装配层把它们压成一条 `Vec<WaveSpec>`，之后推进逻辑只认序列，不再认配置——
//! 于是"改了一处忘了另一处"这种错，会被下面的校验当场抓住，而不是变成
//! 第 11 房突然打不动的怪现象。
//!
//! # 门怎么处理
//! Demo 不做门选择，**默认取 `gate` 的第一个候选**。`rooms.ron` 里
//! 战斗门写作 `["battle", "event"]`、经济门写作 `["shop", "altar"]`，
//! 第一个恰好都是 Demo 想要的"继续打 / 继续走"。这不是巧合，是配置里
//! 已经把常见选择排在前面。门选择落地前，这个约定必须写在这里，
//! 否则读代码的人会以为"随机挑了一个"。

use thiserror::Error;
use tog_core::run::{RoomKind, WaveSpec};

use crate::Config;

/// 装配好的一局。
#[derive(Debug, Clone)]
pub struct RunPlan {
    /// 按顺序排好的波次。
    pub waves: Vec<WaveSpec>,
    /// 起手香火。
    pub start_faith: u64,
    /// 起手神火（局内容错次数，`rooms.ron` 的 `flame.initial`）。
    ///
    /// 放在 `RunPlan` 而不是"建局时另外传"：它是**这一局按什么规则起跑**的一部分，
    /// 与 `start_faith` 同一性质。分开传的话，`build_run` 就有了第二个调用约定，
    /// 而第二个约定最容易在重开一局时漏掉——症状是"第一局有神火，重开没了"。
    pub flame: u8,
    /// 神火上限（`flame.initial + flame.max_extra`）。
    ///
    /// 与 `flame` 一起装进 `RunPlan`，理由同上一段：它是"这一局按什么规则
    /// 起跑"的一部分，而不是建局时的临时参数。分开传会让重开一局漏掉它，
    /// 症状是"第一局能添薪，重开之后火到 3 就上不去了"——
    /// 而那看起来像添薪坏了，不像配置没被读。
    pub flame_cap: u8,
}

impl RunPlan {
    /// 总波数。
    #[must_use]
    pub fn len(&self) -> usize {
        self.waves.len()
    }

    /// 是否一波都没有。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.waves.is_empty()
    }

    /// 涉及的房间号（去重、保持顺序）。用于报"这一局经过几间房"。
    #[must_use]
    pub fn rooms(&self) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        for w in &self.waves {
            if out.last() != Some(&w.room) {
                out.push(w.room);
            }
        }
        out
    }

    /// 不含起手香火的一局香火总量。
    #[must_use]
    pub fn faith_total(&self) -> u64 {
        self.waves.iter().map(|w| u64::from(w.faith)).sum()
    }
}

/// 装配失败的原因。
///
/// 这些错误全都指向**配置之间对不上**，而不是运行时输入错误：
/// 玩家不可能让它们发生，只有改配置的人会。
#[derive(Debug, Error)]
pub enum RunPlanError {
    /// 配置里没有这一幕。
    #[error("rooms.ron 没有第 {act} 幕")]
    ActNotFound {
        /// 幕号。
        act: u8,
    },
    /// 位次既没有固定房型也没有门候选。
    #[error("第 {act} 幕位次 {slot} 既没有 fixed 也没有 gate，无法确定打什么房")]
    EmptySlot {
        /// 幕号。
        act: u8,
        /// 幕内位次。
        slot: u8,
    },
    /// 房型不在 `room_types` 里。
    #[error("房型 `{kind}` 不在 rooms.ron 的 room_types 里")]
    UnknownRoomType {
        /// 房型 id。
        kind: String,
    },
    /// `enemies.ron` 缺少对应房间。
    #[error("enemies.ron 缺少第 {act} 幕位次 {slot} 的房间")]
    EnemyRoomMissing {
        /// 幕号。
        act: u8,
        /// 幕内位次。
        slot: u8,
    },
    /// 装配之后没有任何战斗波次。
    #[error("第 {act} 幕装配后没有任何战斗波次：所有位次都是非战斗房或敌人 PV 为 0")]
    NoWaves {
        /// 幕号。
        act: u8,
    },
}

impl Config {
    /// 装配第 `act` 幕的波次序列。
    ///
    /// 香火的波次序号 `k` 在幕内**从 1 开始**。整局装配请用 [`Self::full_run`]，
    /// 它会把 `k` 连续累加——一局里第 k 波只该有一个值，不该每幕重置。
    ///
    /// # Errors
    /// 幕不存在、位次没有房型、房型未定义、敌人房缺失或没有战斗波次时返回
    /// [`RunPlanError`]。
    pub fn run_plan(&self, act: u8) -> Result<RunPlan, RunPlanError> {
        let mut waves = Vec::new();
        let mut k = 0u32;
        self.append_act(act, &mut k, &mut waves)?;
        if waves.is_empty() {
            return Err(RunPlanError::NoWaves { act });
        }
        Ok(RunPlan {
            waves,
            start_faith: u64::from(self.economy.faith.start_faith),
            flame: self.rooms.flame.initial,
            flame_cap: self.rooms.flame.cap(),
        })
    }

    /// 把三幕接起来的完整一局。
    ///
    /// 用途是**对账**：`docs/05 §2.3` 说单局香火 58,500，由「波次公式 + 房间奖励」
    /// 两部分组成。只有把三幕接起来算，这个数才成立；拆开看任何一幕都不成立。
    ///
    /// # Errors
    /// 与 [`Self::run_plan`] 相同。
    pub fn full_run(&self) -> Result<RunPlan, RunPlanError> {
        let mut waves = Vec::new();
        let mut k = 0u32;
        for act in &self.rooms.acts {
            // 门位次若被装配成非战斗房（waves == 0），这一位不产生波次，
            // 但它仍然占掉一个"位次"——香火的 k 只按**实际波次**计，
            // 因为 `wave_formula` 的自变量是波，不是位次。
            self.append_act(act.act, &mut k, &mut waves)?;
        }
        Ok(RunPlan {
            waves,
            start_faith: u64::from(self.economy.faith.start_faith),
            flame: self.rooms.flame.initial,
            flame_cap: self.rooms.flame.cap(),
        })
    }

    /// 把一幕的波次追加进 `waves`，并推进全局波次序号 `k`。
    fn append_act(
        &self,
        act: u8,
        k: &mut u32,
        waves: &mut Vec<WaveSpec>,
    ) -> Result<(), RunPlanError> {
        let Some(act_cfg) = self.rooms.acts.iter().find(|a| a.act == act) else {
            return Err(RunPlanError::ActNotFound { act });
        };

        let mut slots: Vec<_> = act_cfg.slots.iter().collect();
        slots.sort_by_key(|s| s.slot);

        for slot in slots {
            // 门的默认选择：第一个候选。理由见模块文档。
            let kind_id = if slot.fixed.is_empty() {
                match slot.gate.first() {
                    Some(g) => g.as_str(),
                    None => {
                        return Err(RunPlanError::EmptySlot {
                            act,
                            slot: slot.slot,
                        });
                    }
                }
            } else {
                slot.fixed.as_str()
            };
            let appended = self.slot_waves(act, slot, kind_id, *k)?;
            *k += u32::try_from(appended.len()).unwrap_or(u32::MAX);
            waves.extend(appended);
        }
        Ok(())
    }

    // ── 地图路线那一侧要用的单片装配 ────────────────────────
    //
    // 地图（`tog-game::route`）一次只装配**一位**：玩家在分叉口选了哪条路，
    // 下一段的波次才被追加进 `Run`。于是「装配」这件事要从"整幕"下沉到"单片"，
    // 否则地图那一侧就得自己抄一遍香火公式——两份公式迟早对不上，
    // 症状是"走同样的路线，香火却和整局装配算出来的不一样"。
    //
    // 下面这个 `slot_waves` 与 `append_act` 共用同一段代码：整幕装配只是
    // 把五位次依次接起来。于是"路线装配 == 整局装配"是**构造上**成立的，
    // 不靠一份测试去追平（那份测试仍然在，用来钉住"别有人给两边加特例"）。

    /// 一个位次在指定房型下的波次（不推进任何游标）。
    ///
    /// `k` 是**这一波之前**已打过的波数：香火公式的自变量是它。
    /// 返回空 `Vec` 表示这一位不产生战斗（非战斗房，或者敌人 PV 为 0）。
    ///
    /// # Errors
    /// 幕或位次不存在、房型未定义、敌人房缺失时返回 [`RunPlanError`]。
    pub fn room_waves(
        &self,
        act: u8,
        slot: u8,
        kind_id: &str,
        k: u32,
    ) -> Result<Vec<WaveSpec>, RunPlanError> {
        let Some(cfg) = self
            .rooms
            .acts
            .iter()
            .find(|a| a.act == act)
            .and_then(|a| a.slots.iter().find(|s| s.slot == slot))
        else {
            return Err(RunPlanError::EmptySlot { act, slot });
        };
        self.slot_waves(act, cfg, kind_id, k)
    }

    /// 位次的候选房型 id。固定位次只有一个，门位次按配置顺序全部列出。
    ///
    /// 地图用它画"这个分叉口有哪几条路"。**不在这里排序或去重**：
    /// 配置里的顺序就是玩家看到的顺序——系统替玩家重排选项，
    /// 会让同一张地图在两台机器上长得不一样。
    #[must_use]
    pub fn slot_candidates(&self, act: u8, slot: u8) -> Vec<&str> {
        let Some(cfg) = self
            .rooms
            .acts
            .iter()
            .find(|a| a.act == act)
            .and_then(|a| a.slots.iter().find(|s| s.slot == slot))
        else {
            return Vec::new();
        };
        if !cfg.fixed.is_empty() {
            return vec![cfg.fixed.as_str()];
        }
        cfg.gate.iter().map(String::as_str).collect()
    }

    /// 位次对应的敌人房：`(房号, 总战力)`。
    ///
    /// 地图要显示"这条路要打多强的敌人"，而那个数只有 `enemies.ron` 一处权威。
    /// 非战斗位次（`type: none`）的 PV 是 0——调用方据此判断"这一位不打架"，
    /// 而不是自己再查一遍房型表。
    #[must_use]
    pub fn enemy_room(&self, act: u8, slot: u8) -> Option<(u8, u32)> {
        self.enemies
            .rooms
            .iter()
            .find(|r| r.act == act && r.slot == slot)
            .map(|r| (r.room, r.pv))
    }

    /// 某一幕有几个位次。
    #[must_use]
    pub fn slots_of(&self, act: u8) -> u8 {
        self.rooms
            .acts
            .iter()
            .find(|a| a.act == act)
            .map_or(0, |a| a.slots.iter().map(|s| s.slot).max().unwrap_or(0))
    }

    /// 波次装配的内部实现：一个位次 + 一个房型 → 若干波。
    fn slot_waves(
        &self,
        act: u8,
        slot: &crate::rooms::SlotCfg,
        kind_id: &str,
        k: u32,
    ) -> Result<Vec<WaveSpec>, RunPlanError> {
        let waves_in_room = self
            .rooms
            .room_types
            .iter()
            .find(|r| r.id == kind_id)
            .map(|r| r.waves)
            .ok_or_else(|| RunPlanError::UnknownRoomType {
                kind: kind_id.to_string(),
            })?;
        // 非战斗房（商店 / 事件 / 献祭 / 神谕）：不产生波次，直接走过。
        if waves_in_room == 0 {
            return Ok(Vec::new());
        }

        let enemy = self
            .enemies
            .rooms
            .iter()
            .find(|r| r.act == act && r.slot == slot.slot)
            .ok_or(RunPlanError::EnemyRoomMissing {
                act,
                slot: slot.slot,
            })?;
        // `type: "none"` 的房间 PV 为 0：配置说这一位没有敌人，
        // 即便 room_types 给了波数也不该凭空造一场。
        if enemy.pv == 0 {
            return Ok(Vec::new());
        }

        let kind = match kind_id {
            "elite" => RoomKind::Elite,
            "boss" => RoomKind::Boss,
            _ => RoomKind::Battle,
        };

        let formula = self.economy.faith.wave_formula;
        let reward = self.room_faith_reward(kind);

        let mut out = Vec::with_capacity(usize::from(waves_in_room));
        for index in 1..=waves_in_room {
            // 香火 = 波次公式 + 整房奖励（只在最后一波给一次）。
            // 两笔都算才是 `run_total`：27 波的公式值是 48,600，
            // 九个战斗房的奖励是 9,900，合计 58,500。
            let bonus = if index == waves_in_room { reward } else { 0 };
            out.push(WaveSpec {
                room: enemy.room,
                kind,
                index,
                total: waves_in_room,
                enemy_pv: enemy.pv,
                faith: formula.base + formula.per_wave * (k + u32::from(index) - 1) + bonus,
            });
        }
        Ok(out)
    }

    /// 一类房的整房香火奖励。
    fn room_faith_reward(&self, kind: RoomKind) -> u32 {
        let r = &self.economy.faith.room_rewards;
        match kind {
            RoomKind::Battle => r.battle,
            RoomKind::Elite => r.elite,
            RoomKind::Boss => r.boss,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        let dir = Config::default_dir();
        Config::load_dir(&dir).unwrap_or_else(|e| panic!("加载 {} 失败：{e}", dir.display()))
    }

    /// 逐位选路必须与整局一次装配得到**同一条波次序列**。
    ///
    /// # 为什么这条比"香火总数对不对"更要紧
    ///
    /// 地图落地之后，一局的波次不再由 `full_run()` 一次装完，而是玩家在
    /// 分叉口选一位、装一段。两条装配路径只要有一处特例，
    /// 症状就是"走同样的路线，香火/敌人却和整局装配算出来的不一样"——
    /// 而那种偏差不会报错，只会让量具的读数与实机慢慢分开。
    ///
    /// 门的默认选择取第一个候选：那正是 `full_run()` 的约定
    /// （见模块文档"门怎么处理"）。这条测试把它写成了**跨两条路径的契约**。
    #[test]
    fn 逐位选路与整局装配一致() {
        let c = config();
        let full = c.full_run().expect("三幕应当都能装配");

        let mut k = 0u32;
        let mut waves = Vec::new();
        for act in 1..=3u8 {
            for slot in 1..=c.slots_of(act) {
                let kind = *c
                    .slot_candidates(act, slot)
                    .first()
                    .unwrap_or_else(|| panic!("第 {act} 幕位次 {slot} 没有候选房型"));
                let part = c
                    .room_waves(act, slot, kind, k)
                    .unwrap_or_else(|e| panic!("位次 {act}/{slot} 单片装配失败：{e}"));
                k += u32::try_from(part.len()).unwrap_or(0);
                waves.extend(part);
            }
        }
        assert_eq!(
            waves, full.waves,
            "逐位装配与整局装配分叉了：地图上走同样的路会得到另一局"
        );
    }

    /// 非战斗房在单片装配里必须产出 **0 波**。
    ///
    /// 地图靠这个数决定"选了这一站要不要打"——事件房若装配出波次，
    /// 玩家会在一个本该是"读一段文字"的房里被拉进战斗。
    #[test]
    fn 非战斗位次不产生波次() {
        let c = config();
        // 幕一 位次 2 是门：战斗房 vs 事件房。
        let battle = c.room_waves(1, 2, "battle", 0).expect("战斗房应能装配");
        let event = c.room_waves(1, 2, "event", 0).expect("事件房也应能装配");
        assert!(!battle.is_empty(), "战斗房得有波次");
        assert!(
            event.is_empty(),
            "事件房装配出了 {} 波：它在配置里 waves = 0",
            event.len()
        );
        // 同一幕同一房号的敌人 PV：两条路共用这一位次的敌人表，
        // 所以"不打"只由房型决定，不由房号决定。
        assert_eq!(
            battle[0].room,
            c.enemy_room(1, 2).expect("位次应有敌人房").0
        );
        assert_eq!(event, Vec::new());
    }

    /// 幕一装配出九波且房号单调() 的旧断言在下面。
    #[test]
    fn 幕一装配出九波且房号单调() {
        let c = config();
        let plan = c.run_plan(1).expect("幕一应当能装配");
        // 幕一：3 波战斗 + 3 波战斗 + 2 波精英 + 商店 0 波 + 1 波 BOSS
        assert_eq!(plan.len(), 9, "幕一应为 9 波，实际 {}", plan.len());
        assert_eq!(plan.rooms(), vec![1, 2, 3, 5], "房 4 是商店，不该有战斗");

        let mut last = 0;
        for w in &plan.waves {
            assert!(w.room >= last, "房号必须单调不减：{} -> {}", last, w.room);
            assert!(w.enemy_pv > 0, "战斗波的敌人 PV 必须为正");
            assert!(w.index >= 1 && w.index <= w.total);
            last = w.room;
        }
    }

    #[test]
    fn 房内波次从一到总数连续() {
        let c = config();
        let plan = c.run_plan(1).expect("幕一应当能装配");
        let by_room: Vec<u8> = plan.waves.iter().map(|w| w.room).collect();
        let mut i = 0;
        while i < plan.waves.len() {
            let room = by_room[i];
            let total = plan.waves[i].total;
            let chunk: Vec<u8> = plan.waves[i..]
                .iter()
                .take_while(|w| w.room == room)
                .map(|w| w.index)
                .collect();
            assert_eq!(
                chunk,
                (1..=total).collect::<Vec<_>>(),
                "房 {room} 的波次必须从 1 连续到 {total}"
            );
            i += chunk.len();
        }
    }

    #[test]
    fn 香火同房递增且整房奖励只给最后一波() {
        let c = config();
        let plan = c.run_plan(1).expect("幕一应当能装配");
        let step = c.economy.faith.wave_formula.per_wave;

        // **跨房会回落**，这不是 bug：整房奖励挂在最后一波，下一房第一波只剩公式值。
        // 语义是"通关了这一房给的赏"，不是"每一波都在涨"。
        // 所以断言只能落在「同一房内部」：前 n-1 波每波差一个 per_wave，
        // 最后一波多出一笔房间奖励。
        let mut i = 0;
        while i < plan.waves.len() {
            let room = plan.waves[i].room;
            let chunk: Vec<&WaveSpec> = plan.waves[i..]
                .iter()
                .take_while(|w| w.room == room)
                .collect();
            // 前 n-1 对只看公式：相邻波差一个 per_wave。
            // 最后一对留给下面单独断言，因为它还含着整房奖励。
            if chunk.len() >= 2 {
                for pair in chunk.windows(2).take(chunk.len() - 2) {
                    assert_eq!(
                        pair[1].faith - pair[0].faith,
                        step,
                        "房 {room} 内相邻波应当只差一个 per_wave"
                    );
                }
            }
            if chunk.len() >= 2 {
                let last_step = chunk[chunk.len() - 1].faith - chunk[chunk.len() - 2].faith;
                assert!(
                    last_step > step,
                    "房 {room} 的最后一波必须包含整房奖励（实际差 {last_step}，公式值 {step}）"
                );
            }
            i += chunk.len();
        }
    }

    #[test]
    fn 三幕合计香火等于单局总量() {
        let c = config();
        let plan = c.full_run().expect("三幕应当都能装配");
        // 27 波：18 波战斗房 + 6 波精英 + 3 波 BOSS = 27，与 docs/01 §2.1 一致。
        assert_eq!(plan.len(), 27, "整局应为 27 波，实际 {}", plan.len());
        let total = plan.faith_total();
        let book = u64::from(c.economy.faith.run_total);
        assert_eq!(
            total, book,
            "跑出来的香火总量 {total} 与 economy.ron 的 run_total {book} 不一致——\
             波次公式与房间奖励不再自洽"
        );
        // 起手香火不在 run_total 里：它是额外赠送的第一桶金。
        // 试玩版把它归零（全队 Lv1 起手），所以这里断言的是"它没有被算进 run_total"，
        // 而不是"它必须为正"——正负由 `economy.ron` 的设计决定，
        // 这一条只守对账口径。
        assert_eq!(
            plan.start_faith,
            u64::from(c.economy.faith.start_faith),
            "起手香火没有从配置透传"
        );
    }

    #[test]
    fn 敌人战力幕内递增幕间回落不超过两成半() {
        let c = config();
        let plan = c.full_run().expect("三幕应当都能装配");
        // `docs/06 §3.4` 的判据：**幕内**严格递增；**幕间**允许回落，但不超过 25%。
        // 幕间回落是构造成本：一幕的 BOSS 是 1.5 倍系数，下一幕第一位又回到 1.0，
        // 若要求全程单调，就得把每一幕的起点抬到上一幕 BOSS 之上，
        // 三幕下来曲线会陡到无法配平。
        let act_of = |room: u8| room.saturating_sub(1) / 5;

        let mut last_room = 0u8;
        let mut last_pv = 0u32;
        for w in &plan.waves {
            if w.room == last_room {
                continue;
            }
            if last_room != 0 {
                if act_of(w.room) == act_of(last_room) {
                    assert!(
                        w.enemy_pv > last_pv,
                        "幕内必须严格递增：房 {} 的 {} 未超过房 {} 的 {}",
                        w.room,
                        w.enemy_pv,
                        last_room,
                        last_pv
                    );
                } else {
                    let drop = (last_pv as f64 - w.enemy_pv as f64) / last_pv as f64;
                    assert!(
                        drop <= 0.25,
                        "幕间回落 {:.1}% 超过 25%：房 {} 的 {} → 房 {} 的 {}",
                        drop * 100.0,
                        last_room,
                        last_pv,
                        w.room,
                        w.enemy_pv
                    );
                }
            }
            last_room = w.room;
            last_pv = w.enemy_pv;
        }
    }
}
