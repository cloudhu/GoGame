//! 本局每尊英雄合到第几级。
//!
//! 这本账**不认识阵位**：它只认 [`MergeKey`]（名字 + 阶位 + 原型）。
//! 正因如此，英雄撤下换位再上阵，进度不会蒸发——那是“进度跟着英雄走、
//! 不跟着格子走”这条规则唯一的落点。
//!
//! 它与上阵名单同住在 [`Roster`](super::Roster) 里，理由见
//! [`MergeBook`] 的文档：分开之后 `play_card` 那几行会跨两个 `ResMut`，
//! 而回滚路径只记得退第一个。

use std::collections::HashMap;

use tog_config::combat::ProtoKeyCfg;

/// 一次合成的身份指纹：**名字 + 阶位 + 原型**。
///
/// 对应万象棋材料判定的三要素（名字一致 / 稀有度一致 / 形态一致）。
/// 用结构体而不是拼字符串：拼串时漏一个字段不会报错，只会让两种不同的卡
/// 悄悄共用同一份进度——而症状是"我明明没合过这尊，它却自己觉醒了"。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MergeKey {
    /// 神名。
    pub name: String,
    /// 阶位（"稀有度"）。
    pub rank: u8,
    /// 属性原型（"形态"）。
    pub proto: ProtoKeyCfg,
}

impl MergeKey {
    /// 从名字 + 阶位 + 原型构造。
    #[must_use]
    pub fn of(name: &str, rank: u8, proto: ProtoKeyCfg) -> Self {
        Self {
            name: name.to_string(),
            rank,
            proto,
        }
    }
}

/// 一尊英雄的合成进度。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MergeState {
    /// 本局累计打出的同名卡张数。**第 1 张是本体，之后每一张都是一次合成。**
    ///
    /// 记"张数"而不是"合成次数"，是因为两者差一。只记合成次数的话，
    /// "撤下英雄、再打一张同名牌"这一步在账本里看起来和"第一次上阵"一模一样，
    /// 那张牌就白费了——而玩家没有理由认为换个位置要交一张牌。
    pub copies: u8,
    /// 是否已觉醒。
    pub awake: bool,
}

impl MergeState {
    /// 已完成几次合成（= 张数 − 1，第 1 张是本体）。
    #[must_use]
    pub fn merges(&self) -> u8 {
        self.copies.saturating_sub(1)
    }
}

/// 本局每尊英雄的合成进度账本。
///
/// # 为什么进度不挂在单位上
/// 阵位是可变的：撤下、换位、重上，一个单位能死好几次。而万象棋的规则要求
/// 材料卡**可分布在不同回合陆续打出**——进度必须跟着"这尊英雄"走，不是跟着
/// 它此刻站的那一格走。挂在单位上的话，玩家凑到 2/3 想换个前排位置，
/// 撤下再放回，进度归零，而画面上没有任何东西告诉他发生了这件事。
///
/// 这个缺陷在只有 2 次上限时还能忍（最多亏 8 级），到觉醒就必须修：
/// 三次合成白费等于一整条成长线被"换位"吃掉。
///
/// # 为什么放在 [`Roster`](super::Roster) 里而不是一个独立资源
/// 它和上阵名单是**同一份状态的两面**：名单回答"现在谁站在哪"，
/// 账本回答"这些神本局攒了多少"。放进独立资源，`play_card` 与
/// `apply_levels` 就都要多收一个参数，而其中一个忘了传不会有任何编译期提示。
/// 合在一起，`&mut Roster` 既改得出阵容，也读得到进度。
#[derive(Debug, Default)]
pub struct MergeBook {
    entries: HashMap<MergeKey, MergeState>,
    /// 距上一张锦囊已经累计了几次合成（0..`pact_need`）。
    ///
    /// # 为什么记在账本里
    ///
    /// 它和 `entries` 是同一件事的两个读数：一个是"这尊神合到第几级"，
    /// 一个是"这一局一共合了几次"。分成两个资源之后，
    /// `play_card` 里那三行（记进度、加计数、换锦囊）就会跨两个 `ResMut`，
    /// 而回滚路径只记得退第一个——症状是"牌没打出去，锦囊计数却涨了"。
    pact: u8,
}

impl MergeBook {
    /// 累计了几次合成（0..`pact_need`）。
    #[must_use]
    pub fn pact(&self) -> u8 {
        self.pact
    }

    /// 本局一共发生过几次合成。**不受 `pact` 清账影响**。
    ///
    /// # 为什么不能拿 `pact()` 当这个数
    ///
    /// `pact` 在换到锦囊时就扣掉了 `need`，所以它是"距离下一张锦囊还差几次"，
    /// 不是"这一局合过几次"。拿它判"玩家学会合成了没有"会得到一个荒谬的结论：
    /// 换到第一张锦囊的那一刻，玩家从"会合成"变回"没合过"，
    /// 教学货架于是在第 3 波又给他一张——而他已经合了三次。
    ///
    /// 教学货架（`crate::cards::tutor_card`）是它唯一的读者。
    #[must_use]
    pub fn merged_total(&self) -> u32 {
        self.entries.values().map(|s| u32::from(s.merges())).sum()
    }

    /// 记一次合成。
    ///
    /// **由调用方在"真的合成了"时调**，不在 [`Self::record_copy`] 内部自增：
    /// `record_copy` 也会被"打出本体"（第一张）调用，那不是合成。
    /// 让 `record_copy` 自己判断"这一张算不算合成"意味着它要知道
    /// 之前有几张——而那个数它已经算出来了，却没有地方返回。
    /// 调用方手里正好有前后两个 `merges()`，比较一次比多一个返回值清楚。
    pub fn bump_pact(&mut self) {
        self.pact = self.pact.saturating_add(1);
    }

    /// 够 `need` 次就扣掉并发一张锦囊，返回 `true`。
    ///
    /// # 为什么扣在"发牌那一刻"
    ///
    /// 满 `need` 时立刻在计数里清零、由调用方发牌，是同一件事拆成两处：
    /// 一旦调用方因为手牌满而没发出牌，计数已经清了，那一次合成白费。
    /// 扣在发牌成功的那一刻，最坏情况是"计数停在 need"等下一张合成，
    /// 而它下一条合成就会兑现。
    pub fn take_pact(&mut self, need: u8) -> bool {
        if need == 0 || self.pact < need {
            return false;
        }
        self.pact -= need;
        true
    }

    /// 查某尊英雄的进度。没记录过就是零。
    #[must_use]
    pub fn state(&self, key: &MergeKey) -> MergeState {
        self.entries.get(key).copied().unwrap_or_default()
    }

    /// 记录**打出了一张**同名卡。返回这一张之后的状态。
    ///
    /// `max` 是叠加上限（`same_name_max_stacks`）：合成次数达到它的那一次
    /// 同时点亮觉醒。`copies` 最多夹到 `max + 1`（本体 + 全部合成），
    /// 再打就只是"已满"，不 panic——一次数据异常不该让整局崩掉。
    pub fn record_copy(&mut self, key: MergeKey, max: u8) -> MergeState {
        let entry = self.entries.entry(key).or_default();
        entry.copies = entry.copies.saturating_add(1).min(max.saturating_add(1));
        if max > 0 && entry.merges() >= max {
            entry.awake = true;
        }
        *entry
    }

    /// 撤销一次 [`MergeBook::record_copy`]（上阵失败时用）。
    ///
    /// 不撤的话会出现"这张牌没打出去，却已经算过一次合成"——
    /// 玩家会把牌重试一次，然后发现进度凭空跳了两格。
    pub fn rollback_copy(&mut self, key: &MergeKey, max: u8) {
        let Some(entry) = self.entries.get_mut(key) else {
            return;
        };
        entry.copies = entry.copies.saturating_sub(1);
        // 觉醒是由次数推出来的，次数退回去了，标记也必须跟着退——
        // 否则会出现"人没上阵，金冠已经扣上"。
        entry.awake = max > 0 && entry.merges() >= max;
        let emptied = entry.copies == 0;
        if emptied {
            self.entries.remove(key);
        }
    }

    /// 已觉醒的尊数。战报与测试用。
    #[must_use]
    pub fn awake_count(&self) -> usize {
        self.entries.values().filter(|s| s.awake).count()
    }

    /// 重开一局时清空：进度属于"这一局的神有多强"，不是跨局遗产。
    pub fn clear(&mut self) {
        self.entries.clear();
        // 计数属于"这一局合了几次"，不是跨局遗产。漏了这一行，
        // 第二局开局就会带着上一局的 2/3，而玩家只会觉得"这局锦囊来得莫名地早"。
        self.pact = 0;
    }
}
