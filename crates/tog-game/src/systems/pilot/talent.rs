//! 天赋这一本账：聚合、候选、选取。
//!
//! # 三件事为什么在一起
//!
//! 它们读写的都是 `taken` / `offers` 这两根字段，而且有一条硬保证贯穿：
//! **同一档不会给出重复候选**。把候选生成挪到别处，那条保证就要靠调用方
//! 记得传对"已拿 + 已在队列里"的集合——那是迟早会漏的一类约定。

use tog_config::Config;
use tog_config::pilot::{TalentBonus, TalentCfg, TalentTier};
use tog_core::pilot::Draft;

use super::TalentOffer;
use super::state::Pilot;

impl Pilot {
    /// 本局已拿天赋的聚合账。
    ///
    /// 每次调用都重算，不缓存：账的成本是十几条枚举的匹配，
    /// 而缓存要维护"什么时候失效"——失效漏一处的症状是
    /// "新拿的天赋不生效，重进一次才生效"，最难复现的一类。
    ///
    /// 直接把 `&self.taken` 交给配置层（那边对 `AsRef<str>` 泛型），
    /// 不再拼一个 `Vec<&str>`：那是一次纯粹为了适配签名而做的堆分配。
    #[must_use]
    pub fn talent_bonus(&self, config: &Config) -> TalentBonus {
        config.pilot.talent_bonus(&self.taken)
    }

    /// 是否有一张待选的天赋。为真时其它输入应当锁住。
    ///
    /// 不锁的后果不是崩溃，是玩家能在选天赋的同时开战——
    /// 于是这一波打完了、天赋还没选，而面板还挂着。
    #[must_use]
    pub fn has_pending_talent(&self) -> bool {
        !self.offers.is_empty()
    }

    /// 队首那次三选一。
    #[must_use]
    pub fn pending_talent(&self) -> Option<&TalentOffer> {
        self.offers.first()
    }

    /// 选队首那次三选一里的第 `idx` 张。
    ///
    /// 越界或没有待选时返回 `None`（不改任何状态）：界面可能因为
    /// 一帧的时序差异点到一个已经弹出的面板，拒绝比 `panic` 合适。
    ///
    /// # 为什么返回借用，而不是一份拷贝
    ///
    /// 名字与说明**属于配置**，调用方只是拿去格式化一行提示。以前这里返回
    /// 一个自带三个 `String` 的 `PickedTalent`，等于每点一次天赋做三次
    /// 堆分配，只为了让调用方读一遍就扔掉。返回 `&'a TalentCfg` 之后
    /// 分配只剩一次——`id` 那一次躲不掉，它要进 `taken` 成为本局的所有权数据。
    ///
    /// 借用来自 `config`（`'a`）而不是 `self`，所以调用方可以一边拿着
    /// 这张卡的名字、一边继续读 `self.taken`——`self` 在这一步已经改完了。
    pub fn pick_talent<'a>(
        &mut self,
        idx: usize,
        config: &'a Config,
    ) -> Option<(&'a TalentCfg, TalentTier)> {
        let tier = self.offers.first()?.tier;
        let id = self.offers.first()?.ids.get(idx)?.clone();
        // 配置里查不到这张：说明 id 的来源与 `pilot.ron` 脱节了。
        // 这种时候**不能**默默把 offer 弹掉——那等于白送一次升级。
        //
        // 也不 panic：候选池里的 id 全部来自 `talents.items`，所以这条分支
        // 在构造上不可达；真被触发只可能是有人手改了 `offers`。
        // 一行日志 + 不弹队首，玩家还能选另外两张，而游戏不会闪退。
        let Some(cfg) = config.pilot.talents.items.iter().find(|t| t.id == id) else {
            println!("! 天赋 id「{id}」不在 pilot.ron：这张候选跳过（队首未弹出）");
            return None;
        };
        self.taken.push(id);
        self.offers.remove(0);
        Some((cfg, tier))
    }

    /// 这一级该给哪一档的三张候选。
    ///
    /// 抽不满时返回剩下的那几张（`Draft::offer` 不重复凑数）——
    /// 金档 9 条里有 6 条还没实装，但**仍在池子里**：
    /// 滤掉它们会让 Lv4 只剩两行候选、Lv6 一张都抽不出，
    /// 那等于用一个看不见的规则告诉玩家"你的升级没了"。
    pub(crate) fn make_offer(&self, config: &Config, level: u8) -> Option<TalentOffer> {
        let tier = config.pilot.level(level).talent_tier?;
        let full: Vec<String> = config
            .pilot
            .talent_pool(tier, &[])
            .into_iter()
            .map(|t| t.id.clone())
            .collect();
        let mut draft: Draft<String> = Draft::new();
        // 已拿的、**以及队列里还没选的那几组候选**，都算已占用。
        //
        // 为什么队列里的也要占位：一次加经验可能连升两级，两次候选在同一轮里
        // 生成，而 `taken` 要到玩家点选才变。不排除的话，第一组和第二组可能
        // 同时出现「淬火」——玩家从第一组选走它，第二组还摆着一张已经拿过的，
        // 选它就是拿第二遍。
        //
        // 代价是第二组从略小的池子里抽（银档 10 条少 3 条，仍然够三选一），
        // 换来的是"同一时刻不存在两张重复候选"这个硬保证。
        let queued = || self.offers.iter().flat_map(|o| o.ids.iter());
        for item in &config.pilot.talents.items {
            if item.tier != tier {
                continue;
            }
            if self.taken.contains(&item.id) || queued().any(|q| *q == item.id) {
                draft.take(item.id.clone());
            }
        }
        let picks = config
            .pilot
            .tier_rule(tier)
            .map_or(3, |r| usize::from(r.picks));
        let mut state = talent_seed(level, self.taken.len());
        let mut roll = |upper: usize| -> usize {
            if upper == 0 {
                return 0;
            }
            // splitmix64 的一步：常数来自参考实现，不自己编。
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            usize::try_from((z ^ (z >> 31)) % upper as u64).unwrap_or(0)
        };
        let ids = draft.offer(&full, picks, &mut roll);
        if ids.is_empty() {
            return None;
        }
        Some(TalentOffer { tier, level, ids })
    }
}

/// 天赋三选一没选完时，锁住其它输入。
///
/// # 为什么必须锁
///
/// 不只是"体验上应该锁"。`board` 的 `handle_input` 用**数字键 1–6 选神**，
/// 而三选一也用 1/2/3。不锁的话按一次 `1` 会同时做两件事：选中场上第一尊，
/// 并从三张里挑走第一张——玩家以为自己只是在选天赋，回头发现选中的神变了。
///
/// 这类"两个系统抢同一个键"的冲突，症状是"偶尔选错"，最难归因的一类。
#[must_use]
pub fn talent_locked(pilot: &Pilot) -> bool {
    pilot.has_pending_talent()
}

/// 三选一的种子。
///
/// 与商店同一条约定：**固定**。种子固定意味着同一级永远抽到同一组候选，
/// 于是截图、录像、复现 bug 都对得上。代价是"每局的升级顺序一样"——
/// 一个 Demo 阶段可以接受，等有正式的 run seed 时换成它即可（只需改这一行）。
///
/// 分量是 `(等级, 已拿张数)`：只用等级不行——同一级可能因为连升被排两次，
/// 两次给同一组候选等于三选一变成"二选一 + 一张废牌"。
fn talent_seed(level: u8, taken: usize) -> u64 {
    let mut s = 0x7A1E_57C0_DEAD_BEEFu64 ^ u64::from(level);
    s = s.wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ taken as u64;
    s ^ (s >> 29)
}
