//! pool —— 一件装备在本局里的状态，以及"谁穿着哪件"这一份真值。
//!
//! 它是**纯数据 + 规则**，不碰 ECS：穿戴、归还、叠加都在这里回答。
//! 卡面 / 模型那一边只读它（[`super::visual`]）。

use super::*;
/// 一件装备在本局里的状态。
///
/// 白值与触发器在构造时就从配置翻译好，运行期零解析：
/// 它们只会因"配置改了"或"这件升了阶"而变化。
#[derive(Debug, Clone)]
pub struct GearEntry {
    /// 配置原文（名字、目标原型、适配神系、条件原文都在这里）。
    pub cfg: GearCfg,
    /// 已经到手的**份数**。0 = 还没到手。
    ///
    /// # 为什么库存不再是"20 件全在"
    ///
    /// 第一版 `from_config` 把 20 件全部塞进库存，于是"装备从哪来"
    /// 这个问题被跳过了——玩家开局就能穿满三件，铸造、掉落、精英房
    /// 全都没有存在的必要。那是**用一个假的库存掩盖了零入口**。
    ///
    /// 现在只有铸造与掉落拿到的才算拥有。`equip` 与 `auto_equip` 都读它。
    ///
    /// # 为什么是计数而不是布尔（2026-12-04）
    ///
    /// 同名装备可以有多份（`GearCfg::stack_limit`，1 或 3）。一个 `bool`
    /// 回答不了"还能再叠一份吗"——而那正是叠加机制的全部内容。
    pub copies: u8,
    /// 淬炼阶位，1..=5。
    pub tier: u8,
    /// 白值 + 代价的等效加成，**不含条件**，已按 [`Self::tier`] 放大。
    ///
    /// # 为什么不是"全部等效加成"
    /// 条件在引擎里是真的会触发的（`triggers` → `Unit::with_gear`），
    /// 若这里再放一份 `price()` 的期望值，同一个条件就吃两遍。
    /// 2026-12-03 对账查出来的三处口径差里，这一处是实机**偏强**的方向：
    /// 量具只吃折算不执行触发器，实机两头都吃。
    ///
    /// 定价（`check_equipment` 的"实算 = 声明"）仍然用
    /// `GearCfg::standing_pool`——那要一个与出手机制无关的常数。
    ///
    /// 定价用的伤害腿取自 `cfg.target_proto`，与穿戴者无关——理由见本模块
    /// 文档的第二条。这里不留 `kind` 字段是刻意的：留了就会有人按它去换算，
    /// 而那正是写错的那个方向。
    pub white: Vec<Standing>,
    /// 条件触发器（给 `Unit::with_gear`），已按 [`Self::tier`] 放大。
    pub triggers: Vec<GearTrigger>,
    /// 穿戴者（`GodEntry::id`），长度 ≤ [`Self::copies`]。
    ///
    /// 同一个 id 可以出现多次：三份同名装备叠在同一尊身上时，
    /// 这个列表里就有三个相同的 id。用列表而不是 `Option`，是因为
    /// "一件装备只能被一个人穿"在叠加规则下已经不成立。
    pub wearers: Vec<u32>,
}

impl GearEntry {
    /// 到手的份数是否为 0。
    #[must_use]
    pub fn owned(&self) -> bool {
        self.copies > 0
    }

    /// 还能不能再铸/掉落一份（未到 `stack_limit`）。
    ///
    /// 铸造与掉落走这个判据，不是 [`Self::owned`]：同名可叠三件的世界里，
    /// "已经有一件"不等于"不能再铸一件"。用 `owned` 的话，
    /// 可叠装备永远只能铸出一份，而卡面写着能叠三件。
    #[must_use]
    pub fn can_grant(&self) -> bool {
        self.copies < self.cfg.stack_limit
    }

    /// 还没穿出去的份数。0 = 这件没货可给了。
    ///
    /// 自动分配（`next_auto_equip`）读它，`equip` 也用同一条判据——
    /// 两个地方算同一个数会分叉，所以只在这里算一次。
    #[must_use]
    pub fn free_copies(&self) -> u8 {
        let worn = u8::try_from(self.wearers.len()).unwrap_or(u8::MAX);
        self.copies.saturating_sub(worn)
    }

    /// 这尊神身上穿了几份同名。
    ///
    /// 同名上限（`cfg.stack_limit`）判的就是它，不是"有没有穿过"。
    #[must_use]
    pub fn worn_by(&self, god_id: u32) -> u8 {
        u8::try_from(self.wearers.iter().filter(|&&w| w == god_id).count()).unwrap_or(u8::MAX)
    }
}

impl GearEntry {
    /// 按当前阶位重算白值与触发器。
    ///
    /// 阶位一变就必须调它：`white` / `triggers` 是**派生缓存**，
    /// 缓存过期不会报错，只会让"这件我升到 T4 了"在战斗里还是 T2 的数值。
    /// 2026-12-03 之前的 `standing_for_god` 就是这类缓存的一种：
    /// 它每次从头算，所以不会有这个问题——代价是每次开战重解析一遍配置。
    /// 现在阶位是运行时数据，缓存是必要的，于是"什么时候失效"必须写在一处。
    fn derive(&mut self, tiers: &[TierCfg]) {
        let (stat_mult, effect_mult) = tiers
            .iter()
            .find(|t| t.tier == self.tier)
            .map_or((1.0, 1.0), |t| (t.stat_mult, t.effect_mult));
        let base = self.cfg.base_pool().unwrap_or_default();
        self.white = tog_core::gear::scale_standing(&base, stat_mult);
        self.triggers = tog_core::gear::scale_triggers(&self.cfg.triggers(), effect_mult);
    }
}

/// 适配度。只影响提示文案，不影响数值——数值的差异由 `standing` 自己表达。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// 穿给了它设计时的原型。
    Native,
    /// 穿给了别的原型：白值里不相关的那一半会归零，条件也不会换腿。
    OffProto,
}

/// 穿戴失败的原因。每条都要能翻成一句人话——玩家点了一下没反应，
/// 比给一句"穿不上"糟得多。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EquipError {
    /// 装备下标越界。
    NoSuchGear,
    /// 阵容里没有这个 id。
    NoSuchGod,
    /// 这件还没有到玩家手里。
    ///
    /// 与 [`Self::NoSuchGear`] 分开：越界是"程序问了一件不存在的东西"，
    /// 没到手是"这件存在，但你还没铸出来"。两者对玩家是两种完全不同的信息。
    NotOwned(String),
    /// 这尊神身上同名装备已到上限（第二项是上限值）。
    SameName(String, u8),
    /// 这件到手的份数全都穿出去了（第二项是总份数）。
    AllWorn(String, u8),
    /// 该神的槽位满了。
    GodFull(u8),
}

impl EquipError {
    /// 翻成提示语。
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::NoSuchGear => "没有这件装备".to_string(),
            Self::NoSuchGod => "这尊神不在阵容里".to_string(),
            Self::NotOwned(n) => format!("{n} 还没到手"),
            Self::SameName(n, limit) => format!("{n} 在这尊身上最多 {limit} 件"),
            Self::AllWorn(n, copies) => format!("{n} 的 {copies} 份都穿出去了，先卸一件"),
            Self::GodFull(n) => format!("该神 {n} 个槽已满"),
        }
    }
}

/// 本局的装备池。
///
/// 一件装备可以有多份（`GearCfg::stack_limit`），每份各自找穿戴者，
/// 且**允许同一尊穿多份同名**——这就是"同名叠加"。
/// 用"每神一个 3 槽数组"的模型也能做到，但那要在 `equip` 里遍历全队查重，
/// 查漏一处就是一件装备两份属性；反过来把穿戴者记在装备上，
/// `worn_on` 是唯一真源，漏不掉。
#[derive(Resource)]
pub struct GearPool {
    entries: Vec<GearEntry>,
}

impl GearPool {
    /// 从配置构造。20 件全部**未拥有**，无人穿戴。
    ///
    /// # 2026-12-03：库存不再是满的
    ///
    /// 原来这里把 20 件全部塞进库存。那让"装备从哪来"这个问题根本不存在——
    /// 玩家开局就能穿三件，铸造与精英房的存在意义一起消失。
    /// 现在开局是 0 件，第一件来自第 1 房的掉落。
    ///
    /// 调试用 `TOG_GEAR_ALL=1` 可以把 20 件全部标为已拥有，
    /// 那是给"三件 vs 裸装"对照实验用的（见 `flags.rs`）。
    ///
    /// # Panics
    /// 装备的 `target_proto` 查不到、或条件不可定价时 panic。
    /// 两者都是 `Config::validate` 已经拦过的启动期不变量，走到这里只可能是
    /// 有人改了配置却跳过了校验——那种情况下"带着半份数值开打"比崩溃更糟。
    #[must_use]
    pub fn from_config(config: &Config) -> Self {
        let tiers = &config.equipment.tiers;
        let entries = config
            .equipment
            .gear
            .iter()
            .map(|g| {
                let mut e = GearEntry {
                    cfg: g.clone(),
                    copies: 0,
                    // 铸造即 T1。`tiers` 里 T1 的 `stat_mult` / `effect_mult`
                    // 都是 1.0，所以这里的 `derive` 恰好等于 `base_pool` 原样。
                    tier: 1,
                    white: Vec::new(),
                    triggers: Vec::new(),
                    wearers: Vec::new(),
                };
                e.derive(tiers);
                e
            })
            .collect();
        Self { entries }
    }

    /// 再到手一份。返回 `false` 表示已经到叠加上限（`stack_limit`）。
    ///
    /// 阶位取**高的那个**：先铸出一件 T1、之后又掉落一件 T3 时，
    /// 把已有的降回 T1 等于把玩家花掉的淬炼石吞掉。
    pub fn grant(&mut self, idx: usize, tier: u8, tiers: &[TierCfg]) -> bool {
        let max = tiers.iter().map(|t| t.tier).max().unwrap_or(1);
        let Some(entry) = self.entries.get_mut(idx) else {
            return false;
        };
        if entry.copies >= entry.cfg.stack_limit {
            return false;
        }
        entry.copies += 1;
        entry.tier = entry.tier.max(tier.clamp(1, max));
        entry.derive(tiers);
        true
    }

    /// 撤回一份 [`Self::grant`]。返回 `false` 表示本来就没有。
    ///
    /// 只给"钱付了、货没出成"的退款路径用（`forge::forge_free` 的唯一调用点）。
    /// 撤走一份时一并退掉一个穿戴者：一份没到手的装备不该还被谁穿着，
    /// 而那个状态只可能来自这一条路径——留着它在结构上写不出来，但清掉是免费的。
    pub fn revoke(&mut self, idx: usize, tiers: &[TierCfg]) -> bool {
        let Some(entry) = self.entries.get_mut(idx) else {
            return false;
        };
        if entry.copies == 0 {
            return false;
        }
        entry.copies -= 1;
        entry.wearers.pop();
        if entry.copies == 0 {
            entry.tier = 1;
            entry.derive(tiers);
        }
        true
    }

    /// 把一份装备从库存里撤出，交到玩家手里（手牌）。返回这一份的**淬炼阶**。
    ///
    /// # 与 [`Self::revoke`] 差一行，但不是同一件事
    ///
    /// `revoke` 是"钱付了、货没出成"的退款，它顺手 `wearers.pop()` 掉一个穿戴者。
    /// 拆卸是玩家把**已经穿在身上**的那一份收回：调用方已经用 [`Self::unequip`]
    /// 摘掉了指定的那个穿戴者，这里再 pop 一次会摘掉别人身上的同名份——
    /// 同名可叠三份、且常常三个人各穿一件时，那份是真的会被静默删掉。
    ///
    /// # 为什么返回阶位
    ///
    /// 这份装备离开库存之后，手牌上那张 `GearCard` 是它唯一的身份。
    /// 阶位不跟着牌走，一件 T5 拆下来再穿回去就变成 T1——玩家花掉的淬炼石
    /// 被静默吞掉，而且任何日志里都不会出现"阶位丢了"这句话。
    ///
    /// 库存侧的 `tier` 仍按 `revoke` 的规矩在 `copies == 0` 时归 1，
    /// 否则"随便铸一件新的 T1"能白捡回 T5。
    pub fn withdraw(&mut self, idx: usize, tiers: &[TierCfg]) -> Option<u8> {
        let entry = self.entries.get_mut(idx)?;
        if entry.copies == 0 {
            return None;
        }
        // 不变式：`copies` 覆盖所有穿戴者。调用方必须先 `unequip`，
        // 否则这里撤走的是"别人正穿着的那一份"，而结构上看不出来。
        debug_assert!(
            usize::from(entry.copies) >= entry.wearers.len(),
            "撤回前必须先 unequip：copies={} 却还有 {} 个穿戴者",
            entry.copies,
            entry.wearers.len()
        );
        let tier = entry.tier;
        entry.copies -= 1;
        if entry.copies == 0 {
            entry.tier = 1;
            entry.derive(tiers);
        }
        Some(tier)
    }

    /// 升一阶。返回新阶位；`None` 表示满阶或未拥有。
    ///
    /// 花不花得起由调用方判断——这里只管记账。价格与阶位表在
    /// `equipment.ron`，`GearPool` 不该有第二个真源。
    pub fn raise_tier(&mut self, idx: usize, max: u8, tiers: &[TierCfg]) -> Option<u8> {
        let entry = self.entries.get_mut(idx)?;
        if !entry.owned() || entry.tier >= max {
            return None;
        }
        entry.tier += 1;
        entry.derive(tiers);
        Some(entry.tier)
    }

    /// 已拥有的**总份数**：同名三份算三件。
    ///
    /// 2026-12-04 之前它是"拥有的装备种类数"。叠加接进来之后，
    /// "我有几件装备"和"我有几种装备"是两个数，而 HUD 要的是前者。
    #[must_use]
    pub fn owned_count(&self) -> usize {
        self.entries.iter().map(|e| usize::from(e.copies)).sum()
    }

    /// 全部装备。
    #[must_use]
    pub fn entries(&self) -> &[GearEntry] {
        &self.entries
    }

    /// 某尊神身上的装备下标，按下标升序。
    ///
    /// 升序是刻意的：触发器顺序决定战报顺序，而战报必须可复现。
    ///
    /// **同一个下标可能出现多次**：三份同名装备叠在同一尊身上时，
    /// 这里就返回三个相同的下标。这不是冗余，而是刻意的——
    /// `white_for_god` / `triggers_for_god` 靠它把同一件的白值累加三次，
    /// 叠三件的强度就是这么来的。若在这里去重，"可叠三件"就只剩卡面文案。
    #[must_use]
    pub fn worn_on(&self, god_id: u32) -> Vec<usize> {
        let mut out = Vec::new();
        for (i, e) in self.entries.iter().enumerate() {
            for _ in 0..e.worn_by(god_id) {
                out.push(i);
            }
        }
        out
    }

    /// 某尊神身上**第一件**装备的下标，零分配。
    ///
    /// # 为什么要有这个"复数方法的单数版"
    ///
    /// `worn_on(id).first()` 会先为一尊神收集一个 `Vec`、再丢掉除第一个之外的
    /// 全部元素。只调用一次时这只是浪费；但 `TOG_AUTO_FORGE` 的自动路径
    /// **每帧**对全队每一尊都问一次"你身上有装备吗、是哪件"，而它要的
    /// 只是"有没有、是哪个"。一个每帧产生 σ(全队) 次堆分配的系统，
    /// 会在 profile 里被归因到别的地方——而它存在的理由恰恰是"让自动路径
    /// 的行为可被日志回答"，不该顺带成为噪音源。
    ///
    /// 要全部的时候仍然用 [`Self::worn_on`]（`describe` 与 `auto_equip` 需要）。
    #[must_use]
    pub fn first_worn_on(&self, god_id: u32) -> Option<usize> {
        self.entries.iter().position(|e| e.worn_by(god_id) > 0)
    }

    /// 全队已穿**份数**（同名三件算三件）。
    #[must_use]
    pub fn total_worn(&self) -> usize {
        self.entries.iter().map(|e| e.wearers.len()).sum()
    }

    /// 某尊神的白值加成（白值 + 代价，**不含条件**）。
    ///
    /// 三件一起返回，交给 [`tog_core::gear::apply_standing`] 做加法池——
    /// 不是逐件 apply：逐件会退化成乘性，三件 +35% 会变成 ×2.46 而不是 ×2.05。
    #[must_use]
    pub fn white_for_god(&self, god_id: u32) -> Vec<Standing> {
        let mut out = Vec::new();
        for i in self.worn_on(god_id) {
            out.extend_from_slice(&self.entries[i].white);
        }
        out
    }

    /// 某尊神的全部触发器。
    #[must_use]
    pub fn triggers_for_god(&self, god_id: u32) -> Vec<GearTrigger> {
        let mut out = Vec::new();
        for i in self.worn_on(god_id) {
            out.extend_from_slice(&self.entries[i].triggers);
        }
        out
    }

    /// 穿戴。返回适配度；失败时 `self` 不变。
    ///
    /// # 检查顺序
    /// 越界 → 神是否存在 → 一件都没到手 → 该神同名到上限 → 没有空闲份数
    /// → 该神槽位满。
    ///
    /// 顺序不是随意的：玩家点的是"给这尊神穿"，所以"这尊身上的同名满了"
    /// 必须排在"三槽满了"前面——否则他会去卸别的装备，而问题出在
    /// 他正点的那一件上。
    ///
    /// 同名上限排在"有没有空闲份数"前面，是因为这两句话对玩家的指向不同：
    /// 前者说"这尊穿不下了"，后者说"这件没货了"。若反过来，
    /// 一个人已经叠满两件、手里还有第三份时，会被告知"没货"，
    /// 而他明明看见库存里有一件。
    ///
    /// 全队上限那一层 2026-12-04 退役（`GearSlotsCfg::per_god` 是唯一上限）。
    pub fn equip(
        &mut self,
        gear: usize,
        god_id: u32,
        roster: &Roster,
        slots: &GearSlotsCfg,
    ) -> Result<Fit, EquipError> {
        let Some(entry) = self.entries.get(gear) else {
            return Err(EquipError::NoSuchGear);
        };
        let Some(god) = roster.gods().iter().find(|g| g.id == god_id) else {
            return Err(EquipError::NoSuchGod);
        };
        // 没到手排在"神在不在"之后：玩家点的是"给这尊神穿"，
        // 神都不在阵容里时，说"这件还没到手"会把他引到错误的下一步。
        if !entry.owned() {
            return Err(EquipError::NotOwned(entry.cfg.name.clone()));
        }
        let limit = entry.cfg.stack_limit;
        let name = entry.cfg.name.clone();
        if entry.worn_by(god_id) >= limit {
            return Err(EquipError::SameName(name, limit));
        }
        if entry.free_copies() == 0 {
            return Err(EquipError::AllWorn(name, entry.copies));
        }
        if self.worn_on(god_id).len() >= usize::from(slots.per_god) {
            return Err(EquipError::GodFull(slots.per_god));
        }

        let fit = if god.proto == entry.cfg.target_proto {
            Fit::Native
        } else {
            Fit::OffProto
        };
        self.entries[gear].wearers.push(god_id);
        Ok(fit)
    }

    /// 从这尊神身上卸下**一份**。返回 `false` 表示这尊本来就没穿这件。
    ///
    /// `removable = false` 时由调用方拦——这里不看配置，因为"能不能卸"
    /// 是规则层的事，`GearPool` 只管记账。调用方是
    /// [`GearPool::unequip`] 的唯一入口 `gear_hotkeys`，那里读配置。
    ///
    /// 带 `god_id` 而不是"卸这件"：同名可以叠，同一件可能同时穿在三个人身上，
    /// 只说"卸这件"根本不知道卸谁的。
    pub fn unequip(&mut self, gear: usize, god_id: u32) -> bool {
        let Some(entry) = self.entries.get_mut(gear) else {
            return false;
        };
        let Some(pos) = entry.wearers.iter().position(|&w| w == god_id) else {
            return false;
        };
        entry.wearers.remove(pos);
        true
    }

    /// 英雄离场（觉醒回手 / 出售）时，把他身上所有装备脱回库存。
    ///
    /// 为什么按 id 而不是按阵位：id 才是稳定身份（见 `GodEntry::id` 的注释），
    /// 阵位会被换位/新上阵复用。漏掉这一条，装备会永远穿在一个已消失的 id 上：
    /// `free_copies()` 把它算作"已穿出去"，于是库存里那件装备再也给不了任何人，
    /// 玩家只看到"我有装备，却怎么也分配不出去"。
    ///
    /// 同名可叠三份，所以要脱到 `worn_on` 为空为止，而不是只脱一次。
    pub fn unequip_departed(&mut self, god_id: u32) -> usize {
        let mut n = 0;
        while let Some(i) = self.first_worn_on(god_id) {
            if !self.unequip(i, god_id) {
                break;
            }
            n += 1;
        }
        n
    }

    /// 卸下全部装备并清空本局的铸造进度，返回卸下的件数。
    ///
    /// # 这条的语义在 2026-12-03 反了一次
    ///
    /// 上一版叫 `unequip_all`，注释写着"重建 `GearPool` 会把库存重置成初始状态，
    /// 而玩家这一局已经打造的进度不该因为重开被悄悄抹掉，卸下 ≠ 清空库存"。
    ///
    /// 那时的"库存"是 `from_config` 塞满的 20 件——**开局就满**，
    /// 所以"重开保留库存"等于什么都没变，而"清空库存"会让第二局一件装备都没有。
    /// 铸造接通之后，库存不再是一个常量，而是**这一局铸出来的东西**：
    /// `owned` 与 `tier` 和 `Forge` 里的基础件篮、淬炼石是同一笔资产。
    ///
    /// 于是正确的语义正好相反：重开必须把 `owned` 与 `tier` 一起清掉。
    /// 只卸不铸位（把 `wearer` 清掉、`owned` 留着）的症状是
    /// **第二局开局就有一件 T3 破军在库存里**——它比第一局还强，
    /// 而 `docs/22` 的整张第一局表都建立在"起手一件基础件、零淬炼石"上。
    ///
    /// 与 [`crate::forge::Forge::reset`] 必须成对调用：两者清的是同一笔账，
    /// 只清一边会让"局内资源"这个概念裂成两半。
    pub fn reset_run(&mut self, tiers: &[TierCfg]) -> usize {
        let mut n = 0;
        for entry in &mut self.entries {
            n += entry.wearers.len();
            entry.wearers.clear();
            entry.copies = 0;
            entry.tier = 1;
            // 白值与触发器是按阶位算出来的**缓存**，阶位回到 1 就必须一起重算，
            // 否则面板上是一件 T1、打起来是 T3。
            // 调 `derive` 而不是在这里写一遍 T1 的倍率：T1 的 `stat_mult` 现在是 1.0，
            // 但这种"当前配置下恰好相等"的实现，正是它在配置改动时变成两条规则的地方。
            entry.derive(tiers);
        }
        n
    }

    /// 把库存里的装备补到全队 `n` 件，返回这次新穿上的件数。
    ///
    /// # `n` 仍然是**全队**件数
    ///
    /// 2026-12-04 全队上限（`per_team`）退役之后，`n` 只剩一个来源：
    /// `TOG_AUTO_EQUIP` 这个调试开关。玩家的手穿路径不走这里，
    /// 所以"每英雄三槽"不会被它限制——它只是"自动路径铺几件"的旋钮。
    ///
    /// 不给 `n` 一个默认上限是刻意的：`per_team` 退役的理由就是
    /// "别让一个隐藏常数替玩家决定他能穿几件"。
    ///
    /// # 分配规则不在这里
    /// 挑谁挑哪件由 [`tog_config::equipment::next_auto_equip`] 决定，
    /// 量具调的是同一个函数。2026-12-03 对账查出的分叉（实机一尊一件、
    /// 量具把一尊填满）就是各自实现一遍的结果。
    ///
    /// 可重复调用：已经穿着的不会被重复计入，所以它同时是"补齐"。
    pub fn auto_equip(&mut self, roster: &Roster, slots: &GearSlotsCfg, n: usize) -> usize {
        let god_protos: Vec<_> = roster.gods().iter().map(|g| g.proto).collect();
        let god_ids: Vec<u32> = roster.gods().iter().map(|g| g.id).collect();
        let gear_protos: Vec<_> = self.entries.iter().map(|e| e.cfg.target_proto).collect();
        // 分配给这一件、但 `equip` 拒了（该神同名到上限 / 三槽满），
        // 就把它在本轮标成 0。不加这个掩码的话，`next_auto_equip` 只看
        // "还有没有空闲份数"，会一直返回同一对 (件, 神)，循环不终止。
        let mut skip = vec![false; self.entries.len()];
        let mut worn = 0;
        while self.total_worn() < n {
            let free: Vec<u8> = self
                .entries
                .iter()
                .enumerate()
                .map(|(i, e)| if skip[i] { 0 } else { e.free_copies() })
                .collect();
            let per_god: Vec<u8> = god_ids
                .iter()
                .map(|id| u8::try_from(self.worn_on(*id).len()).unwrap_or(u8::MAX))
                .collect();
            let Some((gear, gi)) = tog_config::equipment::next_auto_equip(
                &god_protos,
                &per_god,
                &gear_protos,
                &free,
                slots,
            ) else {
                break;
            };
            if self.equip(gear, god_ids[gi], roster, slots).is_err() {
                skip[gear] = true;
                continue;
            }
            worn += 1;
        }
        worn
    }

    /// 单件装备的显示名：T1 只写名字，T2 起带中文阶位。
    ///
    /// # 为什么单独成一个方法
    /// HUD 摘要（[`Self::describe`]）与详情面板都要这一句，两处各拼一遍的话，
    /// "T1 不带罗马数字"这条约定迟早只在其中一处成立——症状是同一件装备
    /// 在右侧摘要里叫"破军"、点开却叫"破军I"，玩家会以为是两件。
    #[must_use]
    pub fn name_at(&self, index: usize) -> Option<String> {
        let e = self.entries.get(index)?;
        Some(if e.tier > 1 {
            format!("{}{}", e.cfg.name, roman(e.tier))
        } else {
            e.cfg.name.clone()
        })
    }

    /// 一尊神身上的装备名，给 HUD 用。没有则返回 `—`。
    ///
    /// 带阶位（`破军II`）：装备的强度有一半在阶位上，只写名字会让
    /// "我这件升到 T4 了"在面板上完全看不出来。
    #[must_use]
    pub fn describe(&self, god_id: u32) -> String {
        // `worn_on` 会把同一件重复 n 次（叠三件），直接 join 会得到
        // "破军·破军·破军"。合并成"破军×3"——玩家要读的是"我穿了三件同名"，
        // 而不是数三遍同一个名字。`worn_on` 按下标升序，同下标必然相邻。
        let mut counts: Vec<(usize, u8)> = Vec::new();
        for i in self.worn_on(god_id) {
            match counts.last_mut() {
                Some(last) if last.0 == i => last.1 += 1,
                _ => counts.push((i, 1)),
            }
        }
        let names: Vec<String> = counts
            .into_iter()
            .map(|(i, n)| {
                let base = self.name_at(i).unwrap_or_default();
                if n > 1 { format!("{base}×{n}") } else { base }
            })
            .collect();
        if names.is_empty() {
            "—".to_string()
        } else {
            names.join("·")
        }
    }

    /// 全队已穿装备的总战力当量（按阶位查 `pv_by_tier`）。
    ///
    /// 给 HUD 的"装备 150 PV"用。**它不是战斗数值**——战斗里的装备是
    /// 白值乘进属性 + 触发器真兑现。这个数只是让玩家知道"我这三件值多少"，
    /// 与 `docs/04 §4.2` 的当量口径同源。
    ///
    /// 按**份数**累加：叠三件同名就是三倍的 PV，与战斗里三份白值相加一致。
    #[must_use]
    pub fn pv_total(&self, pv: &tog_config::equipment::PvByTierCfg) -> u32 {
        self.entries
            .iter()
            .map(|e| {
                pv.get(e.tier)
                    .saturating_mul(u32::try_from(e.wearers.len()).unwrap_or(0))
            })
            .sum()
    }
}

/// 阶位的中文数字（1..=5）。超出范围原样返回阿拉伯数字。
///
/// 返回 `Cow` 而不是 `String`：1..=5 是编译期就知道的字面量，
/// 原来写 `match { 1 => "I", … }.to_string()` —— 先分配一次 `String`，
/// 调用方再 `format!` 又分配一次。这里是每件装备每次刷新面板两次分配，
/// 而这五次分支一个字节都不需要堆。
pub(crate) fn roman(tier: u8) -> std::borrow::Cow<'static, str> {
    use std::borrow::Cow;
    match tier {
        1 => Cow::Borrowed("I"),
        2 => Cow::Borrowed("II"),
        3 => Cow::Borrowed("III"),
        4 => Cow::Borrowed("IV"),
        5 => Cow::Borrowed("V"),
        // 走到这里说明阶位表的 `max_tier()` 超过 5，而 `roman` 没跟上。
        // 不 panic：面板上一件装备显示"6"比整个 HUD 崩掉好。
        _ => Cow::Owned(tier.to_string()),
    }
}
