//! 卡牌栏、卡牌商店、体力。
//!
//! # 这三样为什么在一个模块里
//! 它们共享同一条因果链：**体力 → 买卡 → 进卡牌栏**。拆成三个模块后，
//! "体力够不够"这条判定会被迫跨越三个模块的边界，读代码的人要在三处来回跳。
//! 放在一起之后，`buy()` 一个函数就能读完整个交易，也没有对外暴露新的可变入口。
//!
//! # 为什么数值全在 `economy.ron`
//! 起手 / 上限 / 每回合恢复 / 卡价 / 刷新价 / 卡牌格数都是**平衡数值**，
//! 按 `docs/07 §7` 一律不许写进代码。本文件只负责把 `StaminaCfg` 搬上屏幕并执行交易。
//!
//! # 卡面信息从哪来
//! 名称 / 角色 / 机制说明来自 `factions.ron` 的 `gods`；**词条**取本命阵营里
//! 乘法维度一致的那一条（`FactionsFile::native_tag`）；**共鸣**取 `dual_resonance`
//! 里含本阵营的那一对；**战技**直接来自 `god.art`（同一条也进战斗）。
//! 全部现场推导，不在代码里再抄一份词条表——
//! 抄一份的后果不是"多写几行"，是策划改 RON 之后卡面开始撒谎。
//!
//! 战技那一行是唯一一条"卡面与战斗共享同一个值"的信息：`Art::label()` 读的
//! 就是 `Art::trigger()` 用的 `when` / `burst`。所以改一个参数，卡面跟着变，
//! 不会出现"卡面写每 3 击、打起来是每 4 击"。
//!
//! # 交互约定
//! - `B`：开关商店（也可点右下角按钮）
//! - `F`：刷新候选（花 `reroll_cost` 点体力）
//! - `A`：买第一张买得起的卡
//! - 鼠标点击候选卡：直接买那一张
//!
//! 四个入口都收敛到 [`reroll`] 与 [`buy`] 两个函数，输入层只负责转发——
//! 这样"点击"和"按键"不可能出现两套规则（比如一边检查空位、一边忘了）。

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU64;

use crate::board::BoardShape;
use crate::board::Roster;
use crate::board::pantheon_color;
use crate::data::GameData;
use crate::deploy::{DRAG_SLOP, Deploy, DropAt, PlayRequest, cell_at_screen, trace};
use crate::forge::Forge;
use crate::gear::GearPool;
use crate::hud::{INK, INK_DIM, INK_HOT, LINE, PANEL, text_style};
use crate::pilot::Pilot;
use crate::run::Session;
use crate::state::AppState;
use tog_config::Config;
use tog_config::combat::ProtoKeyCfg;
use tog_config::shop::EffectKind;
use tog_core::shop::{CardKind, PityCfg, PityStreak, Request, ShopTable, Source};

/// 面板圆角。
const RADIUS: f32 = 6.0;

/// 商店面板底色：比普通面板更实。
///
/// 弹出层浮在棋盘正上方，0.78 的透明会让棋盘线穿过来，三张卡的边界就糊了。
/// 普通 HUD 面板贴在四角的暗背景上，可以透；弹出层必须压住底下。
const SHOP_PANEL: Color = Color::srgba(0.02, 0.03, 0.06, 0.96);

/// 卡面底色（可买）。
const CARD_BG: Color = Color::srgba(0.09, 0.11, 0.18, 0.94);

/// 买不起的卡：压暗而不是隐藏，玩家要看得见"差多少"。
const POOR_BG: Color = Color::srgba(0.06, 0.07, 0.10, 0.94);

/// 空槽（只有商店会有：买走的位留着，方便记"我买的是第几张"）。
const EMPTY_BG: Color = Color::srgba(0.14, 0.16, 0.22, 0.30);

/// 卡名用的近白色。比 `INK` 更亮，因为它压在花色底板上。
const CARD_NAME: Color = Color::srgb(0.97, 0.96, 0.93);

/// 警告色（"这一下没做成"）。比正红浅一档：它压在深色棋盘上，
/// 纯红在暗底上发闷，偏橙的珊瑚色才既醒目又不刺眼。
pub(crate) const WARN: Color = Color::srgb(1.00, 0.55, 0.44);

/// 觉醒色（白金）。
///
/// 比 `INK_HOT`（1.00, 0.82, 0.42）更亮、更接近白：金色的"更金"是量变，
/// 玩家在深色底上分不出两条黄色提示；**往白里推**才读得出"这一条不一样"。
const AWAKE_GOLD: Color = Color::srgb(1.00, 0.96, 0.74);

/// 商店里"这张牌的英雄已经上阵"的边缘高光。
///
/// 选青白而不是金：金色已经属于选中与觉醒，同一个颜色两种含义会让玩家
/// 分不清"我点过了"和"这张能合"。加粗到 2.6px 是因为卡在 132px 宽、
/// 三张并排时，1px 的亮边在 1280×720 下几乎看不见。
const DEPLOYED_EDGE: Color = Color::srgb(0.55, 0.94, 0.95);
const DEPLOYED_EDGE_W: f32 = 2.6;

/// 一张可招募的神祇卡。
///
/// 字段全是**卡面要显示的东西**，不是规则数据：等级、血量、倍率都不在这里，
/// 那些在 `tog-core` 与 `config/*.ron`。卡是"招募入口"，不是单位快照。
#[derive(Clone, Debug)]
pub struct Card {
    /// 神名。
    pub name: String,
    /// 行 id（`Metal` / `Wood` / `Water` / `Fire` / `Earth`）。
    ///
    /// 卡面显示的是单字名，但"打出到棋盘"要构造 `PantheonView`（需要 id 查配色），
    /// 单字名反查会撞名——8 个阵营的单字在改动后不一定唯一。
    pub pantheon_id: String,
    /// 阵营单字名（儒 / 释 / 道 …）。
    pub pantheon: String,
    /// 阵营全名（礼乐·儒门）——底部色带用。
    pub pantheon_full: String,
    /// 角色（核心 / 辅助 / 战术）。
    pub role: String,
    /// 属性原型（战士/法师/坦克/刺客/游侠/辅助）。
    ///
    /// 这是**卡面要写的第二个身份**，也是唯一一个会进战斗的身份：
    /// 角色（核心/辅助/战术）决定它在阵营里的位置，原型决定它怎么打。
    pub proto: ProtoKeyCfg,
    /// 原型的展示名，形如 `法师 · 法术`。
    ///
    /// 伤害类型目前在原型表里（`combat.ron` 的 `damage`），不在这里再存一份枚举：
    /// 卡面只需要一句话，存成渲染好的字符串比存两个字段少一次同步。
    pub proto_label: String,
    /// 本命词条名（礼序 / 轮转 / 丹成 …）。
    pub tag: String,
    /// 机制说明（一句话，来自配置的 `note`）。
    pub note: String,
    /// 所属共鸣名。没有配对时为空串。
    pub resonance: String,
    /// 立绘底色（跟随阵营）。
    pub color: Color,
    /// 战技（`tog_core::Art`）：这尊神"什么时候来一下"。
    ///
    /// 它进战斗、也上卡面。在它之前，同阶同原型的两尊神在战斗中逐位可互换：
    /// 卡面写着两个名字、两句不同的机制说明，打起来是一个人。
    /// 这里存**运行时类型**而不是配置枚举：卡是给玩家看的东西，
    /// 它上面的每一句文案都要能直接从同一个值生成（`Art::label`），
    /// 另存一份字符串就等于允许卡面与战斗各说一套。
    pub art: tog_core::Art,
    /// 商店阶位 1..=6（`docs/16 §4.2`）。
    ///
    /// 阶位是**门**，不是坡：它只决定"这个等级能不能刷到"，
    /// 不参与战力换算，也不改价格（一律 3 体力）。
    /// 卡面必须写出来——否则玩家升到 Lv5 看到 OODIN 与看到海姆达尔
    /// 的反应是一样的，而这两张牌的稀缺度差 20 倍。
    pub rank: u8,
    /// 价格（体力）。
    pub cost: u32,
    /// 是否中立（「江湖客」）。
    ///
    /// 这张卡打出棋盘后要变成 `PantheonView`，而中立的所有特殊结算
    /// （不吃相克、不计羁绊、借势吃最高档）都以这一位为开关。
    /// 在这里存一份而不是打出时再回查配置：卡池构造已经握有
    /// `pantheon.is_neutral`，回查只多一次可能查空的 id 匹配。
    pub is_neutral: bool,
    /// 是不是本行的「核心」。
    ///
    /// 与 `role` 那一行同时算出来，因为它们是同一个 `god.role` 的两种表达：
    /// `role` 给人看（"核心"两个字），`is_core` 给规则用（薪火加成、
    /// 将来的"核心阵亡全队崩溃"）。只存字符串的话，每个要判断它的地方
    /// 都得自己比中文字面量——那种代码第一次改文案就会静默失效。
    pub is_core: bool,
    /// 这尊英雄**在场**时，棋手每升一级额外返还多少经验（`docs/29 §7`）。
    ///
    /// 0 = 没有这条被动（108 尊里绝大多数）。在场判定按名字查
    /// [`Roster`](crate::board::Roster)——与 `CardPool::by_name` 同一条口径，
    /// 不为它另建一张"谁有被动"的表。
    ///
    /// 为什么是**在场**而不是**持有**：手牌是暂存区，玩家随时会卖掉它。
    /// 让一张躺在手里的牌持续给经验，等于"买了不用的牌也在打工"，
    /// 那条规则没法向玩家解释，也没法在界面上表示。
    pub xp_on_level_up: u32,
}

impl Card {
    /// 卡面副行：`儒 · 核心 · 5 阶`。
    ///
    /// 中立卡不写角色位：`客 · 客卿 · 3 阶` 里"客"与"客卿"是同一个意思，
    /// 并列只会让玩家以为漏看了某个字段。它真正需要说的是**它不在座次上**——
    /// 那是它全部特殊规则的来源（不吃相克、不计羁绊、借势）。
    fn subtitle(&self) -> String {
        if self.is_neutral {
            return format!("{} · 不在石碣 · {} 阶", self.pantheon, self.rank);
        }
        if self.rank == 0 {
            return format!("{} · {}", self.pantheon, self.role);
        }
        format!("{} · {} · {} 阶", self.pantheon, self.role, self.rank)
    }
}

/// 卡池：配置里全部 8 阵营 × 4 尊神。
///
/// 不预先分池、不按流派过滤——阵营锁定（`factions.ron` 的 `faction_lock`）落地时
/// 再加过滤器，现在多加一层只会让"为什么商店里只有这几张"变成需要解释的问题。
#[derive(Resource)]
pub struct CardPool(Vec<Card>);

impl CardPool {
    /// 整池的只读切片。
    ///
    /// `start_round` 要给 `reroll_offers` 一份池子，而它只读——开一个
    /// 只读出口，比把 `Vec` 字段改成 `pub(crate)` 更不容易被误改。
    pub(crate) fn cards(&self) -> &[Card] {
        &self.0
    }

    /// 按神名反查原始卡。
    ///
    /// 下阵要把单位还原成卡，而 `GodEntry` 只留了上阵必需字段（名字/阵营/等级/位置）。
    /// 卡面要显示的词条、共鸣、说明都在卡池里——不在这里查，就得把卡的全部字段
    /// 复制进 `GodEntry`，两处副本迟早不一致。
    pub(crate) fn by_name(&self, name: &str) -> Option<&Card> {
        self.0.iter().find(|c| c.name == name)
    }
}

#[cfg(test)]
impl CardPool {
    pub(crate) fn for_test(cards: Vec<Card>) -> Self {
        Self(cards)
    }
}

/// 一张装备牌。
///
/// # 它不复制装备数据，只指向库存里的下标
///
/// 卡面要写的名字、适配原型、适配神系，`GearPool` 里那一条全都有。
/// 存一份副本就等于允许"牌上写着破军、打出来给的是天书"——
/// 而这种错不会报错，它只会让玩家觉得"我记错了"。
#[derive(Clone, Debug)]
pub struct GearCard {
    /// `GearPool.entries` 的下标。
    pub idx: usize,
    /// 装备名（从配置抄一份，只为了不必每次都查库存）。
    pub name: String,
    /// 淬炼阶。起手一律 T1：给 T2 等于让开局白送一次淬炼。
    pub tier: u8,
    /// 适配原型：卡面要回答"给谁穿"。
    pub target_proto: ProtoKeyCfg,
    /// 适配神系（`factions.ron` 的 pantheon id）。
    pub pantheon: String,
}

impl GearCard {
    /// 卡面副行：`战士件 · 儒 · T1`。
    fn subtitle(&self) -> String {
        format!(
            "{}件 · {} · T{}",
            self.target_proto.name(),
            self.pantheon,
            self.tier
        )
    }
}

/// 一张效果牌。**只装已经有落点的那些**（见 `EffectKind`）。
#[derive(Clone, Debug)]
pub struct EffectCard {
    /// 配置 id。
    pub id: String,
    /// 中文名。
    pub name: String,
    /// 一句话说明（卡面用）。
    pub desc: String,
    /// 真正会做的事。
    pub kind: tog_config::shop::EffectKind,
}

/// 手牌上的一张牌。四态。
///
/// # 为什么不是一个带 `kind` 字段的大结构体
///
/// `Card` 有 15 个字段（名字、阵营、原型、战技、阶位……），装备牌要的是
/// 另一组（指向库存哪一件、适配原型），锦囊**一个字段都不需要**。
/// 塞进同一个结构体就必须给每一组都写 `Option`，于是"英雄牌没有 idx"
/// 这种事只能靠 `expect` 或注释保证——而那正是本项目已经推翻过两次的形状
/// （`PilotEffect` 的 7 个空转变体）。
///
/// # 锦囊为什么是 unit 变体
///
/// 它不带任何字段，因为"开出什么"由**开的那一刻的玩家等级**决定
/// （1–2 阶 / 3–4 阶 / 5–6 阶对应三档效果牌）。若在发出时就定死档位，
/// 玩家攒到 Lv5 才开的锦囊会退化成一张 Lv1 的牌——
/// 而攒着不开本来就是"策略"，不该被惩罚。
#[derive(Clone, Debug)]
pub enum HandCard {
    /// 英雄牌：上阵或同名转化。
    Hero(Card),
    /// 装备牌：打出即到手，并尝试穿给点中的那尊神。
    Gear(GearCard),
    /// 锦囊牌：打出翻成一张随机效果牌（同格替换，不消耗手牌位）。
    Trick,
    /// 效果牌：打出立即结算。
    Effect(EffectCard),
}

impl HandCard {
    /// 名字。手牌指纹与提示文案共用。
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Hero(c) => &c.name,
            Self::Gear(g) => &g.name,
            Self::Trick => "锦囊",
            Self::Effect(e) => &e.name,
        }
    }

    /// 英雄牌就取出它，其余返回 `None`。
    pub(crate) fn as_hero(&self) -> Option<&Card> {
        match self {
            Self::Hero(c) => Some(c),
            _ => None,
        }
    }

    /// 这一类牌的名字（提示文案用）。
    pub(crate) fn kind_label(&self) -> &'static str {
        match self {
            Self::Hero(_) => "英雄",
            Self::Gear(_) => "装备",
            Self::Trick => "锦囊",
            Self::Effect(_) => "效果",
        }
    }
}

/// 卡牌栏。固定 `hand_slots` 格，空格用 `None` 表示。
///
/// 存储仍是定长槽位：**槽位是规则，卡面是表现**。玩家看得见的只有手里那几张，
/// 但"还能不能再拿一张"必须有个确定的上限，否则 `buy()` 的判定就没有依据。
/// 空槽不上屏（见 [`spawn_hand_row`]），这是表现层的选择，不是规则层的。
///
/// # 手牌从左到右
///
/// 槽位顺序就是玩家看到的左右顺序（[`fill_hand`] 从小到大铺）。
/// 新牌一律追加到**现有最右一张的右边**，而不是去填左边刚打出去留下的洞——
/// 否则"打掉第一张、买一张"会让新牌闪到最左边，玩家以为货架顺序乱了。
/// 只有右边已经顶到上限时才回退填最早的空位（此时画面仍然是从左到右连续的一排）。
#[derive(Resource)]
pub struct Hand {
    /// 槽位。四态见 [`HandCard`]。
    pub slots: Vec<Option<HandCard>>,
}

impl Hand {
    /// 从左往右第一个空槽。**只回答"有没有地方"**，不决定新牌放哪儿。
    pub(crate) fn free_slot(&self) -> Option<usize> {
        self.slots.iter().position(Option::is_none)
    }

    /// 新牌该落的槽位：最右一张之后；右边没位置时再回到最早的空格。
    ///
    /// 与 [`Self::free_slot`] 分开，是因为"能不能放"与"放在哪儿"是两个问题：
    /// 前者关心空位总数，后者关心玩家看到的左右顺序。
    pub(crate) fn append_slot(&self) -> Option<usize> {
        match self.slots.iter().rposition(|s| s.is_some()) {
            // 空手牌从最左格开始，和过去一致。
            None => (!self.slots.is_empty()).then_some(0),
            Some(last) if last + 1 < self.slots.len() => Some(last + 1),
            Some(_) => self.free_slot(),
        }
    }

    /// 手里的全部牌，按槽位顺序。
    pub(crate) fn cards(&self) -> impl Iterator<Item = &HandCard> {
        self.slots.iter().filter_map(Option::as_ref)
    }

    /// 手里的**英雄牌**。
    ///
    /// 手牌指纹与"同名转化"都只关心英雄：装备牌同名不该被当成合成，
    /// 而锦囊连名字都一样（都叫"锦囊"）——把它们的名字放进指纹，
    /// 会让"打出一张锦囊"看起来像"手里的牌没变"。
    pub(crate) fn heroes(&self) -> impl Iterator<Item = &Card> {
        self.cards().filter_map(HandCard::as_hero)
    }

    /// 已占用的格数（含装备牌与锦囊）。
    pub(crate) fn len(&self) -> usize {
        self.cards().count()
    }

    /// 取走某一槽的卡（打出）。
    pub(crate) fn take(&mut self, slot: usize) -> Option<HandCard> {
        self.slots.get_mut(slot).and_then(Option::take)
    }

    /// 放回一张卡（下阵回收）。满时返回 `false`，卡不落地。
    pub(crate) fn push(&mut self, card: HandCard) -> bool {
        match self.append_slot() {
            Some(slot) => {
                self.slots[slot] = Some(card);
                true
            }
            None => false,
        }
    }

    /// 能不能再塞一张。给"发牌前先问一句"的地方用，避免先把牌造出来又丢掉。
    pub(crate) fn has_room(&self) -> bool {
        self.free_slot().is_some()
    }

    /// 手牌的内容指纹。变了才重建卡面。
    fn signature(&self) -> String {
        self.cards()
            .map(|c| format!("{}:{}", c.kind_label(), c.name()))
            .collect::<Vec<_>>()
            .join("|")
    }
}

/// 商店。
///
/// # 这里存的每一样东西都有消费者
///
/// `turn` / `reroll_count` 进种子；`held` 决定持有上限；`table` 决定阶位与类别；
/// `pity` 决定保底。少一样，对应的机制就静默失效——
/// 而"商店偶尔不出好牌"这种症状，没人会怀疑到"种子少了一个分量"头上。
#[derive(Resource)]
pub struct Shop {
    /// 是否展开。
    pub open: bool,
    /// 候选卡（已买走的位留 `None`，不塌缩——位置固定，玩家才不会扑空）。
    pub offers: Vec<Option<Card>>,
    /// 本局已推进的回合数。进种子，也当保底的"波"计数。
    pub turn: u32,
    /// 同一回合内第几次刷新。进种子——少了它，同一回合连刷会得到同一手牌。
    pub reroll_count: u32,
    /// 本局已补过几次货（买走一格补一格）。
    ///
    /// 进种子的第四个分量。少了它，同一回合连买两张会补出两张一样的牌——
    /// `turn` / `reroll_count` 在那两次之间一个都没变。
    pub refills: u32,
    /// 刚买走、等着补货的格子下标。
    ///
    /// [`buy`] 只记账，补货由 [`refill_purchased`] 结算：`buy` 有三个调用点，
    /// 其中"点卡面"那个 observer 拿不到卡池与棋手，把补货塞进 `buy`
    /// 就要给它再加四个参数——而 `ctx.rs` 的规矩是不靠 allow 绕过参数上限。
    pending_refill: Vec<usize>,
    /// 每尊神本局已持有几张（手牌 + 场上）。
    pub held: std::collections::HashMap<String, u8>,
    /// 每尊神的持有上限（`shop.ron` 的 `pools.hero_hold_cap`）。
    hold_cap: u8,
    /// 阶位 × 类别概率表。
    table: ShopTable,
    /// 保底计数。
    pity: PityStreak,
    /// 货架格数（来自 `economy.ron` 的 `shop.candidates`）。
    offer_count: usize,
    /// 局种子。固定是为了截图与录像可复现，与战斗的确定性约束同一条理由。
    run_seed: u64,
}

impl Shop {
    /// 第一张买得起且还在货架上的卡。
    fn affordable(&self, stamina: u32) -> Option<usize> {
        self.offers
            .iter()
            .position(|o| o.as_ref().is_some_and(|c| c.cost <= stamina))
    }
}

/// 体力：回合内的行动资源。
#[derive(Resource)]
pub struct Stamina {
    /// 当前值。
    pub current: u32,
    /// 上限。
    pub max: u32,
    /// 每回合恢复。
    pub per_turn: u32,
    /// 刷新一次的费用。
    pub reroll_cost: u32,
}

/// 一行临时提示（"体力不足" / "手牌已满" / "回合开始"）。
///
/// 用 `ttl` 自减而不是队列：这些提示的语义是"刚刚发生了什么"，
/// 堆叠三条只会让玩家一条都读不到。
#[derive(Resource, Default)]
pub struct Toast {
    /// 文本。
    pub text: String,
    /// 剩余秒数。
    pub ttl: f32,
    /// 是不是一条"没做成"的提示。
    ///
    /// 三类提示混用同一条时，玩家读到的都是"有字冒出来"：
    /// "已购入 关胜"和"上阵已满"长得一样。拒绝必须一眼可辨——
    /// 玩家的第一反应是"我这一下有没有生效"，颜色回答的就是这个问题。
    pub warn: bool,
    /// 是不是一条庆祝提示（觉醒）。金色，比普通提示多停一会儿。
    pub awake: bool,
}

impl Toast {
    /// 显示一条提示。
    pub(crate) fn show(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.ttl = 2.6;
        self.warn = false;
        self.awake = false;
    }

    /// 显示一条"没做成"的提示。
    pub(crate) fn warn(&mut self, text: impl Into<String>) {
        self.show(text);
        self.warn = true;
        // 拒绝要多留一会儿：它附带一条"接下来该怎么做"，
        // 而玩家此刻正在疑惑，读得比平常慢。
        self.ttl = 3.4;
    }

    /// 显示一条"觉醒"提示。
    ///
    /// 第三态的理由：觉醒是一局里最重的一次正反馈，如果它和"已购入 关胜"
    /// 同色同字号，玩家会把它当成又一条流水账滑过去。金色 + 更长的停留
    /// 是这一件事配得上的分量。
    pub(crate) fn awake(&mut self, text: impl Into<String>) {
        self.show(text);
        self.awake = true;
        self.ttl = 4.2;
    }
}

/// 卡牌 UI 的文本格子。
///
/// 与 `hud.rs` 的 `HudSlot` 同构：一个枚举 + 一次查询，避开 N 个 `Without<…>` 链。
/// 卡面里的字**不在这里**——卡是动态重建的实体树，字随卡走，
/// 不需要每帧比字符串（见 [`spawn_card`]）。
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum CardUi {
    /// 体力数字。
    Stamina,
    /// 体力说明（下回合 +N）。
    StaminaHint,
    /// 商店标题右侧的提示行。
    Toast,
    /// 「升级棋手」按钮文字（能量 → 经验）。
    XpButton,
    /// 按钮下方的等级/经验进度。
    XpHint,
}

/// 商店候选卡的背景，随"买得起 / 买不起"变色。
#[derive(Component, Clone, Copy)]
struct OfferBg(usize);

/// 商店根节点：只切 `Display`，不重建整棵子树。
///
/// `pub(crate)` 是因为 `sale.rs` 要判断"右键拖到商店面板松手"：
/// 判定读的是这块节点的屏幕矩形，不是重写一份坐标常量。
#[derive(Component)]
pub(crate) struct ShopRoot;

/// 商店候选行。买完/刷新后整行重建——卡面内容变了，改文本没有意义。
#[derive(Component)]
struct ShopRow;

/// 手牌行。有牌才建，牌变了就整行重建。
///
/// 为什么不保留 `hand_slots` 个空槽、只切换显隐：
/// 空槽会把手牌栏撑成一排"还没抽到的位子"，玩家的第一眼是"我缺了 7 张"，
/// 而不是"我手里有 1 张"。参考图里手牌是**按持有量生长**的，不是棋盘格。
#[derive(Component)]
struct HandRoot;

/// 手牌卡根实体。重建时要按它清场——只清卡，不清栏。
///
/// 带槽位索引：点击要回写"哪一格被选中"，而卡面是按实牌顺序铺的，
/// 中间可能有空槽，不能用铺排序号当槽位。
#[derive(Component)]
pub(crate) struct HandSlot(pub(crate) usize);

/// 卡牌的"未选中"描边色。
///
/// 选中态以前靠整行重建来换颜色，代价是**实体换了**——而 picking 的连击计数
/// 是按实体记的（`PointerState.clicking: EntityHashMap`）。重建之后第二次点击
/// 落到新实体上，`count` 从 1 重新开始，于是双击永远被当成两次单击：
/// 第一下选中、第二下取消，牌纹丝不动。症状就是"双击没反应"，且没有任何日志。
///
/// 所以描边必须原地改：把底色存进组件，选中/取消只是在两个色值之间来回写。
#[derive(Component)]
struct CardBorder(Color);

/// 商店按钮。也是右键拖拽出售的落点之一（见 `sale.rs`）。
#[derive(Component)]
pub(crate) struct ShopButton;

/// 「升级棋手」按钮。挂标记只为 observer 能挂在同一实体上。
#[derive(Component)]
struct PilotUpgradeButton;

/// 「棋手天赋」按钮。
#[derive(Component)]
struct PilotBookButton;

/// 天赋一览的根节点（全屏居中容器，常驻 + 切 `Display`）。
///
/// `pub(crate)`：`hud.rs` 的"三选一挂起时收起其他浮层"要按它关面板——
/// 而那块面板与三选一抢的是同一片屏幕中央。
#[derive(Component)]
pub(crate) struct PilotBookRoot;

/// 天赋一览的正文容器。每次打开重建，内容随 `Pilot` 变。
#[derive(Component)]
struct PilotBookBody;

/// 上一次建卡面时用的内容指纹。变了才重建。
#[derive(Resource, Default)]
struct UiSig {
    hand: Option<String>,
    shop: Option<String>,
}

// ── 系统参数 ──────────────────────────────────────────────────────────
//
// 卡牌侧有这么两包东西：**看清一屏要读的** 与 **按键能改的**。
// 它们的字段几乎一样，差别就在可写性上——而这个差别不能抹掉：
// 把两者合成一个带 `ResMut` 的结构体，`refresh_card_ui` 就会被迫声明
// 写权限，于是它和任何读商店/手牌的系统都不能并行，
// 而"重画一屏"本来只需要读。
//
// 同名的字段放在两个包里是刻意的：一侧读、一侧写，读者一眼看得出
// "这个系统能改什么"。

/// 卡牌 UI 的只读来源。
#[derive(SystemParam)]
struct CardWorld<'w> {
    /// 商店候选与开关。
    shop: Res<'w, Shop>,
    /// 手牌栏。
    hand: Res<'w, Hand>,
    /// 待放置的槽位（手牌上的选中态）。
    deploy: Res<'w, Deploy>,
    /// 上阵阵容：货架高光要读它，但不改它。
    roster: Res<'w, Roster>,
    /// 体力。
    stamina: Res<'w, Stamina>,
    /// 棋手（阶位上限与人口）。
    pilot: Res<'w, Pilot>,
    /// 配置与规则。
    data: Res<'w, GameData>,
    /// 提示行。
    toast: Res<'w, Toast>,
}

/// 卡牌 UI 的节点查询。
///
/// 六个 `Entity` 查询带标记、三个带 `&mut`。分开写本来是九个参数，
/// 而这九个只在一个系统里用——收成一份之后，`refresh_card_ui` 的签名
/// 只剩"读什么、改什么、发什么命令"，与业务顺序无关的东西不再占位置。
#[derive(SystemParam)]
struct CardNodes<'w, 's> {
    /// 手牌行根节点。
    hand_root: Query<'w, 's, Entity, With<HandRoot>>,
    /// 商店候选行的根节点。
    shop_row: Query<'w, 's, Entity, With<ShopRow>>,
    /// 已生成的手牌实体（重建时要删）。
    hand_cards: Query<'w, 's, Entity, With<HandSlot>>,
    /// 已生成的候选实体（重建时要删）。
    offer_cards: Query<'w, 's, Entity, With<OfferBg>>,
    /// 商店面板根节点（显隐）。
    root: Query<'w, 's, &'static mut Node, With<ShopRoot>>,
    /// 卡面上的文字。
    texts: Query<'w, 's, (&'static CardUi, &'static mut Text, &'static mut TextColor)>,
    /// 候选卡的底色（买得起 / 买不起）。
    ///
    /// `Without<CardUi>` 是必需的：这两个查询都碰 `&mut Text`/背景色一类的东西，
    /// 只有互相声明"不含对方的标记"才能让 Bevy 静态证明不冲突。
    offer_bgs: Query<'w, 's, (&'static OfferBg, &'static mut BackgroundColor), Without<CardUi>>,
}

/// 按键能改的卡牌状态。
///
/// 与 [`CardWorld`] 的区别只有一处：这里的商店、手牌、体力、提示是 `ResMut`。
#[derive(SystemParam)]
struct CardWallet<'w> {
    /// 商店候选与开关。
    shop: ResMut<'w, Shop>,
    /// 手牌栏。
    hand: ResMut<'w, Hand>,
    /// 体力。
    stamina: ResMut<'w, Stamina>,
    /// 提示行。
    toast: ResMut<'w, Toast>,
    /// 牌池（买卡时按它取配置）。
    pool: Res<'w, CardPool>,
    /// 配置与规则。
    data: Res<'w, GameData>,
    /// 棋手：买经验时改它，买卡时读阶位上限。
    pilot: Res<'w, Pilot>,
    /// 阵容：买卡前要确认还有空位。
    roster: Res<'w, Roster>,
}

/// 卡牌插件。
pub struct CardPlugin;

impl Plugin for CardPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PreStartup, init_cards)
            .init_resource::<UiSig>()
            .add_message::<SpecialPlay>()
            .add_message::<EquipRequest>()
            .add_systems(Startup, setup_card_ui)
            .add_systems(
                Update,
                (
                    // 买卡 / 买经验读的是 `Sync` 刚写好的刷新价与手牌格，
                    // 所以它们排在同一组里，顺序由 `FlowPlugin` 的
                    // `configure_sets(Update, (Derive, Input).chain())` 统一声明。
                    card_hotkeys.in_set(crate::state::SimSet::Input),
                    buy_pilot_xp.in_set(crate::state::SimSet::Input),
                    pilot_book_hotkey.in_set(crate::state::SimSet::Input),
                    // 非英雄牌的结算与买卡同一个时序：都在 `Input` 组、
                    // 都在 `refresh_card_ui` 之前，于是"牌用掉了"与
                    // "手牌栏重画"在同一帧里成立。
                    // 放到 `Derive` 组会让手牌栏晚一帧更新——玩家看到
                    // 那张牌还在原地闪一下，然后消失。
                    resolve_special_plays.in_set(crate::state::SimSet::Input),
                    // 装备牌的结算。与上面同一个组、同一条理由（都在 `Input`、
                    // 都在 `refresh_card_ui` 之前）。
                    resolve_equip_requests.in_set(crate::state::SimSet::Input),
                    // 自动局里没人点牌，所以非英雄牌要靠这一条自动用掉。
                    // 排在结算之前（同一组内靠插入顺序）——不保证也只是一帧的事。
                    auto_use_special.in_set(crate::state::SimSet::Input),
                    // 起手没有英雄牌，自动局必须先买人才能开战。
                    // 与布阵共用 `TOG_AUTO_DEPLOY`：能自动布阵的人才谈得上自动买牌。
                    auto_buy.in_set(crate::state::SimSet::Input),
                    // 买不到才刷：排在 `auto_buy` 之后，同一帧里"能买就不刷"由
                    // `auto_refresh` 自己的判据保证（它也调 `auto_buy_pick`）。
                    auto_refresh.in_set(crate::state::SimSet::Input),
                    // 补货排在所有买卡入口之后、刷新**之前**。
                    //
                    // 前后各有一个理由，缺一条都会丢单：
                    // - 在买卡之后：同一帧内买走 → 补上，玩家看不到空位。
                    // - 在刷新之前：`reroll_offers` 会清空补货队列（整排换掉，
                    //   旧下标已无意义）。排在刷新之后的话，同一帧里
                    //   "买一张 → 自动刷一次"就等于把那格的补货吞掉。
                    //   实测正是这个顺序丢了 8 单补货（13 次成交只补了 5 次）。
                    refill_purchased
                        .in_set(crate::state::SimSet::Input)
                        .after(card_hotkeys)
                        .after(auto_buy)
                        .before(auto_refresh),
                    sync_talent_effects.in_set(crate::state::SimSet::Derive),
                    sync_roster_capacity.in_set(crate::state::SimSet::Derive),
                    refresh_card_ui,
                    refresh_pilot_book,
                    debug_open_talent_book,
                    sync_selection,
                    tick_toast,
                ),
            )
            // 开战就收摊：战斗阶段按 A/F/B 不应该还在买卡
            .add_systems(OnEnter(AppState::Battle), |mut shop: ResMut<Shop>| {
                shop.open = false;
            })
            // 回合推进：离开结算 = 进入下一回合，体力在这里恢复
            .add_systems(OnExit(AppState::Reward), grant_stamina);
    }
}

/// 把 `shop.ron` 的起手卡组填进手牌槽（从 0 号槽开始，顺序即配置顺序）。
///
/// # 为什么反查用「行 + 角色位 + 阶位 + 原型」而不是神名
/// 写死"关胜"的话，改名/换阵容时这里不会报错，只会**静默少一张牌**——
/// 而"起手只有两张"看起来像设计，不像 bug。
///
/// # 为什么这里的定位逻辑不自己写一遍 filter
///
/// 定位的唯一实现在 `StartCardCfg::candidates`，`check_shop` 用同一个函数
/// 证明"恰好一尊"。两边各写一遍的后果不是报错，是**校验说唯一、填充取了另一尊**：
/// 两个函数都自认正确，玩家看到的是"起手给的神和策划写的不一样"。
///
/// # 为什么抽成函数
/// 开局与"重开一局"必须填出**一模一样**的手牌。两份实现迟早分叉，
/// 而分叉的症状是"第二局起手比第一局少一张"，第一次遇到会以为是随机。
fn fill_start_deck(config: &Config, pool: &[Card], slots: &mut [Option<HandCard>], seed: u64) {
    slots.fill(None);
    let mut written = 0usize;
    for item in &config.shop.start_deck {
        let pantheon = config
            .factions
            .pantheons
            .iter()
            .find(|p| p.id == item.pantheon)
            .unwrap_or_else(|| {
                panic!(
                    "起手卡组引用了不存在的行 {}（Config::validate 本应拦住）",
                    item.pantheon
                )
            });
        // 切片模式把"恰好一尊"写成代码而不是注释：多一尊、少一尊都走同一条 panic，
        // 不再有"取第一个"这条路可走。
        let hits = item.candidates(pantheon);
        let [god] = hits.as_slice() else {
            panic!(
                "起手卡组定位不是恰好一尊：{} 匹配到 {} 尊（check_shop 本应拦住）",
                item.locator(),
                hits.len()
            );
        };
        let name = god.name.clone();
        let card = pool
            .iter()
            .find(|c| c.name == name)
            .cloned()
            .unwrap_or_else(|| panic!("卡池里没有 {name}"));
        for _ in 0..item.count {
            if written < slots.len() {
                slots[written] = Some(HandCard::Hero(card.clone()));
                written += 1;
            }
        }
    }
    // 装备牌接在英雄牌后面。两者是并列的（`shop.ron` 的 `start_gear`
    // 与 `start_deck`），不是互斥——"三件装备 + 一对同名"这种开局
    // 下一轮很可能想试，所以顺序写死成"先英雄后装备"，不按需穿插。
    let rest = written.min(slots.len());
    fill_start_gear(config, &mut slots[rest..], seed);
}

/// 起手装备的进程级种子。
///
/// # 为什么不是写死一个常量
///
/// 原先种子写死，20 件成装里只有一件（冰心）会作为起手牌出现，
/// 玩家开了十局拿到十张冰心，而代码注释把它称作"随机"。
/// 这是**静默失效**：配置里 `start_gear: 1` 看着像随机发牌，
/// 量具与截图也都对得上，只有真的连开两局的人才会发现。
///
/// 默认基线取系统熵（单调时钟 + 进程号），每次发牌再叠一个递增序号：
/// 同一进程内重开一局也换牌，不同进程之间更不会重样。
/// `TOG_START_SEED` 固定基线后，第 N 次发牌在两次运行间完全一致——
/// 截图与量具要 diff，靠的就是这条可复现路径，不能靠"每次都撞巧"。
static START_SEED_BASE: OnceLock<u64> = OnceLock::new();
static START_SEED_SEQ: AtomicU64 = AtomicU64::new(0);

fn start_seed_base() -> u64 {
    *START_SEED_BASE.get_or_init(|| {
        if let Some(fixed) = crate::flags::get().start_seed {
            return fixed;
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x5EED_0C0F_FEE1_D00D, |d| d.as_nanos() as u64);
        split_mix(nanos ^ (std::process::id() as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
    })
}

/// 取下一次起手发牌的种子。序号进 splitmix 而不是直接异或：
/// 连续整数异或只改低位，洗出来的牌会明显偏向某几件。
fn next_start_seed() -> u64 {
    let seq = START_SEED_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    split_mix(start_seed_base().wrapping_add(seq.wrapping_mul(0x9E37_79B9_7F4A_7C15)))
}

/// 往手牌里塞 `start_gear` 张随机装备牌，返回实际塞进去的张数。
///
/// `seed` 由调用方给（`next_start_seed()`），函数本身保持纯函数：
/// 同一份配置 + 同一颗种子 = 同一手牌，单测才能钉住"20 件件件可能"这类性质。
/// 把熵直接读进这个函数的话，测试就只能断言"看起来差不多"，
/// 而"永远只发第一件"这种 bug 恰恰在统计上过得去。
///
/// # 为什么按原型轮转挑
///
/// 三件都挑成战士件时，玩家买到的是三个法师就一件都穿不上——
/// 而卡面确实写着"战士件"，于是这局看起来像"运气差"，
/// 而不是"开局自己发了一手用不了的牌"。
/// 先保证每个原型各来一件，剩下的名额再补第二件同原型。
fn fill_start_gear(config: &Config, slots: &mut [Option<HandCard>], seed: u64) -> usize {
    let gears = &config.equipment.gear;
    let want = usize::from(config.shop.start_gear);
    if want == 0 || gears.is_empty() || slots.is_empty() {
        return 0;
    }

    // 按下标做一次 splitmix 再排序，等价于"用这颗种子洗牌"，
    // 但不引入 `rand` 依赖：洗牌结果完全由 `seed` 决定，不碰全局 RNG。
    let mut order: Vec<usize> = (0..gears.len()).collect();
    order.sort_by_key(|i| split_mix(seed ^ (*i as u64)));

    let mut picked: Vec<usize> = Vec::new();
    let mut seen_proto: Vec<ProtoKeyCfg> = Vec::new();
    // 两轮：第一轮"每种原型各一件"，第二轮"补满"。
    // 只写第一轮的话，原型比 `want` 少时才够；只写第二轮的话，
    // 前两件可能是同一原型——而"轮到第三件才穿得上"正是要避免的那种开局。
    for pass in 0..2 {
        for &i in &order {
            if picked.len() >= want {
                break;
            }
            // 第二轮从同一个 `order` 重头扫，**必须跳过第一轮已经拿过的下标**：
            // 否则原型比 `want` 少时（现在 20 件只有 5 个原型，`start_gear`
            // 一改到 6 就会撞上）第二轮的 `order[0]` 会把自己再发一次，
            // 玩家手里于是有两张指向同一件库存的牌——第二张永远穿不上，
            // 而一张"点了没反应"的牌比少发一张更难查。
            if picked.contains(&i) {
                continue;
            }
            if pass == 0 && seen_proto.contains(&gears[i].target_proto) {
                continue;
            }
            seen_proto.push(gears[i].target_proto);
            picked.push(i);
        }
    }

    let n = picked.len().min(slots.len());
    for (k, idx) in picked.into_iter().take(n).enumerate() {
        let g = &gears[idx];
        slots[k] = Some(HandCard::Gear(GearCard {
            idx,
            name: g.name.clone(),
            // 一律 T1：起手给 T2 等于白送一次淬炼，
            // 而"精英房值不值得打"（第一局装备层唯一的决策）会被这件事冲掉。
            tier: 1,
            target_proto: g.target_proto,
            pantheon: g.pantheon.clone(),
        }));
    }
    n
}

/// 一次 splitmix64。只用来把下标打散成可复现的伪随机序。
fn split_mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// 重开一局：手牌回到起手卡组、体力回到起手值、商店重新开张。
///
/// 抽出来而不是在 `state.rs` 里重写一遍：这三件事的判据都在本模块，
/// 重写就意味着"重开后的商店"和"开局第一家店"用的是两套算法。
///
/// 体力要过 `pilot`（棋手的起手/每回合修正）：在这里再抄一遍 `cfg.start`
/// 会让第二局起手忽然变成"没有棋手"的那一档——而症状只在重开之后出现，
/// 第一局永远是正常的。
pub(crate) fn reset_run_start(
    config: &Config,
    pool: &CardPool,
    hand: &mut Hand,
    stamina: &mut Stamina,
    shop: &mut Shop,
    pilot: &Pilot,
) {
    fill_start_deck(config, &pool.0, &mut hand.slots, next_start_seed());
    stamina.current = pilot.stamina_start(config);
    stamina.per_turn = pilot.stamina_per_turn(config);
    shop.turn = 0;
    shop.reroll_count = 0;
    shop.refills = 0;
    shop.pending_refill.clear();
    shop.held.clear();
    shop.pity = PityStreak::default();
    let pity_cfg = PityCfg {
        pantheon_misses: config.shop.pity.pantheon_misses,
        rank_drought_waves: config.shop.pity.rank_drought_waves,
    };
    // 开局这一手没有 `Roster` 可看（还没上阵任何人），教学货架无从挑牌，
    // 所以给 `None`：第 1 波开战前的 `start_round` 会补上。
    reroll_offers(shop, &pool.0, 1, 2, pity_cfg, None, None);
}

/// 从配置建卡池、手牌、商店、体力。
///
/// 要读 `Pilot`：体力两条腿（起手、每回合恢复）都有棋手修正。
/// 这个资源由 `main` 在构建 App 时插入，早于一切系统，所以 `Startup` 读得到——
/// 与 `build_roster` 曾经读不到的那个坑不同（见函数尾部的注释）。
fn init_cards(mut commands: Commands, data: Res<GameData>, pilot: Res<crate::pilot::Pilot>) {
    let cfg = data.config.economy.stamina;
    let factions = &data.config.factions;

    let mut pool = Vec::new();
    for pantheon in &factions.pantheons {
        // 本命词条与共鸣是**阵营级**的，四尊神共用同一个。
        // 逐神写一份只会让 RON 变成四倍长，而且改一处漏三处。
        let tag = factions
            .native_tag(pantheon)
            .map(|t| t.name.clone())
            .unwrap_or_default();
        let resonance = factions
            .resonance_of(&pantheon.id)
            .map(|r| r.name.clone())
            .unwrap_or_default();
        let color = pantheon_color(&pantheon.id);
        for god in &pantheon.gods {
            // 原型的伤害类型是卡面信息里唯一"玩家必须知道、但不写在名字里"的一条：
            // 法师打的是抗性，物理系打的是物防。不写出来的话，
            // 玩家会拿"攻击 68 的坦克"去比"法术 129 的法师"，然后得出错误的强弱结论。
            let proto = data.config.combat.prototype(god.proto).unwrap_or_else(|| {
                panic!(
                    "原型 {:?} 不在 combat.ron（Config::validate 本应拦住）",
                    god.proto
                )
            });
            // 卡面这一行给出**三条定位**（距离·伤害·功能），
            // 而不是"战士 · 物理"：后者只说了伤害腿，
            // 玩家读不到"它必须贴脸才能打"，也就没有布阵依据。
            let role_line = tog_core::BattleRole::of(
                proto.range,
                god.damage
                    .map_or_else(|| proto.damage.to_kind(), |d| d.to_kind()),
                god.func.to_func(),
            )
            .label();
            pool.push(Card {
                name: god.name.clone(),
                pantheon_id: pantheon.id.clone(),
                pantheon: pantheon.name.clone(),
                pantheon_full: pantheon.full_name.clone(),
                role: role_name(&god.role),
                proto: god.proto,
                proto_label: role_line,
                tag: tag.clone(),
                note: god.note.clone(),
                resonance: resonance.clone(),
                color,
                art: god.art.to_art(),
                rank: god.rank,
                cost: cfg.card_cost,
                is_neutral: pantheon.is_neutral,
                // 与上面 `role_name(&god.role)` 同一个来源、同一个判断时刻。
                is_core: god.role == "Core",
                // 在场时给棋手升级返还经验（朱武的「神机」）。抄一份而不是
                // 每次回查 `factions.ron`：卡池已经是"配置 → 运行时"的那次搬运，
                // 在这里多搬一个 `u32` 比给 `Pilot` 再开一条配置查询路径便宜。
                xp_on_level_up: god.xp_on_level_up,
            });
        }
    }
    let pool_len = pool.len();

    // 概率表从配置搬进规则层。搬的是**数据**不是引用：
    // `ShopTable` 在构造时就把行和验成 10000，之后每次抽样都不必再查。
    let rank_pct: Vec<[u32; 6]> = data
        .config
        .shop
        .rank_table
        .iter()
        .map(|r| {
            let mut row = [0u32; 6];
            for (i, v) in r.ranks.iter().take(6).enumerate() {
                row[i] = *v;
            }
            row
        })
        .collect();
    let cat_pct: Vec<[u32; 4]> = data
        .config
        .shop
        .category_table
        .iter()
        .map(|r| [r.hero, r.gear, r.effect, r.talent])
        .collect();
    let table = ShopTable::new(&rank_pct, &cat_pct)
        .unwrap_or_else(|e| panic!("shop.ron 的概率表非法（Config::validate 本应拦住）：{e}"));

    let mut shop = Shop {
        open: std::env::var("TOG_SHOP").is_ok(),
        offers: Vec::new(),
        turn: 0,
        reroll_count: 0,
        refills: 0,
        pending_refill: Vec::new(),
        held: std::collections::HashMap::new(),
        hold_cap: data.config.shop.pools.hero_hold_cap,
        table,
        pity: PityStreak::default(),
        offer_count: data.config.economy.shop.candidates as usize,
        run_seed: 0x5EED_0C0F_FEE1_D00D,
    };
    let pity_cfg = PityCfg {
        pantheon_misses: data.config.shop.pity.pantheon_misses,
        rank_drought_waves: data.config.shop.pity.rank_drought_waves,
    };
    reroll_offers(&mut shop, &pool, 1, 2, pity_cfg, None, None);

    let mut slots = vec![None; usize::from(cfg.hand_slots)];
    fill_start_deck(&data.config, &pool, &mut slots, next_start_seed());
    println!(
        "▶ 起手牌：{}",
        slots
            .iter()
            .flatten()
            .map(|c| c.name().to_string())
            .collect::<Vec<_>>()
            .join(" / ")
    );
    // 开发期开关：`TOG_DEMO_HAND=n` 直接塞 n 张不同的牌。
    // 折叠只在 7~8 张时才发生，而"买到 8 张"要按 7 次 A——人手验证可以，
    // 截图验证不行。和 `TOG_DEMO_LEVELS` 同一条理由：可复现的画面才是证据。
    if let Ok(n) = std::env::var("TOG_DEMO_HAND") {
        let n = n.parse::<usize>().unwrap_or(0).min(slots.len());
        for (i, slot) in slots.iter_mut().enumerate().take(n) {
            *slot = pool.get(i % pool.len().max(1)).cloned().map(HandCard::Hero);
        }
    }

    let hand_count = slots.iter().filter(|s| s.is_some()).count();
    commands.insert_resource(CardPool(pool));
    commands.insert_resource(Hand { slots });
    commands.insert_resource(shop);
    // 体力两条腿都过棋手：起手与每回合恢复。此前它们直接抄 `economy.ron`，
    // 于是祭司的 `StaminaStart(3)`/`StaminaPerTurn(1)` 与守炉人的
    // `StaminaStart(-4)` 一条都没落地——四位棋手里有两位的代价或收益
    // 只在配置文件里存在（`docs/18 §6.19`）。
    //
    // 这里存的是**已经算过棋手修正**的值，不是基数：`Stamina` 是玩法侧
    // 唯一的体力真源，HUD、买牌、买经验、升阶全部读它。存基数再在每个读点
    // 加修正，就会出现"HUD 显示 4、买牌判定按 8"这种各算一遍的分叉。
    let start = pilot.stamina_start(&data.config);
    let per_turn = pilot.stamina_per_turn(&data.config);
    commands.insert_resource(Stamina {
        current: start,
        max: cfg.max,
        per_turn,
        reroll_cost: cfg.reroll_cost,
    });
    // `Pilot` 不在这里插：它由 `main` 在构建 App 时插入，早于一切系统。
    // 放在 `PreStartup` 的话，`build_roster`（同样在 `PreStartup`，另一个插件）
    // 读不读得到它取决于调度顺序——这就是 `Roster::from_config` 曾经
    // 自己再造一个棋手的原因。
    commands.insert_resource(Toast::default());

    println!(
        "卡牌：池 {pool_len} 张 / 手牌 {}/{} / 体力 {}/{}（每回合 +{}）",
        hand_count, cfg.hand_slots, start, cfg.max, per_turn
    );
    // 只在真的被改过时报一行。默认棋手（苦修者）不碰体力，所以无头日志
    // 与接棋手之前**一字不差**——那是"基线没动"这句话的唯一证据。
    // 换成守炉人时这一行会把两个数并排写出来：不写基数的话，
    // 读日志的人会以为 `economy.ron` 里写的是 4。
    if start != cfg.start || per_turn != cfg.per_turn {
        println!(
            "棋手·{}：起手体力 {} → {}、每回合 {} → {}（基值 → 实际）",
            pilot.name(&data.config),
            cfg.start,
            start,
            cfg.per_turn,
            per_turn
        );
    }
}

/// `Core` / `Support` / `Tactic` → 中文。配置用英文枚举，界面上不该出现英文。
fn role_name(role: &str) -> String {
    match role {
        "Core" => "核心",
        "Support" => "辅助",
        "Tactic" => "战术",
        other => other,
    }
    .to_string()
}

/// 内容源：把卡池按阶位分桶，交给规则层去抽。
///
/// 规则层不认识"卡"，只认识"某一格里还有几个可选项"——这样 `tog-core` 依然零依赖，
/// 而这层可以自由决定卡怎么存。
///
/// # 两套下标必须分清
///
/// 规则层看到的 `idx` 是**某一阶桶内的第几个**，不是卡池里的位置。
/// 混用不会编译失败，只会让"Lv1 刷出 6 阶牌"——因为 1 阶桶的第 0 个
/// 恰好是池里某张 6 阶卡。这个 bug 真的发生过一次，所以换算只在 [`Self::resolve`] 一处做。
struct HeroSource<'a> {
    pool: &'a [Card],
    /// 每阶的卡池下标。
    by_rank: [Vec<usize>; 6],
    /// 持有数快照。
    ///
    /// 按值拷一份而不是借用 `Shop`：借用会让整个 `Shop` 在抽取期间被冻住，
    /// 而抽完还要写回 `offers` 与 `pity`。最多 32 项，拷一份比绕开借用检查便宜。
    held: std::collections::HashMap<String, u8>,
    cap: u8,
}

impl<'a> HeroSource<'a> {
    fn new(pool: &'a [Card], held: std::collections::HashMap<String, u8>, cap: u8) -> Self {
        let mut by_rank: [Vec<usize>; 6] = Default::default();
        for (i, c) in pool.iter().enumerate() {
            let r = usize::from(c.rank).saturating_sub(1);
            if let Some(slot) = by_rank.get_mut(r) {
                slot.push(i);
            }
        }
        Self {
            pool,
            by_rank,
            held,
            cap,
        }
    }

    /// 桶下标 → 卡池下标 → 卡。
    fn resolve(&self, rank: u8, idx: usize) -> Option<&'a Card> {
        let bucket = self.by_rank.get(usize::from(rank).checked_sub(1)?)?;
        self.pool.get(*bucket.get(idx)?)
    }
}

impl Source for HeroSource<'_> {
    fn size(&self, kind: CardKind, rank: u8) -> usize {
        if kind != CardKind::Hero {
            // 装备牌与效果牌还没有卡面（`config/shop.ron` 有效果牌内容，
            // 但装备/效果**买到之后没有去向**——没有背包，没有装备槽 UI）。
            // 返回 0 会让抽取器把权重重新归一到英雄上，
            // 这正是现在的实际行为：**阶位层已接，类别层未接**。
            return 0;
        }
        self.by_rank
            .get(usize::from(rank).saturating_sub(1))
            .map_or(0, Vec::len)
    }

    fn available(&self, kind: CardKind, rank: u8, idx: usize) -> bool {
        if kind != CardKind::Hero {
            return false;
        }
        self.resolve(rank, idx)
            .is_some_and(|c| self.held.get(&c.name).copied().unwrap_or(0) < self.cap)
    }

    fn key(&self, kind: CardKind, rank: u8, idx: usize) -> Option<u64> {
        // 键用**卡池下标**：同一尊神只在一个桶里，两种坐标都唯一，
        // 但用池下标能让"去重"与"取卡"共用一套坐标，少一次换算就少一次出错机会。
        let bucket = self.by_rank.get(usize::from(rank).checked_sub(1)?)?;
        let pool_idx = *bucket.get(idx)?;
        Some((u64::from(kind.index() as u8) << 40) | pool_idx as u64)
    }
}

/// 种子：四项缺一不可（`docs/16 §6.3`）。
///
/// - `run_seed` —— 同一局内的连续性
/// - `turn` —— 不同回合不同结果（少了它，每回合的自动上货都是同一手牌）
/// - `reroll_count` —— 同一回合连刷不重复（少了它，连按 F 也是同一手）
/// - `salt` —— 同一回合内的**补货**序号（上货固定 0）
///
/// 第四项是"买一格补一格"接进来之后补的：前两项在那两次补货之间完全相同，
/// 少了 `salt`，一回合里连买两张会补出一模一样的两张牌。
fn shop_seed(run_seed: u64, turn: u32, reroll_count: u32, salt: u32) -> u64 {
    let mut s = run_seed ^ 0x9E37_79B9_7F4A_7C15;
    s = (s ^ u64::from(turn)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    s = (s ^ u64::from(reroll_count)).wrapping_mul(0x94D0_49BB_1331_11EB);
    // `salt = 0` 必须走**旧的那条路径**（异或 0 不改 s），否则加这一项的那一天，
    // 之前所有基线（止步点、血线、逐波 PV）全部作废——它们量的是另一条散列链。
    // 于是 0 被**整排上货**占住，补货从 1 起排（见 `refill_salt`）：
    // 谁也不能用 0，用了就是同一串散列，补货会补回刚买走的那张。
    s ^= u64::from(salt).wrapping_mul(0xA24B_AED4_963E_E407);
    s ^ (s >> 29)
}

/// 本命阵营：取阵中最多的那个。
///
/// `factions.ron` 的 `faction_lock.pick_count = 1` 意味着"玩家锁一个阵营"，
/// 但还没有选阵营的界面。用"阵中占比最高的阵营"代替，理由是它**可解释**：
/// 玩家看得见自己上了三个儒家单位，然后商店开始给儒家牌，因果链是通的。
/// 等选阵营的界面做出来，改这一处即可。
fn native_pantheon(roster: &crate::board::Roster) -> Option<&str> {
    let mut counts: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
    for g in &roster.gods {
        *counts.entry(g.pantheon.id.as_str()).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by_key(|(id, n)| (*n, *id))
        .map(|(id, _)| id)
}

/// 教学货架：挑一张"打出去就能合成"的牌。
///
/// # 它补的是哪一段
///
/// 起手不再发英雄牌之后（`shop.ron` 的 `start_deck: []`），
/// `docs/21 §4` 里第 2 波那句「教『并（合成）』」就落空了。
/// 原来它靠"起手两张关胜"，现在同名只能等货架随机刷——
/// 而 Lv1 的商店只出 1–2 阶，随机撞上同名的概率低到一局可能一次都没有。
/// 玩家于是会得出"这游戏没有合成"的结论，而合成恰好是这一轮的核心
/// （3 次合成换一张锦囊）。
///
/// # 为什么是"钉一张"，不是"多给几张"
///
/// 教学要的效果是**第一次合成发生在第 2 波**，不是"货架变好"。
/// 钉的那张必须满足合成契约三要素（同名 + 同阶 + 同形态，见 `deploy::play_card`），
/// 所以它从场上那尊的**镜像**里取，而不是重新抽：
///
/// - 重新抽要过概率表，而概率表按等阶给权重——抽到的同名卡未必同阶，
///   同阶也未必同形态，于是"教学牌买回来合不了"，比不给更糟。
/// - 镜像还顺带绕过了 `rank_cap`：场上那尊若是 3 阶而当前等级只到 2 阶，
///   按表永远抽不出来，但"补一张你能合的"本来就该抽得出。
///
/// 绕过 `rank_cap` 不等于开后门：候选仍要求 `g.rank <= top_rank`，
/// 所以教学货架不会成为买高阶卡的第二条路。
///
/// # 三条停止条件
///
/// 1. **超出窗口**（`tutor_waves`）：窗口外不给。
/// 2. **本局已经合成过**（`merged_total`）：教学的目标是"发生第一次合成"。
///    注意不能拿 `pact()` 判——它在换到锦囊时会被扣掉，于是玩家刚学会
///    "又变回没合过"，货架在第 3 波再塞一张。
/// 3. **已经买过两张同名**（`held >= 2`）：他手里那张打出去就是合成，
///    再给一张只会占格。
///
/// 第 3 条读的是 `shop.held`（买过几张）而不是"手牌里有没有"：
/// 后者会把"第 1 波买了一张但还没打出去"也算成"已经有了"，
/// 而那正是最该给第二张的时刻——他手上那只是本体候选，打出去不会合成。
///
/// # 为什么按叠得多的优先
///
/// 教的是"打出同名牌"这个动作。挑一尊已经叠了两次的，
/// 这一张打出去就同时教到"叠满 → 觉醒"——比把它均匀撒在几尊上
/// 更容易让玩家看见完整的那条线。
fn tutor_card(
    cfg: &Config,
    shop: &Shop,
    gods: &[crate::board::GodEntry],
    book: &crate::board::MergeBook,
    pool: &[Card],
    top_rank: u8,
) -> Option<Card> {
    let waves = cfg.shop.pools.tutor_waves;
    if waves == 0 || shop.turn > u32::from(waves) || book.merged_total() > 0 {
        return None;
    }
    let max = cfg.shop.pools.same_name_max_stacks;
    let mut cands: Vec<&crate::board::GodEntry> = gods
        .iter()
        .filter(|g| !g.awake && g.merges < max && g.rank <= top_rank)
        .filter(|g| shop.held.get(&g.name).copied().unwrap_or(0) < 2)
        .collect();
    cands.sort_by_key(|g| std::cmp::Reverse(g.merges));
    cands.into_iter().find_map(|g| {
        pool.iter()
            .find(|c| c.name == g.name && c.rank == g.rank && c.proto == g.proto)
            .cloned()
    })
}

/// 把一张牌钉在货架第一格。
///
/// 先找随机结果里有没有**同名同阶同形态**的：有就把那张挪到第一格，
/// 没有才覆盖。直接覆盖的话，货架上会出现两张一样的——
/// 玩家买一张就够合成了，另一张是白占一格。
fn pin_offer(offers: &mut [Option<Card>], card: Card) {
    if offers.is_empty() {
        return;
    }
    let dup = offers.iter().position(|o| {
        o.as_ref()
            .is_some_and(|c| c.name == card.name && c.rank == card.rank && c.proto == card.proto)
    });
    match dup {
        Some(i) => offers.swap(0, i),
        None => offers[0] = Some(card),
    }
}

/// 一次抽货的全部输入。**上货（[`reroll_offers`]）与补货（[`refill_slot`]）共用。**
///
/// 抽货要的东西就这几样：卡池、分布（等级 + 阶位上限 + 本命阵营）、张数、
/// 种子的一项、保底。上货是"整排 + 吃保底"，补货是"一张 + 不吃保底"——
/// 差的是后两项的取值，不是另一套抽法。
///
/// 拆成两份实现的症状不会报错，只会让**同一个货架上出现两种水位**：
/// 补出来的牌比开战上货差一档，玩家觉得"刷新有好有坏，说不清为什么"。
#[derive(Clone, Copy)]
struct DrawCtx<'a> {
    /// 卡池。
    pool: &'a [Card],
    /// 棋手等级，决定阶位分布。
    level: u8,
    /// 当前最高可用阶。
    top_rank: u8,
    /// 本命阵营 id。
    native: Option<&'a str>,
    /// 抽几张：上货是整排（`offer_count`），补货是 1。
    count: usize,
    /// 种子的第四项。上货固定 0，补货用 [`refill_salt`]（从 1 起，避开上货占的 0）。
    salt: u32,
    /// 保底阈值。`None` = 这次抽货不借保底（补货走这条）。
    pity: Option<PityCfg>,
}

/// 抽货的"分布"部分：卡池、等级、阶位上限、本命阵营。
///
/// `count` / `salt` / `pity` 留给调用方补——那三项正是上货与补货的差别，
/// 前面四项是两者**必须一致**的东西。
fn draw_ctx<'a>(
    cfg: &Config,
    roster: &'a crate::board::Roster,
    pool: &'a [Card],
    pilot: &Pilot,
) -> DrawCtx<'a> {
    DrawCtx {
        pool,
        level: pilot.level(),
        top_rank: pilot.rank_cap(cfg),
        native: native_pantheon(roster),
        count: 0,
        salt: 0,
        pity: None,
    }
}

/// 按 `ctx` 抽 `ctx.count` 张，返回（牌位、是否命中顶阶、是否命中本命）。
///
/// **不写 `shop.pity`**：保底的计数由调用方决定记不记——
/// 上货记（它是"每 N 次上货"的承诺），补货不记（见 [`refill_slot`]）。
fn draw_batch(shop: &Shop, ctx: &DrawCtx<'_>) -> (Vec<Option<Card>>, bool, bool) {
    if ctx.pool.is_empty() {
        return (vec![None; ctx.count], false, false);
    }

    // 保底判定读的是**上一轮**攒下的计数，所以在本次抽取之前决定。
    let force_pantheon = ctx.pity.is_some_and(|p| {
        p.pantheon_misses > 0
            && shop.pity.pantheon_misses >= p.pantheon_misses
            && ctx.native.is_some()
    });
    let force_rank = ctx.pity.is_some_and(|p| {
        p.rank_drought_waves > 0
            && shop.pity.rank_drought_waves >= p.rank_drought_waves
            && ctx.top_rank > 0
    });

    let table = shop.table.clone();
    let src = HeroSource::new(ctx.pool, shop.held.clone(), shop.hold_cap);

    // 两条保底合成一个谓词：满足任一条就算数。
    // 分两次抽会让张数变多，那不是保底是补偿。
    let top_rank = ctx.top_rank;
    let native = ctx.native;
    let pred = |_kind: CardKind, rank: u8, idx: usize| {
        if force_rank && rank == top_rank {
            return true;
        }
        if force_pantheon {
            return src
                .resolve(rank, idx)
                .is_some_and(|c| Some(c.pantheon_id.as_str()) == native);
        }
        false
    };

    let mut state = shop_seed(shop.run_seed, shop.turn, shop.reroll_count, ctx.salt);
    let mut roll = move |upper: u32| -> u32 {
        if upper == 0 {
            return 0;
        }
        u32::try_from(next_u64(&mut state) % u64::from(upper)).unwrap_or(0)
    };

    let prefer: Option<&dyn Fn(CardKind, u8, usize) -> bool> = if force_rank || force_pantheon {
        Some(&pred)
    } else {
        None
    };
    let picked = tog_core::shop::draw(
        &table,
        &Request {
            level: ctx.level,
            count: ctx.count,
            prefer,
        },
        &src,
        &mut roll,
    );

    let told = picked
        .iter()
        .map(|p| src.resolve(p.rank, p.idx))
        .collect::<Vec<_>>();
    let hit_top = picked.iter().any(|p| p.rank == top_rank);
    let hit_native =
        native.is_some_and(|want| told.iter().flatten().any(|c| c.pantheon_id == want));

    let mut offers: Vec<Option<Card>> = told.into_iter().flatten().cloned().map(Some).collect();
    offers.resize(ctx.count, None);
    (offers, hit_top, hit_native)
}

/// 重掷候选。刷新是"重开货架"，不是"补货"——买走的位也一起重掷。
///
/// # 为什么这里要"阶位"
///
/// 老实现是"从 32 张里均匀抽 3 张"，等于**没有等级门控**：
/// Lv1 抽到奥丁与抽到海姆达尔的概率相同，"升级"只在人口上限上有一点回报。
/// 现在阶位由 `shop.ron` 的概率表决定，而概率表与棋手等级挂钩——
/// **这是"升到 Lv5 就能刷 6 阶"唯一的实现点**。
///
/// # 第 7 个参数 `pin`
///
/// 教学货架（[`tutor_card`]）算出的一张牌，钉在第一格。
/// 钉在"抽完之后"而不是"少抽一张"：`draw` 的 `count` 决定随机序列的长度，
/// 改它会让同一颗种子的货架在"有没有教学"两种情况下整排不同——
/// 而种子固定本来是为了"同一局的录像能复现"。
fn reroll_offers(
    shop: &mut Shop,
    pool: &[Card],
    level: u8,
    top_rank: u8,
    pity_cfg: PityCfg,
    native: Option<&str>,
    pin: Option<Card>,
) {
    let ctx = DrawCtx {
        pool,
        level,
        top_rank,
        native,
        count: shop.offer_count,
        salt: 0,
        pity: Some(pity_cfg),
    };
    let (mut offers, hit_top, hit_native) = draw_batch(shop, &ctx);
    offers.resize(shop.offer_count, None);
    if let Some(card) = pin {
        pin_offer(&mut offers, card);
    }
    shop.offers = offers;
    // 整排换掉之后，"第 3 格买走了"这条待办已经指不到原来那一格。
    // 不清的话，下一帧的补货会拿一张新牌去覆盖刚上货的某一格。
    shop.pending_refill.clear();

    // 记这一轮，供下一轮判定。
    shop.pity.note_rank(hit_top, pity_cfg.rank_drought_waves);
    shop.pity
        .note_pantheon(hit_native, pity_cfg.pantheon_misses);
}

/// xorshift64*。用 15 行换掉一个 rand 依赖，且种子可控。
fn next_u64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    x.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

/// 开关商店。所有入口（B 键、右下角按钮）都必须走这里。
///
/// 抽出来不是为了少两行，是为了让"点击"和"按键"共享同一条路径：
/// 两处各写一遍 `open = !open` 时，只要有人给其中一处加了"战斗阶段不许开"，
/// 另一处就会绕过它，而这类分歧在测试里几乎看不出来。
///
/// # 打开时顺手关掉天赋册
///
/// 商店面板在屏幕上方居中（`top: 9%`），天赋册在屏幕正中（`560 × 78%`）——
/// 两块同时打开时，商店的货架行正好压在天赋册的标题上，两个面板都读不全。
/// 互斥比"把一块往下挪"更彻底：挪开之后它们仍然会争同一片区域，
/// 而玩家只会记住"这两个面板打不开"。
fn toggle_shop(shop: &mut Shop, toast: &mut Toast) {
    shop.open = !shop.open;
    toast.show(if shop.open {
        "商店已打开"
    } else {
        "商店已关闭"
    });
}

/// 关掉天赋册面板（若开着）。
///
/// 与 [`open_talent_book`] 成对：开一处必须先关另一处，而"关"这条路径
/// 有三个调用方（商店按钮、`B` 键、天赋三选一），各写一遍迟早会漏。
///
/// `why` 只进日志。这个面板没有"为什么关"的界面位，而自动局里
/// "它到底是没打开还是被谁关了"只能靠这一行读出来。
fn close_talent_book(root: &mut Query<&mut Node, With<PilotBookRoot>>, why: &str) {
    for mut node in root.iter_mut() {
        if node.display != Display::None {
            node.display = Display::None;
            println!("▶ 天赋册：收起（{why}）");
        }
    }
}

/// 打开天赋册并填内容。返回是否真的打开了（面板实体缺失时 `false`）。
fn open_talent_book(
    commands: &mut Commands,
    root: &mut Query<&mut Node, With<PilotBookRoot>>,
    body: &Query<Entity, With<PilotBookBody>>,
    pilot: &Pilot,
    config: &Config,
) -> bool {
    let Ok(mut node) = root.single_mut() else {
        return false;
    };
    node.display = Display::Flex;
    if let Ok(body) = body.single() {
        fill_talent_book(commands, body, pilot, config);
    }
    true
}

/// 刷新的全部输入。
///
/// 打成一个结构体而不是七个参数：`reroll` 的每个入参都影响结果，
/// 而七个位置参数里插错一个不会报错——只会让"该扣体力时没扣"这种 bug。
struct RerollCtx<'a> {
    /// 棋手等级，决定阶位分布。
    level: u8,
    /// 当前最高可用阶，保底盯着它。
    top_rank: u8,
    /// 保底阈值。
    pity: PityCfg,
    /// 本命阵营 id。
    native: Option<&'a str>,
    /// 教学货架要钉在第一格的牌（[`tutor_card`]）。
    ///
    /// 放在 `ctx` 里而不是给 `reroll` 加第 6 个参数：`RerollCtx` 本来就是
    /// "刷新的全部输入"的载体，而刷新与回合开战必须走同一套判据——
    /// 玩家按 `F` 刷一下就把教学牌刷没了，他会以为刷新是"刷掉好东西"。
    pin: Option<Card>,
}

/// 组装一次刷新的全部输入：**所有刷新入口共用**（`F` 键与自动路径）。
///
/// # 为什么必须共用
///
/// 刷新有三件事只有"一处知道"才不会出错：阶位分布按棋手等级、保底按
/// `shop.ron` 的阈值、教学牌按 [`tutor_card`] 重算。各写一遍的症状分别是
/// "刷新出的货比开战上货差一档"、"保底被刷新冲掉"、
/// "按一下 F 就把唯一一张能合的刷没了"——三者都不报错。
fn reroll_ctx<'a>(
    cfg: &Config,
    shop: &Shop,
    roster: &'a crate::board::Roster,
    pool: &'a [Card],
    pilot: &Pilot,
) -> RerollCtx<'a> {
    let d = draw_ctx(cfg, roster, pool, pilot);
    RerollCtx {
        level: d.level,
        top_rank: d.top_rank,
        native: d.native,
        pity: PityCfg {
            pantheon_misses: cfg.shop.pity.pantheon_misses,
            rank_drought_waves: cfg.shop.pity.rank_drought_waves,
        },
        // 刷新也要给教学牌：玩家按 `F` 一下就把唯一一张能合的刷没了，
        // 他会以为"刷新是刷掉好东西"——那是与教学相反的学习结果。
        pin: tutor_card(cfg, shop, &roster.gods, &roster.book, pool, d.top_rank),
    }
}

/// 刷新：扣费、重掷、提示。所有刷新入口都必须走这里。
fn reroll(
    shop: &mut Shop,
    pool: &[Card],
    stamina: &mut Stamina,
    toast: &mut Toast,
    ctx: &RerollCtx<'_>,
) {
    if stamina.current < stamina.reroll_cost {
        toast.warn(format!("体力不足，刷新要 {} 点", stamina.reroll_cost));
        return;
    }
    stamina.current -= stamina.reroll_cost;
    shop.reroll_count = shop.reroll_count.saturating_add(1);
    reroll_offers(
        shop,
        pool,
        ctx.level,
        ctx.top_rank,
        ctx.pity,
        ctx.native,
        ctx.pin.clone(),
    );
    toast.show("货架已刷新");
    // 与「购入 …」同一格式：刷新是本局的主要花法之一，必须能被 diff。
    // 少这一行，"体力为什么少了一点"只能靠猜——而猜出来的账不会有人复算。
    println!(
        "刷新 · 本回合第 {} 次 · 体力 → {}",
        shop.reroll_count, stamina.current
    );
}

/// 购买：检查空位与体力、移动卡、扣费。所有购买入口都必须走这里。
/// 补一格货：买走一格之后，那一格立刻补一张新牌，**不收费**。
///
/// # 为什么补的是"一格"，不是"整排"
///
/// `economy.ron` 里这两条本来就是分开的：`shop.reroll` 是"买牌后自动刷新
/// （被买走的那一格），不额外收费"，整体刷新花 1 点体力。
/// 混成一条会得出两种都错的实现——免费换整排（刷新键没人按），
/// 或者买完留个空位（玩家以为货架被买空了）。**这一格是补货，那一排是刷新。**
///
/// # 为什么不吃保底
///
/// 保底是"每 N 次**上货**必出一张"的承诺，`rank_drought_waves` 这个量纲就是波数。
/// 一回合最多能补三格：让补货也吃保底，一次保底会在同一回合里被兑现三次，
/// 每张都是顶阶——那不是保底，是送。所以补货按**同一个阶位分布**抽，
/// 但既不借用保底、也不推进计数。
///
/// # 种子第四项
///
/// 见 [`refill_salt`]：**不能**直接拿 `shop.refills` 当盐。
fn refill_slot(shop: &mut Shop, base: &DrawCtx<'_>, index: usize) {
    let ctx = DrawCtx {
        count: 1,
        salt: refill_salt(shop),
        pity: None,
        ..*base
    };
    let (drawn, _, _) = draw_batch(shop, &ctx);
    shop.refills = shop.refills.saturating_add(1);
    let Some(Some(card)) = drawn.into_iter().next() else {
        // 抽不出来（池空，或可抽的神都到了持有上限）就留空位。
        // 硬填一张已经拿满的牌，等于给玩家一张打不出去的卡。
        return;
    };
    println!("补货 {}（{}）", card.name, card.subtitle());
    shop.offers[index] = Some(card);
}

/// 补货的种子第四项。**从 1 起排，不是从 0。**
///
/// # 为什么不能直接拿 `shop.refills`
///
/// `refills` 初值是 0，而 0 这个盐已经被**整排上货**占着
/// （[`reroll_offers`] 里 `salt = 0`）。本局第一次补货若也用 0，
/// 它的种子就与这一排上货那次**逐位相同**——同一串散列、同一个排列，
/// 补回来的正是玩家刚买走的那一张。
///
/// 这不是推演，是跑出来的：17 笔成交里唯一一次「补货同名」就发生在第一笔
/// （买走侯健、补回侯健），当时 17 笔的其余 16 笔盐都不为 0。
/// 危害不止是难看——买一张等于白得一张同名，合成进度白送。
///
/// 上货占 0，补货从 1 起排，两条散列链才不相交。
#[must_use]
fn refill_salt(shop: &Shop) -> u32 {
    shop.refills.saturating_add(1)
}

/// 把这一帧买走的格子依次补满。
fn refill_pending(shop: &mut Shop, base: &DrawCtx<'_>) {
    let pending = std::mem::take(&mut shop.pending_refill);
    for index in pending {
        refill_slot(shop, base, index);
    }
}

/// 结算补货：买走 → 补上，同一帧内完成。
///
/// # 为什么补货不写在 `buy` 里
///
/// `buy` 有三个调用点（快捷键、自动路径、点卡面），其中"点卡面"那个 observer
/// 手里只有 `Shop`/`Hand`/`Stamina`/`Toast`——要补货就得再给卡池、棋手、配置、
/// 阵容四样，参数表越过 `clippy` 的 7 项线，而 `ctx.rs` 立的规矩是**不靠 allow 绕过**。
///
/// 走一条"买走的格子"队列之后，抽货的全部输入只在这里构造一次，
/// 三个入口只管成交——与 `SpecialPlay` → `resolve_special_plays` 同一个形状。
fn refill_purchased(mut wallet: CardWallet) {
    if wallet.shop.pending_refill.is_empty() {
        return;
    }
    let base = draw_ctx(
        &wallet.data.config,
        &wallet.roster,
        &wallet.pool.0,
        &wallet.pilot,
    );
    refill_pending(&mut wallet.shop, &base);
}

fn buy(shop: &mut Shop, hand: &mut Hand, stamina: &mut Stamina, toast: &mut Toast, index: usize) {
    let Some(Some(card)) = shop.offers.get(index).cloned() else {
        toast.warn("这个位置已经买走了");
        return;
    };
    let Some(slot) = hand.append_slot() else {
        toast.warn("卡牌栏已满（先把牌打出去）");
        return;
    };
    if stamina.current < card.cost {
        toast.warn(format!("体力不足：需要 {} 点", card.cost));
        return;
    }
    stamina.current -= card.cost;
    hand.slots[slot] = Some(HandCard::Hero(card.clone()));
    shop.offers[index] = None;
    // 这一格要补一张（[`refill_purchased`] 结算，不收费）。
    // 不在这里补：补货要卡池、棋手、配置、阵容，而 `buy` 的三个调用点里
    // 有一个（点卡面）只拿得到四个资源。
    shop.pending_refill.push(index);
    // 持有数按"买过几张"记，不按"手里几张"记：下阵回手牌、单位阵亡都不减，
    // 因为上限防的是"把同一尊神抽到 8 张堆等级"，而它是否在场与此无关
    // （`docs/16 §6.2`）。
    *shop.held.entry(card.name.clone()).or_insert(0) += 1;
    toast.show(format!("已购入 {}", card.name));
    println!(
        "购入 {}（{}）· 体力 → {}",
        card.name,
        card.subtitle(),
        stamina.current
    );
}

// ── 卡面 ──────────────────────────────────────────────────────────────

/// 卡面的几何参数，全部由卡宽等比推出。
///
/// 手牌 112 宽、商店 132 宽：两处必须"看起来是同一张卡"，
/// 所以比例只写一份。写两套写死的尺寸，改一处另一处就走形。
#[derive(Clone, Copy)]
struct CardMetrics {
    /// 卡宽。
    w: f32,
    /// 卡高。
    h: f32,
    /// 立绘区高。
    portrait: f32,
    /// 名字字号。
    name: f32,
    /// 正文字号。
    body: f32,
    /// 底部色带高。
    band: f32,
}

impl CardMetrics {
    fn of(w: f32) -> Self {
        Self {
            w,
            h: w * 1.46,
            portrait: w * 0.60,
            name: w * 0.125,
            body: w * 0.082,
            band: w * 0.145,
        }
    }
}

/// 把颜色按比例压暗。立绘底板与底部色带是"同一个阵营色、两个明度"，
/// 用同一个函数推，色相就不会在两处漂移。
fn shade(color: Color, k: f32) -> Color {
    let l = LinearRgba::from(color);
    Color::linear_rgb(l.red * k, l.green * k, l.blue * k)
}

/// 画一张卡，返回根实体。
///
/// 版式照参考图从上到下四段：
/// ```text
/// ┌──────────────┐
/// │(3)     立绘  │  ← 左上角能量角标 + 阵营单字水印
/// │     关胜      │  ← 名字压在立绘下沿
/// ├──────────────┤
/// │ 词条 礼序     │  ← 中下：词条 / 机制说明 / 共鸣
/// │ 位次加成源…   │
/// │ 共鸣 礼法自然  │
/// ├──────────────┤
/// │   礼乐·儒门   │  ← 底部阵营色带
/// └──────────────┘
/// ```
///
/// `margin_left` 是给手牌折叠用的负外边距（见 [`hand_step`]）。
/// `offer` 为 `Some(i)` 时挂点击观察者——只有商店的卡能点着买：
/// 手牌点了没有语义（打出还没做），给手牌挂观察者只会骗玩家去点。
/// `deployed` 仅在货架上为"这张牌与场上某尊同名"时为真：描一圈高光，
/// 玩家不用记住上阵名单就知道"买它可以直接合成"。
#[allow(clippy::too_many_arguments)] // 版面参数一律来自一次绘制调用，打包成结构只会多一层间接
fn spawn_card(
    commands: &mut Commands,
    card: &Card,
    w: f32,
    affordable: bool,
    margin_left: f32,
    offer: Option<usize>,
    deployed: bool,
    selected: bool,
) -> Entity {
    let m = CardMetrics::of(w);
    // 阵营色描边是"未选中"的样子，也是选中被取消后要还原的那一色。
    let accent = shade(card.color, 0.95);

    let root = commands
        .spawn((
            Node {
                width: Val::Px(m.w),
                height: Val::Px(m.h),
                margin: UiRect::left(Val::Px(margin_left)),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(if deployed {
                    DEPLOYED_EDGE_W
                } else if selected {
                    2.0
                } else {
                    1.0
                })),
                border_radius: BorderRadius::all(Val::Px(7.0)),
                ..default()
            },
            BackgroundColor(if affordable { CARD_BG } else { POOR_BG }),
            // 选中与"已上阵"都改边框：折叠状态下每张卡只露出 80% 宽，
            // 换个底色反而看不出来，边框是唯一"每张都完整可见"的边。
            // 两者撞在一起时以选中为准——拖拽/选中是正在发生的操作，
            // 高光是静态提示，操作态必须赢。
            BorderColor::all(if selected {
                INK_HOT
            } else if deployed {
                DEPLOYED_EDGE
            } else {
                accent
            }),
            CardBorder(accent),
            Pickable::default(),
        ))
        .id();

    // ① 立绘区
    let portrait = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(m.portrait),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(shade(card.color, 0.52)),
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id();

    // 没有美术资源时，一个低透明度的大字比一块纯色更像"立绘占位"：
    // 纯色卡一眼看不出是哪一家，大字一眼就是。
    commands.spawn((
        Text::new(card.pantheon.clone()),
        text_style(m.portrait * 0.56, Color::srgba(1.0, 1.0, 1.0, 0.09)),
        Pickable::IGNORE,
        ChildOf(portrait),
    ));

    // 名字牌：压在立绘下沿。半透明黑底是必须的——
    // 亮阵营色（道门的金）上直接写白字，对比度只有 2:1 上下，读不清。
    let plate = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                height: Val::Px(m.portrait * 0.38),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.02, 0.04, 0.58)),
            Pickable::IGNORE,
            ChildOf(portrait),
        ))
        .id();
    commands.spawn((
        Text::new(card.name.clone()),
        text_style(m.name, CARD_NAME),
        Pickable::IGNORE,
        ChildOf(plate),
    ));

    // 能量角标（左上）。圆形 + 金边：与体力面板同一个强调色，
    // 玩家不需要被告知"这就是要花的东西"。
    let badge = m.w * 0.21;
    let badge_node = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(3.0),
                top: Val::Px(3.0),
                width: Val::Px(badge),
                height: Val::Px(badge),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.5)),
                border_radius: BorderRadius::all(Val::Percent(50.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.04, 0.07, 0.94)),
            BorderColor::all(INK_HOT),
            Pickable::IGNORE,
            ChildOf(portrait),
        ))
        .id();
    commands.spawn((
        Text::new(card.cost.to_string()),
        text_style(m.w * 0.115, INK_HOT),
        Pickable::IGNORE,
        ChildOf(badge_node),
    ));

    // ② 中下：词条与共鸣
    let desc = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                padding: UiRect::new(Val::Px(6.0), Val::Px(6.0), Val::Px(4.0), Val::Px(3.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(1.0),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.05, 0.09, 0.97)),
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id();
    commands.spawn((
        Text::new(card.proto_label.clone()),
        text_style(m.body * 1.04, CARD_NAME),
        Pickable::IGNORE,
        ChildOf(desc),
    ));
    commands.spawn((
        Text::new(if card.is_neutral {
            // 中立的词条栏写事实，不写"客卿"：它不吃掉落层词条，
            // 而"词条 · 客卿"会被读成"它有一条叫客卿的词条"。
            "词条 · 不入石碣".to_string()
        } else if card.tag.is_empty() {
            format!("词条 · {}", card.role)
        } else {
            format!("词条 {}", card.tag)
        }),
        text_style(m.body * 1.04, INK_HOT),
        Pickable::IGNORE,
        ChildOf(desc),
    ));
    // 战技：这一行是这一版**新增且唯一一条"打起来会变"的卡面信息**。
    //
    // 放在机制说明之前：说明是设定（"礼，位次加成源"），战技是规则（"每 3 击 ×1.6"）。
    // 版面从上到下依次是"它是什么 → 它怎么打 → 它的背景"，玩家扫一眼就能做取舍。
    commands.spawn((
        Text::new(format!("战技 {}", card.art.label())),
        text_style(m.body * 1.04, INK_HOT),
        Pickable::IGNORE,
        ChildOf(desc),
    ));
    commands.spawn((
        Text::new(card.note.clone()),
        text_style(m.body, INK),
        Pickable::IGNORE,
        ChildOf(desc),
    ));
    if !card.resonance.is_empty() {
        commands.spawn((
            Text::new(format!("共鸣 {}", card.resonance)),
            text_style(m.body * 0.95, INK_DIM),
            Pickable::IGNORE,
            ChildOf(desc),
        ));
    }

    // ③ 底部阵营色带
    let band = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(m.band),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(shade(card.color, 0.82)),
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id();
    commands.spawn((
        Text::new(card.pantheon_full.clone()),
        text_style(m.band * 0.52, CARD_NAME),
        Pickable::IGNORE,
        ChildOf(band),
    ));

    if let Some(i) = offer {
        commands
            .entity(root)
            .insert(OfferBg(i))
            .observe(click_offer);
    }
    root
}

/// 手牌卡宽与间距。
const HAND_CARD_W: f32 = 112.0;
const HAND_GAP: f32 = 8.0;

/// 手牌栏的最大跨度（像素）。
///
/// 760 是"两块侧面板之间的净宽"：左面板右缘 248、右面板左缘 1032，中间 784。
/// 写成 100% 会让手牌盖住侧面板——面板里是等级和战报，
/// 手牌遮住它们等于让玩家在"看牌"和"看队伍"之间二选一。
const HAND_MAX_SPAN: f32 = 760.0;

/// 每张卡前进多少像素。小于卡宽时即折叠（后一张压住前一张的右缘）。
///
/// 折叠不是"超过 N 张就折"——那个 N 会随窗口宽度失效。这里直接解：
/// 总宽超了就把间距压到"正好铺满 [`HAND_MAX_SPAN`]"，压到负值自然开始叠。
/// 于是 8 张时每张露 92px（约 82%），再多也不会溢出屏幕。
fn hand_step(n: usize, w: f32) -> f32 {
    if n <= 1 {
        return w + HAND_GAP;
    }
    let total = n as f32 * w + (n - 1) as f32 * HAND_GAP;
    if total <= HAND_MAX_SPAN {
        w + HAND_GAP
    } else {
        (HAND_MAX_SPAN - w) / (n - 1) as f32
    }
}

/// 非英雄牌的三条色。
///
/// 刻意与英雄牌的"阵营色"分开：手牌栏里英雄用五行色，非英雄用这三色，
/// 一眼就能分出"这张是上阵的"和"这张是用掉的"。
/// 三者都取低饱和——它们不该盖过阵营色的存在感。
const GEAR_TINT: Color = Color::srgb(0.56, 0.78, 0.94);
const TRICK_TINT: Color = Color::srgb(0.95, 0.80, 0.46);
const EFFECT_TINT: Color = Color::srgb(0.78, 0.64, 0.96);

/// 画一张非英雄牌（装备 / 锦囊 / 效果），返回根实体。
///
/// # 为什么版式比英雄牌少三段
///
/// 不是省事。英雄牌那四段（立绘水印、名字、词条、战技）全在回答"它是谁"；
/// 而这三类牌只有一个动作：穿上 / 打开 / 生效。给装备牌也摆一块立绘占位，
/// 手牌栏里三种牌看起来就都是"某个角色"，而它们的用法完全不同——
/// 这正是玩家第一局最容易误会的地方（把装备牌当英雄打出去）。
fn spawn_plain_card(
    commands: &mut Commands,
    card: &HandCard,
    w: f32,
    margin_left: f32,
    selected: bool,
) -> Entity {
    let m = CardMetrics::of(w);
    let (label, accent, title, sub) = match card {
        HandCard::Gear(g) => ("装备", GEAR_TINT, g.name.clone(), g.subtitle()),
        HandCard::Trick => (
            "锦囊",
            TRICK_TINT,
            "锦囊".to_string(),
            "打开：得 1 张效果牌".to_string(),
        ),
        HandCard::Effect(e) => ("效果", EFFECT_TINT, e.name.clone(), e.desc.clone()),
        // 英雄牌不走这里。返回一个空的根，调用方拿到的仍是一个合法实体——
        // 比 panic 好：手牌栏是每帧都可能重建的表现层，不该因为一张牌
        // 走错分支就把整个窗口带走。
        HandCard::Hero(_) => (
            "英雄",
            accent_of_hero(card),
            card.name().to_string(),
            String::new(),
        ),
    };

    let root = commands
        .spawn((
            Node {
                width: Val::Px(m.w),
                height: Val::Px(m.h),
                margin: UiRect::left(Val::Px(margin_left)),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: Val::Px(w * 0.03),
                padding: UiRect::all(Val::Px(w * 0.04)),
                border: UiRect::all(Val::Px(if selected { 2.0 } else { 1.0 })),
                border_radius: BorderRadius::all(Val::Px(7.0)),
                ..default()
            },
            BackgroundColor(CARD_BG),
            BorderColor::all(if selected { INK_HOT } else { accent }),
            CardBorder(accent),
            Pickable::default(),
        ))
        .id();

    // ① 类型标签。它比名字更靠上，因为"这是什么"比"它叫什么"重要——
    //    第一局的玩家还不认识任何一件装备的名字。
    commands.spawn((
        Text::new(label),
        text_style(m.body * 0.95, accent),
        Pickable::IGNORE,
        ChildOf(root),
    ));

    // ② 名字。
    commands.spawn((
        Text::new(title),
        text_style(m.name, CARD_NAME),
        Pickable::IGNORE,
        ChildOf(root),
    ));

    // ③ 副行。限宽 + 居中，长说明会自己折行——不限宽的话
    //    "立即获得 1 件 T4 成装"会撑出卡面，压到隔壁那张牌上。
    let line = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(root),
        ))
        .id();
    commands.spawn((
        Text::new(sub),
        text_style(m.body * 0.85, INK_DIM),
        TextLayout::new(Justify::Center, bevy::text::LineBreak::WordBoundary),
        Pickable::IGNORE,
        ChildOf(line),
    ));

    root
}

/// 英雄牌用它的阵营色（非英雄分支不该用到，兜底成中性色）。
fn accent_of_hero(card: &HandCard) -> Color {
    card.as_hero().map_or(LINE, |c| shade(c.color, 0.95))
}

/// 手牌栏里的一张卡：按类型分流到两套版式。
fn spawn_hand_card(
    commands: &mut Commands,
    card: &HandCard,
    w: f32,
    margin_left: f32,
    selected: bool,
) -> Entity {
    match card {
        HandCard::Hero(c) => spawn_card(commands, c, w, true, margin_left, None, false, selected),
        other => spawn_plain_card(commands, other, w, margin_left, selected),
    }
}

/// 把当前手牌铺进栏里。调用前必须先清掉旧的卡（见 [`refresh_card_ui`]）。
fn fill_hand(commands: &mut Commands, root: Entity, hand: &Hand, selected: Option<usize>) {
    let n = hand.len();
    if n == 0 {
        commands.spawn((
            Text::new("手牌为空 · 按 B 打开商店"),
            text_style(13.0, INK_DIM),
            Pickable::IGNORE,
            ChildOf(root),
        ));
        return;
    }

    let step = hand_step(n, HAND_CARD_W);
    let mut shown = 0usize;
    for (slot, card) in hand.slots.iter().enumerate() {
        let Some(card) = card else {
            continue;
        };
        // 折叠的落地方式是**负外边距**，不是把卡缩小：
        // 卡宽一致，字就不会一张大一张小；叠起来只压住右缘，名字仍然露着。
        let margin = if shown == 0 { 0.0 } else { step - HAND_CARD_W };
        let card_e = spawn_hand_card(commands, card, HAND_CARD_W, margin, selected == Some(slot));
        commands
            .entity(card_e)
            .insert((
                ChildOf(root),
                HandSlot(slot),
                // 拖拽跟手用 `UiTransform::translation`，不改 `Node` 的 left/top：
                // 那会让这张卡脱离 flex 流，兄弟卡当场重新排位，
                // 拖到一半整行"哗"地散开。
                UiTransform::IDENTITY,
            ))
            // 三条手势挂在同一张卡上。分开挂是因为它们回答三个不同的问题：
            // 点了几下（click）、有没有按住拖走（drag）、拖到哪儿松手（drag end）。
            .observe(click_hand_card)
            .observe(start_drag)
            .observe(update_drag)
            .observe(end_drag);
        crate::inspect::attach(
            &mut commands.entity(card_e),
            crate::inspect::Target::Hand(slot),
        );
        shown += 1;
    }
}

/// 货架上这张牌是不是"场上已有同名英雄"。
///
/// # 为什么按名字而不是按卡对象
/// 同名卡可能来自不同阶位（同名不同阶不能合成），但**已上阵提示问的是
/// "这张牌有没有用"**：阶位不同仍值得买来凑同名（规则层会拒绝不同阶合成，
/// 但卡面先提示、再让规则拒绝，比一声不吭地买回来更可解释）。
/// 这里只负责"值不值得多看一眼"，合成判定仍归 `deploy`。
#[must_use]
pub(crate) fn offer_is_deployed(card: &Card, roster: &Roster) -> bool {
    roster.gods.iter().any(|g| g.name == card.name)
}

/// 把当前货架铺进行里。
fn fill_shop(
    commands: &mut Commands,
    row: Entity,
    shop: &Shop,
    stamina: &Stamina,
    roster: &Roster,
) {
    let m = CardMetrics::of(132.0);
    for (i, offer) in shop.offers.iter().enumerate() {
        match offer {
            Some(card) => {
                let card_e = spawn_card(
                    commands,
                    card,
                    132.0,
                    card.cost <= stamina.current,
                    0.0,
                    Some(i),
                    offer_is_deployed(card, roster),
                    false,
                );
                commands.entity(card_e).insert(ChildOf(row));
                crate::inspect::attach(
                    &mut commands.entity(card_e),
                    crate::inspect::Target::Offer(i),
                );
            }
            None => {
                // 买走的位留着不塌缩：位置固定，玩家才不会觉得"刷新后牌跳了位"。
                let box_e = commands
                    .spawn((
                        Node {
                            width: Val::Px(m.w),
                            height: Val::Px(m.h),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: BorderRadius::all(Val::Px(7.0)),
                            ..default()
                        },
                        BackgroundColor(EMPTY_BG),
                        BorderColor::all(LINE),
                        OfferBg(i),
                        Pickable::default(),
                        ChildOf(row),
                    ))
                    .id();
                commands.spawn((
                    Text::new("已购入"),
                    text_style(13.0, INK_DIM),
                    Pickable::IGNORE,
                    ChildOf(box_e),
                ));
            }
        }
    }
}

// ── UI 骨架 ────────────────────────────────────────────────────────────

/// 建三块固定界面：底部手牌栏、右下体力、居中商店。
///
/// 全部绝对定位：UI 要像参考图那样"浮在战场上"，就不能占掉中间那块给棋盘。
/// 手牌和货架的**内容**不在这里建——它们随买卖变化，由 [`refresh_card_ui`]
/// 按内容指纹重建，骨架只建一次。
fn setup_card_ui(mut commands: Commands) {
    // ── 手牌栏：底部居中，空容器，卡由 refresh 填 ──
    commands.spawn((
        HandRoot,
        Node {
            position_type: PositionType::Absolute,
            bottom: Val::Px(14.0),
            left: Val::Px(0.0),
            width: Val::Percent(100.0),
            // 显式写 Row：默认布局若被全局样式改掉，卡会竖着叠，
            // 而"从左到右"这件事没有任何断言挡得住——只能靠这一行写死。
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::FlexEnd,
            ..default()
        },
        Pickable::IGNORE,
    ));

    // ── 提示行：手牌栏正上方，居中 ──
    //
    // 这一行以前只画在商店面板的标题里。商店默认收起，于是"上阵已满""该格已有单位"
    // 这类拒绝**一个字都看不见**——玩家双击一张牌，画面毫无变化，只能得出
    // "双击坏了"这个结论，而实际上规则正常、提示也在，只是被藏起来了。
    //
    // 拒绝类提示必须出现在**玩家视线所在的位置**：他正在看手牌和棋盘，
    // 不在看一个没打开的面板。
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(190.0),
                left: Val::Px(0.0),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|row| {
            row.spawn((Text::new(""), text_style(15.0, INK_HOT), CardUi::Toast));
        });

    // ── 体力：右下 ──
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(12.0),
                bottom: Val::Px(12.0),
                width: Val::Px(150.0),
                padding: UiRect::all(Val::Px(10.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(RADIUS)),
                ..default()
            },
            BackgroundColor(PANEL),
            BorderColor::all(LINE),
            Pickable::IGNORE,
        ))
        .with_children(|panel| {
            panel.spawn((
                Text::new("体力 8/12"),
                text_style(20.0, INK_HOT),
                CardUi::Stamina,
            ));
            panel.spawn((
                Text::new("下回合 +3"),
                text_style(12.0, INK_DIM),
                CardUi::StaminaHint,
            ));
        });

    // ── 商店按钮：右下、体力上方 ──
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(12.0),
                bottom: Val::Px(84.0),
                width: Val::Px(150.0),
                height: Val::Px(34.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(RADIUS)),
                ..default()
            },
            BackgroundColor(CARD_BG),
            BorderColor::all(LINE),
            // 与「开战」按钮同一个道理：不挂 `Pickable` 的 UI 节点不参与拾取，
            // 按钮画得出来却点不动。这里此前只靠 `B` 键能用，鼠标一直是死的。
            Pickable::default(),
            ShopButton,
        ))
        .with_children(|b| {
            b.spawn((
                Text::new("卡牌商店  B"),
                text_style(13.0, INK),
                Pickable::IGNORE,
            ));
        })
        .observe(click_shop_button);

    // ── 升级棋手按钮：**左下角**，与体力同一笔预算 ──
    //
    // 规则早就有 `E` 买经验，但唯一入口藏在键位表里：玩家盯着"体力 8/12"
    // 时看不到"这 2 点还能换棋手等级"，于是钱只流向买牌。
    // 按钮与 `E` 收敛到同一个 `try_buy_pilot_xp`，两条入口不可能给出两种价格。
    //
    // 2026-12-08：从右下（`right: 12, bottom: 124`）挪到左下。
    // 右下那一列依次是体力、商店、开战，`bottom: 124 + height 44` 正好
    // 压在开战按钮（`bottom: 126, height 40`）上——两个都能点的按钮叠在一起，
    // 玩家点到的永远是后 spawn 的那个，而画面上两个都"看起来能点"。
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(12.0),
                bottom: Val::Px(126.0),
                width: Val::Px(150.0),
                height: Val::Px(44.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: Val::Px(1.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(RADIUS)),
                ..default()
            },
            BackgroundColor(CARD_BG),
            BorderColor::all(INK_HOT),
            Pickable::default(),
            PilotUpgradeButton,
        ))
        .with_children(|b| {
            b.spawn((
                Text::new("升级棋手  E"),
                text_style(13.0, INK),
                Pickable::IGNORE,
                CardUi::XpButton,
            ));
            b.spawn((
                Text::new("Lv1 · 0/4"),
                text_style(11.0, INK_DIM),
                Pickable::IGNORE,
                CardUi::XpHint,
            ));
        })
        .observe(click_pilot_upgrade);

    // ── 棋手天赋：左下角、升级按钮上方 ──
    //
    // 天赋是"升级买到了什么"的唯一兑现物，但它此前只在升级瞬间以三选一出现，
    // 选完就再也看不见。玩家花体力升到 Lv4，无法回答"我现在有几个天赋、
    // 下一个在哪一级"——那让升级变成一次性的抽奖，而不是一条可见的成长路径。
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(12.0),
                bottom: Val::Px(176.0),
                width: Val::Px(150.0),
                height: Val::Px(34.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(RADIUS)),
                ..default()
            },
            BackgroundColor(CARD_BG),
            BorderColor::all(LINE),
            Pickable::default(),
            PilotBookButton,
        ))
        .with_children(|b| {
            b.spawn((
                Text::new("棋手天赋  T"),
                text_style(13.0, INK),
                Pickable::IGNORE,
            ));
        })
        .observe(click_pilot_book);

    // ── 棋手天赋面板：居中，默认收起 ──
    //
    // 根节点铺满全屏但 `Pickable::IGNORE`，只有中间那块面板可拾取。
    // 根节点若可拾取，点棋盘边缘会被它吃掉，症状是"某些格子点不动"。
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                display: Display::None,
                ..default()
            },
            PilotBookRoot,
            Pickable::IGNORE,
        ))
        .with_children(|wrap| {
            wrap.spawn((
                Node {
                    width: Val::Px(560.0),
                    max_height: Val::Percent(78.0),
                    padding: UiRect::all(Val::Px(18.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(5.0),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(RADIUS)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(SHOP_PANEL),
                BorderColor::all(INK_HOT),
                Pickable::default(),
            ))
            .with_children(|panel| {
                panel.spawn((
                    Text::new("棋手天赋"),
                    text_style(16.0, INK_HOT),
                    Pickable::IGNORE,
                ));
                panel.spawn((
                    Node {
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(3.0),
                        ..default()
                    },
                    PilotBookBody,
                    Pickable::IGNORE,
                ));
                panel.spawn((
                    Text::new("点「棋手天赋」按钮关闭 · T 键也可开关"),
                    text_style(11.0, INK_DIM),
                    Pickable::IGNORE,
                ));
            });
        });

    // ── 商店面板：居中偏上，默认收起 ──
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(9.0),
                left: Val::Px(0.0),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                display: Display::None,
                ..default()
            },
            ShopRoot,
            Pickable::IGNORE,
        ))
        .with_children(|wrap| {
            wrap.spawn((
                Node {
                    width: Val::Px(452.0),
                    padding: UiRect::all(Val::Px(14.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(10.0),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(RADIUS)),
                    ..default()
                },
                BackgroundColor(SHOP_PANEL),
                BorderColor::all(LINE),
                Pickable::IGNORE,
            ))
            .with_children(|panel| {
                // 标题行：左边标题，右边提示
                panel
                    .spawn((
                        Node {
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        Pickable::IGNORE,
                    ))
                    .with_children(|row| {
                        // 提示不再画在这里：商店默认收起，画在收起的面板里等于没画。
                        // 唯一的提示行在手牌上方（见 [`setup_card_ui`]）。
                        row.spawn((Text::new("卡牌商店"), text_style(16.0, INK_HOT)));
                    });

                // 货架行：位置固定在标题与提示之间，卡由 refresh 填
                panel.spawn((
                    ShopRow,
                    Node {
                        column_gap: Val::Px(10.0),
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    Pickable::IGNORE,
                ));

                // 操作提示
                panel.spawn((
                    Text::new("F 刷新（1 体力）    A 买第一张    点击卡片直接买    B 关闭"),
                    text_style(12.0, INK_DIM),
                ));
            });
        });
}

// ── 输入 ──────────────────────────────────────────────────────────────

/// 快捷键：B 开关 / F 刷新 / A 买。只在 `Ready` 生效。
///
/// `wallet` 是 [`CardWallet`]：这里要改的四样（商店、手牌、体力、提示）
/// 加上要读的四样（牌池、配置、棋手、阵容）。收成一份不是"把字段换个地方写"——
/// 它让"一次按键能改什么"变成签名上的一句话，而不再靠数参数。
fn card_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    mut wallet: CardWallet,
    mut book: Query<&mut Node, With<PilotBookRoot>>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    // 三选一优先：面板挂着时，B/F/A 都先不响应。
    if crate::pilot::talent_locked(&wallet.pilot) {
        return;
    }
    if keys.just_pressed(KeyCode::KeyB) {
        toggle_shop(&mut wallet.shop, &mut wallet.toast);
        if wallet.shop.open {
            close_talent_book(&mut book, "与商店互斥");
        }
        return;
    }
    if !wallet.shop.open {
        return;
    }
    if keys.just_pressed(KeyCode::KeyF) {
        let ctx = reroll_ctx(
            &wallet.data.config,
            &wallet.shop,
            &wallet.roster,
            &wallet.pool.0,
            &wallet.pilot,
        );
        reroll(
            &mut wallet.shop,
            &wallet.pool.0,
            &mut wallet.stamina,
            &mut wallet.toast,
            &ctx,
        );
    }
    if keys.just_pressed(KeyCode::KeyA)
        && let Some(i) = wallet.shop.affordable(wallet.stamina.current)
    {
        buy(
            &mut wallet.shop,
            &mut wallet.hand,
            &mut wallet.stamina,
            &mut wallet.toast,
            i,
        );
    }
}

/// 自动路径：手牌里没有英雄牌时，买一张买得起的。
///
/// # 为什么这条直到 2026-12-03 才需要
///
/// 起手从"四张英雄牌"改成"三张装备牌"之前，自动局第一波就有牌可打，
/// **商店链路在自动局里一次都没被走过**。现在开局是空阵容：
/// 没有这条，`auto_advance` 会一秒一秒地重试开战，每一次都被
/// "先把手牌打到场上"挡回来——日志上只剩一行停在原地，跑一夜也出不了第一波。
///
/// # 为什么判据是"手里有没有英雄牌"
///
/// 买牌在这套经济里只有一个动机：凑阵容。手里已经有英雄还继续买，
/// 会在第 1 波之前把体力花光，而场上还是空的。
/// 装备牌与锦囊**不参与**这个判断：它们占同一条手牌格，但不能开战——
/// "手里有装备"不等于"不用买人"。
///
/// # 买哪一张：同名同形态优先（2026-12-03 第二次返工）
///
/// 第一版买"货架上第一张买得起的"，跑完整局之后发现日志里**一行锦囊都没有**——
/// 它永远在补新面孔，从不买同名，于是合成一次也不发生，
/// "每 3 次合成换一张锦囊"这条规则在唯一的全自动路径上一次都没被走到。
/// 换成"场上已有的同名优先"之后，自动局才真的会去合成。
fn auto_buy(
    state: Res<State<AppState>>,
    mut hand: ResMut<Hand>,
    mut shop: ResMut<Shop>,
    roster: Res<Roster>,
    mut stamina: ResMut<Stamina>,
    mut toast: ResMut<Toast>,
) {
    if !crate::flags::get().auto_deploy || *state.get() != AppState::Ready {
        return;
    }
    if !hand.has_room() {
        // 手牌满时 `buy` 每帧都会拒绝并弹一条提示——自动局里那是每秒几十条
        // 同一条 toast。这里挡一下，顺带让"手牌满"这件事在自动路径上是静默的。
        return;
    }
    // 判据全在 [`auto_buy_pick`] 里：它是纯函数，三局返工踩出来的四条规则
    // 都钉在那一处，改动不用重跑一整局才知道有没有走反。
    let want_new = hand.heroes().next().is_none() && roster.has_room();
    let Some(index) = auto_buy_pick(&shop.offers, &roster.gods, stamina.current, want_new) else {
        return;
    };
    buy(&mut shop, &mut hand, &mut stamina, &mut toast, index);
}

/// 自动购买挑哪一张：**同名同形态、未觉醒的优先**，否则才买"买得起的第一张"。
///
/// # 为什么抽成纯函数
///
/// 这段判据在三局全自动局里改过三次，每一次的症状都长得一样——
/// **日志里一行「锦囊」都没有**——而原因分别是"从来不买同名"、
/// "人口满了连同名都不买"、"买来的新面孔把手牌塞死"。
/// 留在系统里就只能靠跑一整局（8 分钟）来验证，抽出来之后是几条 `assert`。
///
/// # 四条规则
///
/// 1. **同名 + 同形态**：`merge_if_present` 只按名字找，然后 `play_card`
///    用"同名但不是同一形态"把它退回来——买了也是白花 3 点体力。
/// 2. **未觉醒**：觉醒后那张同名卡不再生效（"已觉醒：这张同名卡不再生效"），
///    买进来就是一张永远打不出去的牌，而它会一直占着手牌格。
/// 3. **买得起**：价格统一 3 点，但仍然读 `cost`，因为分档定价迟早会来。
/// 4. **新面孔只在 `want_new` 时买**：手里有英雄（还没出去）或人口已满
///    （打不出去）时，买新牌等于往手牌里塞一张永远用不上的东西。
///    实测有一次 20 波只成交 8 笔、手牌 8 格在第 12 波前后封死——
///    连"同名可合"的机会也一起封掉了。**同名卡不受这条限制**：
///    它不需要空位，而人口满的时候合成恰好是唯一还能做的事。
fn auto_buy_pick(
    offers: &[Option<Card>],
    gods: &[crate::board::GodEntry],
    budget: u32,
    want_new: bool,
) -> Option<usize> {
    let affordable = |c: &Card| c.cost <= budget;
    let dup = offers.iter().position(|o| {
        o.as_ref().is_some_and(|c| {
            affordable(c)
                && gods
                    .iter()
                    .any(|g| g.name == c.name && g.proto == c.proto && !g.awake)
        })
    });
    if dup.is_some() {
        return dup;
    }
    if !want_new {
        return None;
    }
    // 挑"第一张"而不是"最便宜的"：货架只有 3 格、价格统一，
    // 挑法在这里没有区别；而"最便宜"会因为价格将来分档而多一条要维护的规则。
    offers
        .iter()
        .position(|o| o.as_ref().is_some_and(&affordable))
}

/// 本回合最多刷几次：正好是**一张牌的钱**。
///
/// 6 点/回合的两种花法本来就是"两张牌"或"一张牌 + 三次刷新"，
/// 上限取 3 就是后者。取别的数没有依据——而这个数必须在代码里有个名字，
/// 否则"自动路径刷几次"会变成一个只有日志才能反推出来的隐参数。
const AUTO_REFRESH_PER_TURN: u32 = 3;

/// 自动路径该不该刷新货架。
///
/// # 为什么这是必需品，不是优化
///
/// 刷新是 1 点体力，而 `economy.ron` 把每回合的 6 点定义成
/// 「一张牌（3）+ 三次刷新（3）」或「两张牌（6）」——**刷新是这笔钱的主要去处**。
/// 自动路径原先从不刷新，于是同一个事实在两个方向上被读错：
///
/// 1. **读成"体力过剩"。** 日志里连续 `体力 12 → 14 / 14`：买不到牌
///    （人口满、货架没同名）时剩下的钱无处可去，看着像 6 点给多了。
///    实际是有一半的钱没有出口——给出口，它就被花掉。
/// 2. **读成"玩家不合成"。** 同名卡只能靠每波免费上货撞上，而真人会刷。
///    自动局因此把合成次数记成玩家的**下界**（`docs/18 §6.23.5`）。
///
/// # 三条停止条件
///
/// 1. **本回合刷够 [`AUTO_REFRESH_PER_TURN`]**：`shop.reroll_count` 每回合在
///    `start_round` 里清零，正好是"这一回合刷了几次"。不封顶的话这个系统
///    每帧刷一次，6 点体力在 6 帧里烧光——日志上看像"体力凭空消失"。
/// 2. **留够买一张牌的钱**：`budget >= card_cost + reroll_cost`。刷出好牌
///    却买不起，等于把 1 点体力换成一次看货。
/// 3. **场上还有能合的目标**：刷新的目的是找同名。全都觉醒了或都叠满了，
///    刷出来的同名也合不了（`已觉醒：这张同名卡不再生效` / 叠满即觉醒）。
fn auto_should_refresh(
    gods: &[crate::board::GodEntry],
    refreshes_this_turn: u32,
    budget: u32,
    card_cost: u32,
    reroll_cost: u32,
    max_merges: u8,
) -> bool {
    if refreshes_this_turn >= AUTO_REFRESH_PER_TURN {
        return false;
    }
    if budget < card_cost + reroll_cost {
        return false;
    }
    gods.iter().any(|g| !g.awake && g.merges < max_merges)
}

/// 自动路径：货架上没有值得买的，就刷一次（判据见 [`auto_should_refresh`]）。
///
/// 与 `auto_buy` 共用 `TOG_AUTO_DEPLOY`——能自动布阵的人才谈得上自动刷新。
fn auto_refresh(state: Res<State<AppState>>, mut wallet: CardWallet) {
    if !crate::flags::get().auto_deploy || *state.get() != AppState::Ready {
        return;
    }
    if !wallet.hand.has_room() {
        // 买不了，刷也白刷：`auto_buy` 也在同一处挡住。
        return;
    }
    let cfg = &wallet.data.config;
    let st = &cfg.economy.stamina;
    let want_new = wallet.hand.heroes().next().is_none() && wallet.roster.has_room();
    // 货架上已经有值得买的那一张（同名，或该补的新面孔），先让 `auto_buy` 成交。
    // 这条同时保证两个系统不会抢同一回合的那几点体力：
    // 能买就不刷，刷完再买。
    if auto_buy_pick(
        &wallet.shop.offers,
        &wallet.roster.gods,
        wallet.stamina.current,
        want_new,
    )
    .is_some()
    {
        return;
    }
    if !auto_should_refresh(
        &wallet.roster.gods,
        wallet.shop.reroll_count,
        wallet.stamina.current,
        st.card_cost,
        st.reroll_cost,
        cfg.shop.pools.same_name_max_stacks,
    ) {
        return;
    }
    let ctx = reroll_ctx(
        cfg,
        &wallet.shop,
        &wallet.roster,
        &wallet.pool.0,
        &wallet.pilot,
    );
    reroll(
        &mut wallet.shop,
        &wallet.pool.0,
        &mut wallet.stamina,
        &mut wallet.toast,
        &ctx,
    );
}

/// 自动路径：把手牌里的非英雄牌用掉。
///
/// # 没有它会怎样
///
/// `auto_deploy` 只挑英雄牌（`next_deployable`），永远不会点装备牌。
/// 起手那三张装备牌于是躺在手里占满三格，而且**永远不会被用掉**——
/// 自动局正是本项目唯一能跑完整局的地方，症状就是"装备牌在日志里
/// 一次都不出现，而玩家一上手就能用"。
/// 与薪火接线、助燃接线是同一个形状：量的和玩的是两个游戏。
///
/// # 为什么不需要节流
///
/// 每帧只发一条，而结算会把那张牌消耗掉。三张牌 = 三帧。
/// 加一个 0.6 秒计时器只会让"装备什么时候上身"变成一件要读代码才知道的事。
fn auto_use_special(
    state: Res<State<AppState>>,
    hand: Res<Hand>,
    mut special: MessageWriter<SpecialPlay>,
    mut equip: MessageWriter<EquipRequest>,
) {
    if !crate::flags::get().auto_deploy || *state.get() != AppState::Ready {
        return;
    }
    let Some((slot, is_gear)) = hand.slots.iter().enumerate().find_map(|(i, s)| {
        let c = s.as_ref()?;
        // 英雄牌走布阵，不在这条路上。
        if c.as_hero().is_some() {
            return None;
        }
        Some((i, matches!(c, HandCard::Gear(_))))
    }) else {
        return;
    };
    if is_gear {
        // 自动路径没有"拖给谁"这一步，交给结算自选：挑穿得最少的一尊
        // （`god_id: None`）。**不能**走 `SpecialPlay`——那条路现在只负责
        // 提示玩家"装备要拖到英雄身上"，牌不会被消耗，于是每帧重发同一条，
        // 装备在自动局里永远上不了身。
        equip.write(EquipRequest { slot, god_id: None });
    } else {
        special.write(SpecialPlay { slot });
    }
}

/// 一次「非英雄牌」的使用请求。
///
/// # 为什么用消息，而不是在点击 observer 里直接结算
///
/// 结算要改 `GearPool` / `Forge` / `Session` / `Stamina` 四个资源，而 observer
/// 的参数表就是系统参数表——把五个 `ResMut` 塞进三个 observer（单击、拖拽结束、
/// 双击）等于同一份依赖抄三遍，且每一次都可能少抄一个。
/// 转发成消息之后，三个入口只负责"认出这是非英雄牌"，结算只有一份。
#[derive(Message)]
pub(crate) struct SpecialPlay {
    /// 手牌槽位。
    pub slot: usize,
}

/// 一次「把装备牌穿给某尊」的请求。
///
/// # 为什么装备牌不复用 `SpecialPlay`
///
/// 它和其它非英雄牌有一条根本区别：**有落点**。锦囊与效果牌拖到哪儿都一样，
/// 装备牌拖到谁身上就是谁的。`SpecialPlay` 只有一个 `slot`，
/// 硬塞一个字段进去会让"松手就结算"那条规则变成"看情况结算"，
/// 而那正是这轮要修掉的东西。
///
/// `god_id = None` 是**自动路径**：由 `auto_use_special` 发出，让结算自己挑
/// 一尊穿得最少的。玩家手动拖拽永远给 `Some`——拖到谁就是谁。
#[derive(Message)]
pub(crate) struct EquipRequest {
    /// 手牌槽位。
    pub slot: usize,
    /// 穿给谁。`None` = 自动挑一尊。
    pub god_id: Option<u32>,
}

/// 结算装备牌：**先判能不能穿，再落账**，失败不消耗手牌。
///
/// # 为什么不能先扣牌
///
/// `grant` 会把一份装备记进库存。若先 grant 再 `equip` 失败（该神三槽满了 /
/// 同名到上限 / 这件没货），那张牌就得回滚——回滚路径一旦漏掉，
/// 玩家看到的是"牌没了，装备也没穿上"。把判据放在前面，就没有回滚这回事；
/// 仍保留一次 `revoke` 兜底，因为 `equip` 还可能在 grant 之后失败。
fn resolve_equip_requests(
    mut requests: MessageReader<EquipRequest>,
    state: Res<State<AppState>>,
    data: Res<GameData>,
    roster: Res<Roster>,
    mut hand: ResMut<Hand>,
    mut gear: ResMut<GearPool>,
    mut toast: ResMut<Toast>,
) {
    // 与 `resolve_special_plays` 同一条：不在整备阶段就把队列读空。
    if *state.get() != AppState::Ready {
        requests.clear();
        return;
    }
    let slots = &data.config.equipment.slots;
    let tiers = &data.config.equipment.tiers;

    for req in requests.read() {
        let Some(HandCard::Gear(card)) = hand.slots.get(req.slot).and_then(Option::as_ref) else {
            continue;
        };
        let (idx, tier, name) = (card.idx, card.tier, card.name.clone());
        // 自动路径：挑穿得最少的一尊（同数按阵容顺序）。
        let god_id = req.god_id.or_else(|| {
            roster
                .gods
                .iter()
                .min_by_key(|g| gear.worn_on(g.id).len())
                .map(|g| g.id)
        });
        let Some(god_id) = god_id else {
            toast.warn("阵中还没有英雄，装备无处可穿");
            continue;
        };
        let god_name = roster
            .gods
            .iter()
            .find(|g| g.id == god_id)
            .map_or_else(|| "英雄".to_string(), |g| g.name.clone());
        // 手里这一份还没入库？可叠的件在`copies < stack_limit`时仍然算"新的一份"。
        let need_grant = gear.entries().get(idx).is_some_and(|e| e.can_grant());
        if need_grant && !gear.grant(idx, tier, tiers) {
            toast.warn(format!("{name} 已经到叠加上限，穿不上更多"));
            continue;
        }
        match gear.equip(idx, god_id, &roster, slots) {
            Ok(fit) => {
                // 穿上了才消耗手牌。顺序反过来的话，equip 失败时牌已经没了。
                hand.take(req.slot);
                // 打一行日志：装备牌这条路**必须能被日志回答**。
                // 自动局里没人按 G，若"装备牌到底上没上身"只写在 toast 里，
                // 跑完一局也判不出来——`docs/18 §6.26` 记的就是这个坑。
                println!(
                    "▶ 装备：{god_name} 穿上 {name}（{}/{} 槽 · {}）",
                    gear.worn_on(god_id).len(),
                    slots.per_god,
                    match fit {
                        crate::gear::Fit::Native => "适配",
                        crate::gear::Fit::OffProto => "跨原型，收益打折",
                    }
                );
                match fit {
                    crate::gear::Fit::Native => {
                        toast.show(format!("{god_name} 穿上 {name}（适配）"));
                    }
                    crate::gear::Fit::OffProto => {
                        let want = gear.entries()[idx].cfg.target_proto.name();
                        toast.show(format!("{god_name} 穿上 {name}（本是{want}件，收益打折）"));
                    }
                }
            }
            Err(err) => {
                // 这一份是刚 grant 的就撤回去：别留下一件"到手却没人穿"的孤儿。
                if need_grant {
                    gear.revoke(idx, tiers);
                }
                println!("▶ 装备：{name} 没穿上 —— {}", err.message());
                toast.warn(err.message());
            }
        }
    }
}

/// 效果牌档位 → 玩家等级（1–2 阶 / 3–4 阶 / 5–6 阶，见 `EffectCardCfg::rank_range`）。
///
/// 单独一个函数而不是在开奖处内联：档位边界一变，这里与配置的
/// `bracket` 语义必须同时改，写在一起才有机会被下一个人看见。
fn trick_bracket(level: u8) -> u8 {
    if level <= 2 {
        1
    } else if level <= 4 {
        2
    } else {
        3
    }
}

/// 结算非英雄牌：装备到手、锦囊打开、效果生效。
///
/// # 形参多的理由
///
/// 它确实要动四样东西，而这四样的语义本来就不在一处（装备在 `gear`、
/// 石料在 `forge`、局进度在 `session`、体力在自己那一份）。
/// 收进一个 `SystemParam` 只是把同样四行挪到别处，外加一层要单独维护的样板；
/// 而这里没有第二个系统会用同一组依赖，聚合起来没人受益。
#[allow(clippy::too_many_arguments)]
fn resolve_special_plays(
    mut requests: MessageReader<SpecialPlay>,
    state: Res<State<AppState>>,
    data: Res<GameData>,
    pool: Res<CardPool>,
    roster: Res<Roster>,
    // 效果牌「研读会」要给棋手加经验，而加经验会升级、会排天赋——
    // 所以这一份必须可变。只读的话，那张牌会变成"点了没反应"。
    mut pilot: ResMut<Pilot>,
    mut hand: ResMut<Hand>,
    mut gear: ResMut<GearPool>,
    mut forge: ResMut<Forge>,
    mut session: ResMut<Session>,
    mut stamina: ResMut<Stamina>,
    mut deploy: ResMut<Deploy>,
    mut toast: ResMut<Toast>,
) {
    // 不在整备阶段就把队列读空：留着的话，下一轮整备会突然生效一张牌，
    // 玩家看到的是"我什么都没点，怎么多了件装备"。
    if *state.get() != AppState::Ready {
        requests.clear();
        return;
    }
    let slots_cfg = &data.config.equipment.slots;
    let tiers = &data.config.equipment.tiers;

    for req in requests.read() {
        let Some(card) = hand.take(req.slot) else {
            continue;
        };
        match card {
            // 英雄牌不该走这条路。**放回去**，不吞掉——吞掉就是一张牌
            // 凭空消失，而玩家只记得自己点过它。
            HandCard::Hero(c) => {
                hand.slots[req.slot] = Some(HandCard::Hero(c));
            }
            HandCard::Gear(g) => {
                // 装备牌**不再"点一下就到手"**（2026-12-04）。
                // 它必须拖到某个英雄身上——见 `end_drag` 与 `resolve_equip_requests`。
                // 放回去而不是吞掉：玩家点过的那张牌不能凭空消失。
                hand.slots[req.slot] = Some(HandCard::Gear(g));
                toast.warn("装备要拖到英雄身上才穿得上");
            }
            HandCard::Trick => {
                // 档位取**打开这一刻**的棋手等级，不是发出那一刻。
                // 攒到 Lv5 才开的锦囊不该退化成一张 Lv1 的牌——
                // "攒着不开"本来就是策略，不该被惩罚。
                let bracket = trick_bracket(pilot.level());
                let picks: Vec<_> = data.config.shop.live_effects_of(bracket).collect();
                let roll = deploy.next_rand();
                let picked = if picks.is_empty() {
                    None
                } else {
                    picks.get((roll % picks.len() as u64) as usize).copied()
                };
                let Some(cfg) = picked else {
                    // `check_shop` 保证每档至少一张，走到这里说明校验被绕过了。
                    // 把锦囊**放回去**：烧掉它等于"这张牌神秘消失"。
                    hand.slots[req.slot] = Some(HandCard::Trick);
                    toast.warn("这一档没有可用的效果牌（check_shop 本应拦住）");
                    continue;
                };
                let Some(kind) = cfg.effect else {
                    hand.slots[req.slot] = Some(HandCard::Trick);
                    toast.warn("这张效果牌还没有落点");
                    continue;
                };
                toast.show(format!("锦囊开出一张：{}（{}）", cfg.name, cfg.desc));
                // 同格替换：锦囊占了这一格，打开后效果牌**还在这一格**。
                // 换成"打开后腾出一格"的话，玩家会看到手牌栏抖一下，
                // 而他要的东西没有出现在原处。
                hand.slots[req.slot] = Some(HandCard::Effect(EffectCard {
                    id: cfg.id.clone(),
                    name: cfg.name.clone(),
                    desc: cfg.desc.clone(),
                    kind,
                }));
            }
            HandCard::Effect(e) => {
                let line = match e.kind {
                    EffectKind::Faith(n) => {
                        session.run.add_faith(u64::from(n));
                        format!("香火 +{n}")
                    }
                    EffectKind::Stone(n) => {
                        forge.stones = forge.stones.saturating_add(u32::from(n));
                        format!("淬炼石 +{n}（现 {} 块）", forge.stones)
                    }
                    // **不夹上限**：超上限是一次性窗口，夹住等于
                    // "说好给 6 点，实际只到 2 点"，而且不报错。
                    EffectKind::Stamina(n) => {
                        stamina.current = stamina.current.saturating_add(n);
                        format!("体力 +{n}（现 {}/{}）", stamina.current, stamina.max)
                    }
                    EffectKind::HandSlot(n) => {
                        for _ in 0..n {
                            hand.slots.push(None);
                        }
                        format!("手牌槽 +{n}（现 {} 格）", hand.slots.len())
                    }
                    EffectKind::Gear(tier) => {
                        let roll = deploy.next_rand();
                        // `can_grant` 而不是 `!owned`：可叠三件的装备
                        // 在拿到第一件之后仍然能被效果牌选中。
                        let free: Vec<usize> = gear
                            .entries()
                            .iter()
                            .enumerate()
                            .filter(|(_, e)| e.can_grant())
                            .map(|(i, _)| i)
                            .collect();
                        // `max(1)` 防除零；空表时 `get(0)` 自然是 `None`。
                        match free
                            .get((roll % free.len().max(1) as u64) as usize)
                            .copied()
                        {
                            Some(i) => {
                                let name = gear.entries()[i].cfg.name.clone();
                                gear.grant(i, tier, tiers);
                                // `n` 是全队件数：按每神槽数铺满。
                                // 效果牌给的是"一件装备"，但自动路径顺手把它穿上，
                                // 免得玩家为一张效果牌再拖一次。
                                let cap = usize::from(slots_cfg.per_god)
                                    .saturating_mul(roster.gods.len());
                                let worn = gear.auto_equip(&roster, slots_cfg, cap);
                                format!("{name} T{tier} 到手 · 全队已穿 {worn} 件")
                            }
                            None => "库存里已经没有可到手的装备了".to_string(),
                        }
                    }
                    // 研读会：直接给棋手经验。走 `gain_xp` 而不是 `add_xp`，
                    // 所以它会连锁升级、会触发升级返还、也会排天赋三选一。
                    // 走 `add_xp` 的话，这张牌就是一条绕过所有升级后果的捷径，
                    // 而"升级要付代价"正是这套系统的全部张力所在。
                    EffectKind::Xp(n) => {
                        let before = pilot.level();
                        let gain = pilot.gain_xp(n, &roster, pool.cards(), &data.config);
                        let after = pilot.level();
                        let refund = if gain.refunded > 0 {
                            format!("，升级返还 +{}", gain.refunded)
                        } else {
                            String::new()
                        };
                        if after > before {
                            format!(
                                "棋手经验 +{n}{refund}：Lv{before} → Lv{after}，人口上限 {} 人",
                                pilot.deploy_cap(&data.config)
                            )
                        } else {
                            format!(
                                "棋手经验 +{n}{refund}：仍为 Lv{after}，还差 {}",
                                pilot.to_next(&data.config).unwrap_or(0)
                            )
                        }
                    }
                    EffectKind::RecruitHero => {
                        let roll = deploy.next_rand();
                        let cap = pilot.rank_cap(&data.config);
                        let cands: Vec<&Card> =
                            pool.cards().iter().filter(|c| c.rank <= cap).collect();
                        let picked = if cands.is_empty() {
                            None
                        } else {
                            cands.get((roll % cands.len() as u64) as usize).copied()
                        };
                        match picked {
                            Some(c) => {
                                let name = c.name.clone();
                                if hand.push(HandCard::Hero(c.clone())) {
                                    format!("{name} 入袋")
                                } else {
                                    format!("{name} 无处安放：手牌已满")
                                }
                            }
                            None => "没有可征募的英雄".to_string(),
                        }
                    }
                };
                toast.show(format!("{}：{line}", e.name));
                // 自动局没人看 toast。锦囊 → 效果牌这条链是本轮新规则，
                // 日志里没有它，验收就只剩"我点过，好像出来了"。
                // 带上配置 id：名字可能重复，id 不会。
                println!("▶ 效果牌 {}（id {}）：{line}", e.name, e.id);
            }
        }
    }
}

/// 点手牌：**双击直接出牌，单击选中**。
///
/// 单选是两段式（选牌 → 点格子），双击是"系统替 you 挑一格"。
/// 两者都要：两段式是精确布阵，双击是快——一局要打 9 波、每波可能买牌，
/// 每次布阵都点两下会让整备阶段变成操作负担。
///
/// # 双击从哪来
/// picking 已经内置了连击计数：`PointerClick::count` 是"连续第几次点击"，
/// 间隔阈值由 `PickingSettings::multi_click_interval` 决定（默认 500ms）。
/// 自己开一个计时器记"上次点这张牌是什么时候"会与引擎的判定不一致——
/// 玩家在 480ms 内点了两下，引擎认为是双击，自制的计时器可能认为是两次单击。
///
/// # 拖拽的时候这里什么都不做
/// `PointerDragStart` 在**第一次指针移动**时就触发（没有距离阈值），
/// 所以每次点击都可能顺带触发一次拖拽。真正区分"拖"和"按着抖了一下"的
/// 是 `PointerDrag` 里累计的距离（见 [`update_drag`]），在这里表现为
/// `drag_moved()`。已经拖动了就交给 [`end_drag`] 处理落点，
/// 否则松手这一刻会有两条规则同时想处理同一张牌。
// 八个参数是三个入口（单击 / 拖拽结束 / 双击）共用一份"认出非英雄牌"的判断
// 换来的：把 `special` 换成在 observer 里直接结算，就要把
// `GearPool`/`Forge`/`Session`/`Stamina` 四个 `ResMut` 再抄两遍。
#[allow(clippy::too_many_arguments)]
fn click_hand_card(
    event: On<PointerClick>,
    cards: Query<&HandSlot>,
    state: Res<State<AppState>>,
    hand: Res<Hand>,
    mut deploy: ResMut<Deploy>,
    mut toast: ResMut<Toast>,
    mut play: MessageWriter<PlayRequest>,
    mut special: MessageWriter<SpecialPlay>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    let Ok(card) = cards.get(event.entity) else {
        return;
    };
    // 重建之后旧实体的 observer 已经随实体消失，这里再验一次槽位，
    // 防止"点了一张已经被打出去的牌"把选中态指回空槽。
    if hand.slots.get(card.0).and_then(Option::as_ref).is_none() {
        return;
    }
    if deploy.drag_moved() {
        return;
    }

    // 非英雄牌：点一下就结算，不需要选格子。
    //
    // 放在双击判断**之前**，因为对它们来说"单击 / 双击"没有区别：
    // 双击不会是"打出两次"——第一次结算后槽位已空，第二次在函数开头
    // 就被挡掉了。而锦囊是**同格替换**，双击会顺手把开出的效果牌也用掉，
    // 那正是玩家的本意（连点两下 = 打开并使用）。
    if !matches!(
        hand.slots.get(card.0).and_then(Option::as_ref),
        Some(HandCard::Hero(_))
    ) {
        deploy.selected = None;
        trace(format!("click：槽 {} 非英雄牌 → 直接结算", card.0));
        special.write(SpecialPlay { slot: card.0 });
        return;
    }

    if event.count >= 2 {
        deploy.selected = None;
        trace(format!("click：槽 {} 双击（count=2）→ 出牌", card.0));
        play.write(PlayRequest {
            slot: card.0,
            at: DropAt::Anywhere,
        });
        return;
    }

    trace(format!(
        "click：实体 {} 槽 {} 单击（count={}）→ 选中切换",
        event.entity, card.0, event.count
    ));
    deploy.selected = if deploy.selected == Some(card.0) {
        None
    } else {
        Some(card.0)
    };
    toast.show(if deploy.selected.is_some() {
        "已选中 · 点格子精确布阵，或双击直接打出"
    } else {
        "已取消选择"
    });
}

/// 按住一张牌开始拖。
fn start_drag(
    event: On<PointerDragStart>,
    cards: Query<&HandSlot>,
    state: Res<State<AppState>>,
    hand: Res<Hand>,
    mut deploy: ResMut<Deploy>,
    mut toast: ResMut<Toast>,
    mut transforms: Query<&mut UiTransform>,
) {
    if *state.get() != AppState::Ready || event.button != PointerButton::Primary {
        return;
    }
    let Ok(card) = cards.get(event.entity) else {
        return;
    };
    if hand.slots.get(card.0).and_then(Option::as_ref).is_none() {
        return;
    }
    // 上一把若在拖拽中途被打断（切状态、窗口失焦），偏移会留在卡上。
    // 开局清一次，牌就不会"自己飘着"。
    if let Ok(mut transform) = transforms.get_mut(event.entity) {
        transform.translation = Val2::ZERO;
    }
    deploy.begin_drag(card.0);
    toast.show("拖到己方格子松手（同名英雄则直接升级）");
}

/// 拖拽中：只负责判断"这次到底算不算拖"。
///
/// 阈值判定放在这里而不是 `PointerDragStart` 里：那个事件在第一次移动就发，
/// 此时 `distance` 还是 0。用 `PointerDrag` 的累计位移，
/// 玩家手抖 2px 不会被当成拖拽——否则"想点一下"和"想拖一下"会混成同一件事。
fn update_drag(
    event: On<PointerDrag>,
    state: Res<State<AppState>>,
    mut deploy: ResMut<Deploy>,
    mut transforms: Query<&mut UiTransform>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    // 不管有没有超过阈值都跟手：玩家按住那一刻就该看到"这张牌被我拿起来了"。
    // 阈值只决定**松手时算拖拽还是算点击**，不决定视觉要不要动。
    if let Ok(mut transform) = transforms.get_mut(event.entity) {
        let (x, y) = match (transform.translation.x, transform.translation.y) {
            (Val::Px(x), Val::Px(y)) => (x, y),
            _ => (0.0, 0.0),
        };
        transform.translation = Val2::px(x + event.delta.x, y + event.delta.y);
    }
    if !deploy.drag_moved() && event.distance.length() >= DRAG_SLOP {
        deploy.mark_drag_moved();
        trace(format!(
            "drag：位移 {:.1}px 超过阈值",
            event.distance.length()
        ));
    }
}

/// 拖拽松手：把**松手处的屏幕坐标**换成格子，交给布阵逻辑。
///
/// 落点用 `event.pointer.position` 而不是当前鼠标位置：两者在松手这一帧通常相同，
/// 但事件里带的是**这次拖拽结束时的**位置，语义更准，也不受帧序影响。
/// 拖拽收尾要动的东西：拖拽状态、提示、牌的位置、以及这一下要发出去的出牌请求。
///
/// 这四样只有拖拽这条路径会用，且必须**一起**用：拿了状态就得给结果
/// （发请求或给出拒绝理由），四样里单拿一样都会漏掉一条反馈路径。
#[derive(SystemParam)]
struct DragEnd<'w, 's> {
    /// 拖拽状态（取出起点槽位）。
    deploy: ResMut<'w, Deploy>,
    /// 拒绝时的提示。
    toast: ResMut<'w, Toast>,
    /// 松手后把牌弹回原位。
    transforms: Query<'w, 's, &'static mut UiTransform>,
    /// 落点合法时发给出牌系统。
    play: MessageWriter<'w, PlayRequest>,
    /// 手牌（判断拖的是不是非英雄牌）。
    hand: Res<'w, Hand>,
    /// 非英雄牌改为"松开就结算"，不看落点。
    special: MessageWriter<'w, SpecialPlay>,
    /// 阵容：装备牌必须落在**有英雄的格子**上。
    roster: Res<'w, Roster>,
    /// 装备牌的落点请求。
    equip: MessageWriter<'w, EquipRequest>,
}

fn end_drag(
    event: On<PointerDragEnd>,
    state: Res<State<AppState>>,
    shape: Res<BoardShape>,
    cameras: Query<(&Camera, &GlobalTransform)>,
    mut end: DragEnd,
) {
    // 松手就把牌放回原位——不论这一下算拖拽还是算点击。
    if let Ok(mut transform) = end.transforms.get_mut(event.entity) {
        transform.translation = Val2::ZERO;
    }
    // 先取"是否真的拖了"，再清状态：`end_drag` 一旦拿走状态，就无从判断了。
    let Some(slot) = end.deploy.end_drag() else {
        trace("drag end：没超过阈值，按点击处理");
        return;
    };
    if *state.get() != AppState::Ready {
        trace(format!("drag end：不在整备阶段（{:?}），丢弃", state.get()));
        return;
    }
    // 装备牌：**有落点**。拖到哪个英雄身上就穿给谁（2026-12-04）。
    //
    // 这里必须先算落点，不能沿用下面"非英雄牌松手就结算"那条：
    // 装备的语义是"给这尊神穿"，没有对象就没有意义。
    if matches!(
        end.hand.slots.get(slot).and_then(Option::as_ref),
        Some(HandCard::Gear(_))
    ) {
        let Some((camera, cam_transform)) = cameras.iter().next() else {
            trace("drag end：找不到相机");
            return;
        };
        let Some((row, col)) =
            cell_at_screen(event.pointer.position, camera, cam_transform, &shape)
        else {
            trace("drag end：装备牌松手在棋盘外");
            end.toast.warn("装备要拖到英雄身上");
            return;
        };
        let Some(god) = end.roster.occupant(row, col) else {
            trace(format!("drag end：装备牌落在空格 ({row},{col})"));
            end.toast.warn("这一格没有英雄，装备要拖到英雄身上");
            return;
        };
        let god_id = god.id;
        trace(format!("drag end：槽 {slot} 装备 → 神 {god_id}"));
        end.equip.write(EquipRequest {
            slot,
            god_id: Some(god_id),
        });
        return;
    }
    // 其余非英雄牌（锦囊 / 效果）：拖到哪儿都一样，松手就算"用了它"。
    //
    // 放在"算落点"之前，因为它没有落点可言——而先算落点会得到
    // "没有落在己方格子"这种**错误的劝退**：玩家拖的是锦囊牌，
    // 提示却说他的位置不对。
    if !matches!(
        end.hand.slots.get(slot).and_then(Option::as_ref),
        Some(HandCard::Hero(_))
    ) {
        trace(format!("drag end：槽 {slot} 非英雄牌 → 直接结算"));
        end.special.write(SpecialPlay { slot });
        return;
    }
    let Some((camera, cam_transform)) = cameras.iter().next() else {
        trace("drag end：找不到相机");
        return;
    };
    let Some((row, col)) = cell_at_screen(event.pointer.position, camera, cam_transform, &shape)
    else {
        // 松手在棋盘之外（包括 UI 面板上）：不发请求，牌留在手里。
        // 这里必须给提示——否则玩家会以为"拖出去了但没反应"，反复尝试。
        trace(format!(
            "drag end：{:?} 不在己方格上",
            event.pointer.position
        ));
        end.toast.warn("没落在己方格子上，牌还在手里");
        return;
    };
    trace(format!("drag end：槽 {slot} → 格 ({row},{col})"));
    end.play.write(PlayRequest {
        slot,
        at: DropAt::Cell(row, col),
    });
}

/// 点商店按钮 = 按 B。
fn click_shop_button(
    _: On<PointerClick>,
    mut shop: ResMut<Shop>,
    mut toast: ResMut<Toast>,
    mut book: Query<&mut Node, With<PilotBookRoot>>,
    pilot: Res<Pilot>,
) {
    // 三选一挂着时不开商店：面板在屏幕正中，商店在它上方，
    // 两块同时出现时货架会压住天赋标题。规则已经在 `card_hotkeys` 里
    // 锁过一次，按钮必须走同一条判据——否则"键盘不让开、鼠标能开"。
    if crate::pilot::talent_locked(&pilot) {
        toast.warn("先选完这张天赋（1 / 2 / 3），再开商店");
        return;
    }
    toggle_shop(&mut shop, &mut toast);
    if shop.open {
        close_talent_book(&mut book, "与商店互斥");
    }
}

/// 点候选卡 = 买那一张。
///
/// `PointerClick` 是实体事件，`event.entity` 就是被点中的实体。
/// 这里用 `Query<&OfferBg>` 反查下标——不把下标塞进 `PointerClick` 里，
/// 因为那是引擎类型，塞不进去。
fn click_offer(
    event: On<PointerClick>,
    offers: Query<&OfferBg>,
    mut shop: ResMut<Shop>,
    mut hand: ResMut<Hand>,
    mut stamina: ResMut<Stamina>,
    mut toast: ResMut<Toast>,
) {
    let Ok(bg) = offers.get(event.entity) else {
        return;
    };
    buy(&mut shop, &mut hand, &mut stamina, &mut toast, bg.0);
}

// ── 每帧刷新 ──────────────────────────────────────────────────────────

/// 每帧：显隐、文本、买得起与否，以及**按内容指纹重建卡面**。
///
/// 为什么重建而不是原地改文本：卡面的信息量来自结构（角标、色带、四段版式），
/// "改一张卡"实际要改六七个节点。买卖是低频事件（一次点击一次重建），
/// 重建的成本远低于维护一套增量更新卡面的逻辑——后者每加一个字段就要多一处同步。
///
/// 参数只剩四个：读的一包（[`CardWorld`]）、节点查询一包（[`CardNodes`]）、
/// 指纹与命令各一个。拆包之后正文一行没改——离场的是签名，不是逻辑。
fn refresh_card_ui(
    world: CardWorld,
    nodes: CardNodes,
    mut sig: ResMut<UiSig>,
    mut commands: Commands,
) {
    let CardWorld {
        shop,
        hand,
        deploy,
        roster,
        stamina,
        pilot,
        data,
        toast,
    } = world;
    let CardNodes {
        hand_root,
        shop_row,
        hand_cards,
        offer_cards,
        mut root,
        mut texts,
        mut offer_bgs,
    } = nodes;
    // ① 商店显隐
    let want = if shop.open {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in &mut root {
        if node.display != want {
            node.display = want;
        }
    }

    // ② 手牌：**内容**变了才整行重建。
    //
    // 选中态不进指纹——这一条是双击能不能工作的全部原因。选中会让整行重建，
    // 重建换掉了卡实体，而 picking 的连击计数与"按下的实体"都是按实体记的：
    // 第二下点击落到一张新实体上，`count` 从 1 重来，`>= 2` 的分支永远进不去。
    // 选中只是一圈描边，改它不需要动实体树（见 [`sync_selection`]）。
    let hand_sig = hand.signature();
    // **拖拽期间冻结重建。**
    //
    // 重建会 despawn 旧卡实体，而正在被拖的那张也在其中：实体一消失，
    // `PointerDragEnd` 的目标就没了，observer 不触发——这次拖拽永久丢失
    // （牌从手里消失了，或者飞出去什么都没发生）。
    //
    // 这个坑有个具体的触发路径：`begin_drag` 会清掉选中态（拖拽优先），
    // 于是"先单击选中 A、再拖 A"会**因为选中态变化**触发一次重建，
    // 正好把手上这张炸掉。拖拽只有几百毫秒，期间不重建没有任何副作用。
    let dragging = deploy.dragging().is_some();
    if !dragging && sig.hand.as_deref() != Some(hand_sig.as_str()) {
        for entity in &hand_cards {
            commands.entity(entity).despawn();
        }
        if let Some(root_entity) = hand_root.iter().next() {
            fill_hand(&mut commands, root_entity, &hand, deploy.selected);
            sig.hand = Some(hand_sig);
        }
    }

    // ③ 货架：同上。指纹只看"哪几张、还剩几张"，
    //    买得起买不起不进指纹——那只改底色，进指纹会让每次体力变化都重建整排。
    let mut shop_sig = shop
        .offers
        .iter()
        .map(|o| o.as_ref().map_or("-", |c| c.name.as_str()))
        .collect::<Vec<_>>()
        .join("|");
    // 高光也进指纹：货架没变但玩家刚把同名卡打上场时，边框要立刻亮起来。
    // 反过来若漏了这一半，玩家看到的是"我上了他，货架却没反应"——
    // 和按钮点了没反应一样，属于静默失效。
    shop_sig.push('#');
    shop_sig.push_str(
        &roster
            .gods
            .iter()
            .map(|g| g.name.as_str())
            .collect::<Vec<_>>()
            .join("|"),
    );
    if sig.shop.as_deref() != Some(shop_sig.as_str()) {
        for entity in &offer_cards {
            commands.entity(entity).despawn();
        }
        if let Some(row_entity) = shop_row.iter().next() {
            fill_shop(&mut commands, row_entity, &shop, &stamina, &roster);
            sig.shop = Some(shop_sig);
        }
    }

    // ④ 固定文本
    for (slot, mut text, mut color) in &mut texts {
        let (next, ink) = match *slot {
            CardUi::Stamina => (
                format!("体力 {}/{}", stamina.current, stamina.max),
                if stamina.current == 0 {
                    INK_DIM
                } else {
                    INK_HOT
                },
            ),
            // 棋手等级放在这里而不是单独开一块面板：它和体力是同一笔预算，
            // 分两块放会让玩家以为它们是两件事。
            CardUi::StaminaHint => (
                {
                    // 人口写成"6+3=9"而不是只写 9：玩家看到一个比等级表大的数，
                    // 必须能当场归因到天赋/棋手上，否则会以为界面算错了。
                    let (base, delta, real) = pilot.capacity_breakdown(&data.config);
                    let pop = if delta == 0 {
                        format!("人口 {real}")
                    } else {
                        format!("人口 {base}{delta:+}={real}")
                    };
                    format!(
                        "下回合 +{} · {} Lv{}（{pop}）",
                        stamina.per_turn,
                        pilot.name(&data.config),
                        pilot.level(),
                    )
                },
                INK_DIM,
            ),
            CardUi::XpButton => {
                // 价格**只能**从 `energy_to_next` 取（补齐制：一次付清本级缺口）。
                // 界面上写死 `缺口 × 汇率` 的那一行算术，迟早与真正的扣费分叉，
                // 而症状是"按钮写 12、扣了 17"——不崩、不报，只是玩家不再信这个数。
                if pilot.progress.is_max() {
                    ("棋手已满级  E".to_string(), INK_DIM)
                } else if pilot.has_pending_talent() {
                    ("先选天赋 · 再升级".to_string(), INK_DIM)
                } else {
                    let cost = pilot.energy_to_next(&data.config).unwrap_or(0);
                    (
                        format!("升级棋手  E · {cost}体力"),
                        if stamina.current >= cost {
                            AWAKE_GOLD
                        } else {
                            INK_DIM
                        },
                    )
                }
            }
            CardUi::XpHint => {
                let need = pilot.to_next(&data.config);
                let label = match need {
                    None => format!("Lv{} · 天赋已开完", pilot.level()),
                    Some(left) => {
                        let have = pilot.progress.xp();
                        let total = have + left;
                        format!("Lv{} · {have}/{total}", pilot.level())
                    }
                };
                (label, INK_DIM)
            }
            CardUi::Toast => (
                if toast.ttl > 0.0 {
                    toast.text.clone()
                } else {
                    String::new()
                },
                if toast.awake {
                    AWAKE_GOLD
                } else if toast.warn {
                    WARN
                } else {
                    INK_HOT
                },
            ),
        };
        if text.0 != next {
            text.0 = next;
        }
        if color.0 != ink {
            color.0 = ink;
        }
    }

    // ⑤ 买得起 / 买不起只改卡底亮度，不重建
    for (bg, mut color) in &mut offer_bgs {
        let want = match shop.offers.get(bg.0) {
            Some(Some(card)) if card.cost <= stamina.current => CARD_BG,
            Some(Some(_)) => POOR_BG,
            _ => EMPTY_BG,
        };
        if color.0 != want {
            color.0 = want;
        }
    }
}

/// 把选中态写到描边上——**原地改，不重建**。
///
/// 这个系统存在的唯一理由是保住实体身份：双击靠 `PointerClick::count`，
/// 而那个计数按实体存。整行重建会让第二次点击落到新实体、计数回到 1。
///
/// 只在 `Deploy` 变化时跑。注意 `Deploy` 里还有 `hover`，鼠标划格子也会让它变脏，
/// 所以循环里必须"值不同才写"：无脑写 `Node.border` 会把整棵 UI 树每帧标脏。
fn sync_selection(
    deploy: Res<Deploy>,
    mut cards: Query<(&HandSlot, &CardBorder, &mut BorderColor, &mut Node)>,
) {
    if !deploy.is_changed() {
        return;
    }
    for (card, base, mut border, mut node) in &mut cards {
        let on = deploy.selected == Some(card.0);
        let want = if on { INK_HOT } else { base.0 };
        // `BorderColor` 是四边分开存的（四边同色时 `left` 就是代表色）。
        // 比较 `left` 而不是整块相等，是为了让"值没变就不写"这条守卫成立。
        if border.left != want {
            *border = BorderColor::all(want);
        }
        let width = if on { 2.0 } else { 1.0 };
        let next = UiRect::all(Val::Px(width));
        if node.border != next {
            node.border = next;
        }
    }
}

/// 提示计时。
fn tick_toast(time: Res<Time>, mut toast: ResMut<Toast>) {
    if toast.ttl <= 0.0 {
        return;
    }
    toast.ttl -= time.delta_secs();
    if toast.ttl < 0.0 {
        toast.ttl = 0.0;
        toast.text.clear();
    }
}

/// 一次"新回合开张"的结果。给提示行用，不参与任何判定。
pub(crate) struct RoundStart {
    /// 开张前的体力。
    pub stamina_before: u32,
    /// 实际恢复的体力（可能因上限被截断）。
    pub gained: u32,
    /// 开张前的棋手等级。
    pub level_before: u8,
    /// 开张后的棋手等级。
    pub level_after: u8,
    /// 这一回合实际发到的自然经验（0 = 第 1 回合 / 重打 / 已满级）。
    pub xp_gained: u32,
    /// 因升级而**额外**返还的经验（朱武在场 / 勤学天赋，`docs/29 §7`）。
    ///
    /// 与 `xp_gained` 分开：前者是规则给的，后者是"升级本身又还了你一点"。
    /// 合在一起的话，日志里 `+3` 到底是拍卖回合的 3、还是 1+2 的返还，
    /// 读的人要回去查时点表才能判断。
    pub xp_refunded: u32,
    /// 是否补满（背水那一次）。
    pub refilled: bool,
}

/// 这一次"开张"是哪一种来路。
///
/// # 为什么值得一个类型
///
/// 体力补不补满、经验发不发，本来是两件不同的事，但在 [`start_round`] 里
/// 它们永远一起被决定。分开写成 `refill: bool` + `round: Option<u8>` 的时候，
/// 四种组合全都合法，而其中两种是 bug：
///
/// | 组合 | 后果 |
/// |---|---|
/// | `(false, Some(r))` | 正常：打赢出结算页 |
/// | `(true, None)` | 正常：首次失败背水补满 |
/// | `(false, None)` | 正常：再次失败，只恢复不补满 |
/// | `(true, Some(r))` / `(false, Some(r))` 用在重打 | 刷经验 |
///
/// 收成枚举之后，第三列那种写法根本写不出来。这与 `ctx.rs` 那一节同源：
/// 聚合的目的不是省参数，是**让非法状态不可表达**。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RoundOpen {
    /// 回合真的推进到了第 `round` 回合：按 `pilot.ron` 的 `natural` 发经验。
    ///
    /// 回合号从 1 起，第 1 回合发 `first_round`（配置里是 0）。
    Advance(u8),
    /// 输了一波，退回本房第 1 波重打**同一波**：体力照给、货架照换，**经验不发**。
    ///
    /// 发经验就等于把"故意输"变成刷经验的最优解——输一波少一波香火，
    /// 而那一波本来也打不赢，于是刷经验永远划算。
    Retry {
        /// 首次失败补满体力（每局一次）。给两次同样会变成"故意输换体力"。
        refill: bool,
    },
    /// 拿不到回合号（这一波是最后一波 / 一局已结束）：体力与货架照常，**经验不发**。
    ///
    /// 与 [`RoundOpen::Retry`] 分开写，是因为两者"为什么不发"的理由不同：
    /// 一个是规则不许，一个是**没有下一回合可结算**。合成一支的话，
    /// 下一个人会以为"打完了最后一波"等于"这是一次重打"。
    Unknown,
}

/// 新回合开张：体力、棋手经验、货架，一次做完。
///
/// # 为什么是一个函数而不是两处 `if`
/// "进新回合"有**两个入口**：打赢后从结算页出来（[`grant_stamina`]，
/// 挂在 `OnExit(Reward)`），以及输了烧神火重打（`state::settle_battle`，
/// 从战斗页直接回整备）。两处各写一遍的话，"重打时商店不换货"
/// 这种偏差不会报错，只会让玩家觉得"重打的那一局特别难",
/// 然后把它归因成数值问题。
///
/// # 为什么抽货架也在这里
/// 回合之所以是回合，是因为**它给你新货**。只加体力不换货的话，
/// 第二波看到的三张牌和第一波一模一样，整备就退化成"看旧货架"——
/// 而玩家手里那 3 点体力也就只有"买那两张不想买的"一个去处。
///
/// # `open` 为什么是枚举而不是两个参数
///
/// 它原本是 `refill: bool` + `round: Option<u8>` 两个独立入参，见 [`RoundOpen`]。
/// 合成一个之后，"重打却发经验"与"推进却不发经验"这两种写法不可表达——
/// 而它们各自对应一个查不出来的症状：前者让"故意输"成为刷经验的最优解，
/// 后者让玩家的等级悄悄慢一拍。
pub(crate) fn start_round(
    stamina: &mut Stamina,
    pilot: &mut Pilot,
    shop: &mut Shop,
    pool: &[Card],
    roster: &crate::board::Roster,
    config: &Config,
    open: RoundOpen,
) -> RoundStart {
    let (refill, round) = match open {
        RoundOpen::Advance(round) => (false, Some(round)),
        RoundOpen::Retry { refill } => (refill, None),
        RoundOpen::Unknown => (false, None),
    };
    // 回合推进也要推进抽卡种子的两个分量之一。
    // 不推进的话，每回合的"自动上货"都是同一手牌——
    // 而症状是"商店从来不变"，看起来像 bug，其实是种子少了一个输入。
    shop.turn = shop.turn.saturating_add(1);
    shop.reroll_count = 0;

    let stamina_before = stamina.current;
    let level_before = pilot.level();
    stamina.current = if refill {
        stamina.max
    } else {
        (stamina.current + stamina.per_turn).min(stamina.max)
    };
    let gained = stamina.current - stamina_before;

    // 棋手的自然经验与体力在**同一个入口**结算（`docs/16 §1.1` 的第一条轨）。
    // 另开一个系统也能跑，但两处的时序迟早对不上，
    // 而症状是"偶尔少 1 点经验"——这种偏差不会报错，只会让配平表慢慢失真。
    //
    // 发多少由 `natural` 三个数决定（第 1 回合 0 / 拍卖 3 / 其余 1），
    // 而且**拍卖回合不叠加战斗的 1**——那是策划案规则 A，最容易写成 1+3。
    let xp_gained = round.map_or(0, |r| config.pilot.natural.for_round(r));
    // 走 `gain_natural_xp` 而不是 `add_xp`：它先按当前阵容刷新返还加成
    // （朱武在场 / 勤学天赋），再结算升级。少了这一步，"每波的自然经验"
    // 就不享受返还，而"花钱买的经验"享受——同一套规则两个价，
    // 玩家只会觉得返还是随机的。
    let xp = pilot.gain_natural_xp(round, roster, pool, config);
    let xp_refunded = xp.refunded;

    // ── 自动上货 ──
    //
    // 这里必须走**与手动刷新同一个** `reroll_offers`，包括同一个 `pity`：
    // 免费上货若绕开保底计数，就等于"白嫖一次不推进保底"，
    // 而保底的语义是"连续 N 波没出本命就必出"——被免费轮次冲掉之后，
    // 玩家永远等不到那一次。
    let pity_cfg = PityCfg {
        pantheon_misses: config.shop.pity.pantheon_misses,
        rank_drought_waves: config.shop.pity.rank_drought_waves,
    };
    // 教学货架：先挑，再抽。pin 是"覆盖第一格"的输入，不是抽的一部分
    // （理由见 `reroll_offers` 的文档：改 `count` 会让同一颗种子的整排货架变样）。
    let pin = tutor_card(
        config,
        shop,
        &roster.gods,
        &roster.book,
        pool,
        pilot.rank_cap(config),
    );
    reroll_offers(
        shop,
        pool,
        pilot.level(),
        pilot.rank_cap(config),
        pity_cfg,
        native_pantheon(roster),
        pin,
    );

    // 打一行货架。无头环境里没有眼睛，"这一回合换没换货"必须能被 diff 出来：
    // 否则验证 A1 的唯一手段就是截图，而截图看不出"和上一回合比变了没有"。
    println!(
        "货架：{}",
        shop.offers
            .iter()
            .map(|o| o
                .as_ref()
                .map_or_else(|| "—".to_string(), |c| format!("{}·{}阶", c.name, c.rank)))
            .collect::<Vec<_>>()
            .join(" / ")
    );

    RoundStart {
        stamina_before,
        gained,
        level_before,
        level_after: pilot.level(),
        xp_gained,
        xp_refunded,
        refilled: refill,
    }
}

/// 回合推进：离开结算 = 新回合开始，恢复体力。
///
/// # 为什么这里允许 `too_many_arguments`
///
/// 与 `ctx.rs` 那一节不矛盾：那一条针对的是"十六个参数里有十个是同一件事"。
/// 这里的八项分属四组，没有哪一组是可收的——`stamina` / `pilot` / `shop`
/// 要写、`pool` / `roster` / `data` 只读、`session` 是回合号、`toast` 是 UI。
/// 想用现成的 [`crate::ctx::Sources`] 也不行：那里 `pilot` 是 `Res`，
/// 而这里必须 `ResMut`（要发经验）。
#[allow(clippy::too_many_arguments)]
fn grant_stamina(
    mut stamina: ResMut<Stamina>,
    mut pilot: ResMut<Pilot>,
    mut shop: ResMut<Shop>,
    pool: Res<CardPool>,
    roster: Res<crate::board::Roster>,
    data: Res<GameData>,
    mut session: ResMut<crate::run::Session>,
    mut toast: ResMut<Toast>,
) {
    // 回合号 = **结算那一刻**记下的"刚推进到的回合"（见 `Session::round_no`）。
    //
    // # 这里曾经读的是 `BattleSession`，而它在实机上是空的
    //
    // 原实现读 `Option<Res<BattleSession>>` 的 `wave_no + 1`，注释写着
    // "读不到会话（无头夹具 / 战斗还没建）就按不结算经验处理"。
    // 但 `BattleSession` 由 `cleanup_battle` 在 `OnExit(Battle)` 移除，
    // 而这个系统跑在 `OnExit(Reward)`——**它永远读不到**。
    // 于是自然经验在实机上一分都没发过，棋手只能靠花体力升级；
    // 而症状是"等级比设计表慢"，看起来像数值问题。
    //
    // 单测发现不了它：`逐回合开张…` 直接调 `start_round`，绕过了这个系统；
    // 抓到它的是**实机日志**——那一行打出了"第 — 回合 · 自然经验 +0"。
    //
    // 换成 `Session::round_no` 之后也不能改读 `Run::wave_no()`：清完房、
    // 下一房还没装进来的那一帧它被 `min(len)` 钳住，过地图那一回合会少发。
    //
    // # 还要再挡一次"回头重打"
    //
    // 输一波会退回本房第一波。重打那一场本身不发（`RoundOpen::Retry`），
    // 但重打赢了之后会照常结算下一回合——于是"输 → 重打 → 再赢"能把
    // 同一回合的经验领两次。`claim_round` 只在**推进过上一次最远点**时放行。
    let round = session.round_no;
    let grant = session.claim_round();
    let open = grant.map_or(RoundOpen::Unknown, RoundOpen::Advance);
    let r = start_round(
        &mut stamina,
        &mut pilot,
        &mut shop,
        &pool.0,
        &roster,
        &data.config,
        open,
    );

    // 这一回合到底发了什么，写成**一行**。
    //
    // 原来只在升级时打印经验，于是"第 1 回合 0 / 拍卖 3 / 普通 1"这条规则
    // 在实机上根本读不出来——规则写对了也没人验得了，只能靠单测。
    // 体力与经验是同一个入口结算的，分成两行则"这回合发了几点经验"永远要心算。
    //
    // 三种"0 经验"必须能被区分开：重打（规则不许）、过地图那一帧（没有下一波）、
    // 以及回合号还没推进（刚开一局）。混成一个 +0，下一次排查就得重新推一遍。
    let kind = match (round, grant) {
        (Some(r), Some(_)) if data.config.pilot.natural.is_auction(r) => " · 拍卖回合",
        (Some(_), None) => " · 重打，经验不重复发",
        (None, _) => " · 没有下一波",
        _ => "",
    };
    // 返还单独成段，不并进 `自然经验 +N`：那 2 点不是这一回合的规则给的，
    // 是"升级本身又还了你一点"（朱武 / 勤学）。并进去之后，
    // 读日志的人看到拍卖回合 `+5` 会以为时点表写错了。
    let refund = if r.xp_refunded > 0 {
        format!(" · 升级返还 +{}", r.xp_refunded)
    } else {
        String::new()
    };
    println!(
        "新回合（第 {} 回合{kind}）：体力 {} → {} / {} · 自然经验 +{}{refund}",
        round.map_or_else(|| "—".to_string(), |r| r.to_string()),
        r.stamina_before,
        stamina.current,
        stamina.max,
        r.xp_gained
    );

    if r.level_after > r.level_before {
        toast.show(format!(
            "棋手升到 Lv{}：人口上限 {} 人",
            r.level_after,
            pilot.deploy_cap(&data.config)
        ));
        println!(
            "棋手：Lv{} → Lv{}（+{} 经验），人口上限 {}",
            r.level_before,
            r.level_after,
            r.xp_gained,
            pilot.deploy_cap(&data.config)
        );
    } else if r.gained > 0 {
        toast.show(format!("新回合：体力 +{}", r.gained));
    } else {
        toast.show("新回合：体力已满");
    }
}

/// 把已拿天赋的**非战斗**部分落到运行时上：刷新价、手牌格、每波香火。
///
/// # 为什么是一个"重算"系统，而不是"选的时候加一点"
///
/// 选天赋时加一次，听起来更省事，但它把**基数**藏进了当前值里：
/// 抽到「节用」把刷新价 1 → 0，再抽到第二条同类就会在 0 上继续减，
/// 而配置里的基数从未参与。洗点、改配置、重开一局之后，
/// 这些增量会一层层叠上去，且没有任何东西会报错。
///
/// 所以这里每次都从配置的基数重算（`base + Σ`）。代价是每次天赋变动
/// 都要重算一遍，收益是**只有一个真源**。
///
/// # 只扩不缩的那一处
///
/// 手牌格是唯一不能无条件重算的：缩小会丢牌。天赋里没有负的手牌修正，
/// 所以现在只走"扩"分支；若将来出现 −N 的手牌天赋，
/// 正确的做法是"缩到目标，但先确认空槽够用"，而不是直接 `truncate`。
fn sync_talent_effects(
    pilot: Res<Pilot>,
    data: Res<GameData>,
    mut stamina: ResMut<Stamina>,
    mut hand: ResMut<Hand>,
    mut session: ResMut<crate::run::Session>,
) {
    if !pilot.is_changed() {
        return;
    }
    let bonus = pilot.talent_bonus(&data.config);

    // ① 刷新价：基数来自 `economy.ron`，下限 0（免费刷新是合法状态，
    //    负数会让"刷新还倒赚体力"成为可能）。
    //
    // 全程走 i64 再**显式夹回** u32。原写法是 `i32::try_from(u32).unwrap_or(1)`
    // 配 `u32::try_from(i32).unwrap_or(0)`：两头都在"把越界变成一个看起来合法的值"——
    // 基数过大时刷新静默变成 1（等于白送），修正为负时静默变成 0。
    // 夹取之后越界只会落在边界上，不会跳到另一端，而且没有失败分支要猜。
    let base_reroll = i64::from(data.config.economy.stamina.reroll_cost);
    let reroll = (base_reroll + i64::from(bonus.reroll_delta)).clamp(0, i64::from(u32::MAX));
    // 已经夹在 `0..=u32::MAX` 内，这个 `as` 是精确的。
    stamina.reroll_cost = reroll as u32;

    // ② 手牌格：只扩不缩。空槽是 `None`，扩格不产生任何实体，
    //    卡面的重建由 `refresh_card_ui` 的签名变化驱动。
    let base_slots = i32::from(data.config.economy.stamina.hand_slots);
    let want = (base_slots + i32::from(bonus.hand_delta)).max(1);
    // `want >= 1` 且来自 i32（上界远小于 usize），转换精确。
    let want = want as usize;
    while hand.slots.len() < want {
        hand.slots.push(None);
    }

    // ③ 每波香火：写进 `Run` 而不是在结算后补一笔（见该字段的注释）。
    //    负数修正夹到 0：香火是累加量，"每波 −300" 没有意义。
    //    夹过之后非负，`as u32` 精确。
    session
        .run
        .set_faith_bonus_per_wave(bonus.faith_per_wave.max(0) as u32);
}

/// 花体力买棋手经验的**唯一规则入口**（`E` 键与按钮共用）。
///
/// 这是"公共投资 vs 私兵"在操作层的落点：按一次就少买一张牌。
/// 提示里必须同时给出**代价与收益**，否则玩家会把升级当成免费的；
/// 升级时还要点出天赋已解锁——那是这一笔钱真正买到的东西。
///
/// # 补齐制（`docs/29 §3`）
///
/// 一次点击付清**当前等级的全额缺口**，不是"买 2 点"。
/// 允许零存的话，升级会被拆成无感的碎片消费，而"这笔体力买战力还是
/// 买等级"是本作唯一的公共投资决策。补齐制下，"还差 1 点"和"还差 6 点"
/// 的体力成本差异是刚性的，自然经验白送的那几点才有真实的省体力价值。
fn try_buy_pilot_xp(
    stamina: &mut Stamina,
    pilot: &mut Pilot,
    roster: &crate::board::Roster,
    pool: &[Card],
    config: &Config,
    toast: &mut Toast,
) {
    if crate::pilot::talent_locked(pilot) {
        return;
    }
    if pilot.progress.is_max() {
        toast.show("棋手已满级（Lv6）");
        return;
    }
    let Some(cost) = pilot.energy_to_next(config) else {
        toast.show("棋手已满级（Lv6）");
        return;
    };
    // 缺口为 0 只会出现在"经验刚好够、还没结算"的那一帧；这不是可购买的状态。
    if cost == 0 {
        toast.show("经验已满，等待结算");
        return;
    }
    if stamina.current < cost {
        // 说清差多少，而不是只说"不够"：补齐制下玩家需要知道攒到哪一步。
        toast.warn(format!(
            "体力不足：升 Lv{}→{} 要 {cost} 点，还差 {}",
            pilot.level(),
            pilot.level() + 1,
            cost - stamina.current
        ));
        return;
    }
    stamina.current -= cost;
    let gap = pilot.to_next(config).unwrap_or(0);
    // 走 `gain_xp`：先按当前阵容刷新返还加成。上阵朱武之后这一手会多还 2 点，
    // 而那 2 点可能直接推动下一级——所以用 `gain_xp` 的返回值，不要自己再加。
    let gain = pilot.gain_xp(gap, roster, pool, config);
    match gain.last_level() {
        Some(level) => {
            let talent = if pilot.has_pending_talent() {
                " · 天赋三选一已解锁"
            } else {
                ""
            };
            let refund = if gain.refunded > 0 {
                format!(" · 升级返还 +{}", gain.refunded)
            } else {
                String::new()
            };
            toast.show(format!(
                "棋手 Lv{level}（-{cost} 体力）：人口上限 {} 人{talent}{refund}",
                pilot.deploy_cap(config)
            ));
            println!(
                "棋手升至 Lv{}：-{cost} 体力 / +{gap} 经验{refund} · 人口 {} / 商店 {} 阶{talent}",
                level,
                pilot.deploy_cap(config),
                pilot.rank_cap(config)
            );
        }
        None => {
            // 补齐制下"付了钱没升级"只可能是满级竞态；照实报，不吞掉这笔钱。
            stamina.current += cost;
            toast.warn(format!("升级未结算，{cost} 体力已退回"));
        }
    }
}

/// `E` 键入口。按钮走同一个 [`try_buy_pilot_xp`]，不许两套价格。
///
/// # 为什么允许 `too_many_arguments`
///
/// 与 `grant_stamina` 同一条：这八项分属四组（按键 / 状态 / 两份可写资源 /
/// 三份只读数据 / toast），没有哪一组是可收的。`roster` 与 `pool` 是这一轮
/// 新加的——买经验要按当前阵容算升级返还，拿不到阵容就只能发旧价。
#[allow(clippy::too_many_arguments)]
fn buy_pilot_xp(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    mut stamina: ResMut<Stamina>,
    mut pilot: ResMut<Pilot>,
    roster: Res<crate::board::Roster>,
    pool: Res<CardPool>,
    data: Res<GameData>,
    mut toast: ResMut<Toast>,
) {
    if *state.get() != AppState::Ready || !keys.just_pressed(KeyCode::KeyE) {
        return;
    }
    try_buy_pilot_xp(
        &mut stamina,
        &mut pilot,
        &roster,
        &pool.0,
        &data.config,
        &mut toast,
    );
}

/// 点「升级棋手」按钮。与 `E` 同一判据、同一扣费、同一天赋解锁。
///
/// 参数多一个 `roster` / `pool`，理由同 [`buy_pilot_xp`]：返还量按阵容算。
#[allow(clippy::too_many_arguments)]
fn click_pilot_upgrade(
    _: On<PointerClick>,
    state: Res<State<AppState>>,
    mut stamina: ResMut<Stamina>,
    mut pilot: ResMut<Pilot>,
    roster: Res<crate::board::Roster>,
    pool: Res<CardPool>,
    data: Res<GameData>,
    mut toast: ResMut<Toast>,
) {
    if *state.get() != AppState::Ready {
        return;
    }
    try_buy_pilot_xp(
        &mut stamina,
        &mut pilot,
        &roster,
        &pool.0,
        &data.config,
        &mut toast,
    );
}

/// 点「棋手天赋」：打开时按当前 `Pilot` 重建正文，再点一次收起。
fn click_pilot_book(
    _: On<PointerClick>,
    mut commands: Commands,
    mut root: Query<&mut Node, With<PilotBookRoot>>,
    body: Query<Entity, With<PilotBookBody>>,
    pilot: Res<Pilot>,
    data: Res<GameData>,
    mut shop: ResMut<Shop>,
) {
    let Ok(node) = root.single_mut() else {
        return;
    };
    if node.display == Display::None {
        // 与商店互斥：两块面板抢的是同一片屏幕中央。
        shop.open = false;
        open_talent_book(&mut commands, &mut root, &body, &pilot, &data.config);
    } else {
        close_talent_book(&mut root, "再次点击按钮");
    }
}

/// `T` 键与按钮同一条路径：开/关的是同一个面板，不做第二份状态。
///
/// # 为什么这里允许 `too_many_arguments`
///
/// 八个形参里没有一个是可省的：键盘与状态是闸门，命令与两个查询是面板本身，
/// `Pilot` 与 `config` 是正文的数据源，`Shop` 是"与商店互斥"那一条规则。
/// 收进 `SystemParam` 只是把同样八行挪到别处，再添一层要单独维护的样板——
/// 而真正需要共享的那部分（开 / 关）已经在 `open_talent_book` /
/// `close_talent_book` 里了。
#[allow(clippy::too_many_arguments)]
fn pilot_book_hotkey(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<AppState>>,
    mut commands: Commands,
    mut root: Query<&mut Node, With<PilotBookRoot>>,
    body: Query<Entity, With<PilotBookBody>>,
    pilot: Res<Pilot>,
    data: Res<GameData>,
    mut shop: ResMut<Shop>,
) {
    if *state.get() != AppState::Ready || !keys.just_pressed(KeyCode::KeyT) {
        return;
    }
    let Ok(node) = root.single_mut() else {
        return;
    };
    if node.display == Display::None {
        shop.open = false;
        open_talent_book(&mut commands, &mut root, &body, &pilot, &data.config);
    } else {
        close_talent_book(&mut root, "再按一次 T");
    }
}

/// 面板开着时，棋手一变（买经验 / 选天赋）就重画。
///
/// 不重画的症状很具体：面板上写着 `Lv2 · 0/6`，玩家在它背后按了 `E`，
/// 等级涨了、天赋解锁了，而眼前这张表还是旧的——他会以为升级没生效。
fn refresh_pilot_book(
    pilot: Res<Pilot>,
    data: Res<GameData>,
    mut commands: Commands,
    root: Query<&Node, With<PilotBookRoot>>,
    body: Query<Entity, With<PilotBookBody>>,
) {
    if !pilot.is_changed() {
        return;
    }
    let Ok(node) = root.single() else { return };
    if node.display == Display::None {
        return;
    }
    if let Ok(body) = body.single() {
        fill_talent_book(&mut commands, body, &pilot, &data.config);
    }
}

/// `TOG_TALENT_BOOK`：进整备页时把面板摆出来，只为截图。
///
/// 只做一次（`Local<bool>`），否则玩家关掉之后每一帧又会被重新打开。
///
/// 走的是玩家那条 `open_talent_book`，不是直接改 `Display`：调试开关若能
/// 造出玩家到不了的状态（商店与天赋册同时开着），那它拍到的"证据"
/// 就不是这个游戏的样子——而需求④修的正是那个状态。
fn debug_open_talent_book(
    mut commands: Commands,
    mut root: Query<&mut Node, With<PilotBookRoot>>,
    body: Query<Entity, With<PilotBookBody>>,
    pilot: Res<Pilot>,
    data: Res<GameData>,
    mut shop: ResMut<Shop>,
    mut done: Local<bool>,
) {
    if *done || !crate::flags::get().talent_book {
        return;
    }
    if root.single().is_err() {
        return;
    }
    // 与按钮 / `T` 键同一条规则：开天赋册就收起商店。
    shop.open = false;
    open_talent_book(&mut commands, &mut root, &body, &pilot, &data.config);
    *done = true;
}

/// 把「已解锁的天赋」与「还没解锁的路径」写进面板。
///
/// 全部从 `Pilot` 与 `pilot.ron` 现算：面板不缓存任何等级/档位，
/// 否则买经验之后就会出现"面板与结算各说一个数"的第二次真源。
fn fill_talent_book(commands: &mut Commands, body: Entity, pilot: &Pilot, config: &Config) {
    commands.entity(body).despawn_related::<Children>();
    let lines = talent_book_lines(pilot, config);
    commands.entity(body).with_children(|p| {
        for line in lines {
            let color = if line.hot { INK_HOT } else { line.color };
            p.spawn((
                Text::new(line.text),
                text_style(line.size, color),
                Pickable::IGNORE,
            ));
        }
    });
}

/// 天赋面板的一行。`hot` 是"这一行是标题/当前可做的事"，颜色由它决定。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TalentBookLine {
    pub text: String,
    pub size: f32,
    pub hot: bool,
    /// 非标题行的颜色（`hot` 为真时被覆盖）。
    pub color: Color,
}

/// 天赋面板的**全部文案**，纯函数。
///
/// 抽出来不是为了复用，是为了可测：面板一旦只能靠截图验证，
/// "已解锁 1 个"与"还差 2 级"这类数字错了也没人会发现。
pub(crate) fn talent_book_lines(pilot: &Pilot, config: &Config) -> Vec<TalentBookLine> {
    let mut out = Vec::new();
    let mut push = |text: String, size: f32, hot: bool, color: Color| {
        out.push(TalentBookLine {
            text,
            size,
            hot,
            color,
        });
    };

    let level = pilot.level();
    let xp = pilot.progress.xp();
    let name = pilot.name(config);
    let progress = match pilot.to_next(config) {
        Some(left) => format!("Lv{level} · 经验 {xp} · 还差 {left} 升 Lv{}", level + 1),
        None => format!("Lv{level} · 已满级"),
    };
    push(format!("{name} · {progress}"), 12.0, false, INK_DIM);

    // ── 已解锁 ──
    push(
        format!("已解锁天赋（{}）", pilot.taken.len()),
        13.0,
        true,
        INK_HOT,
    );
    if pilot.taken.is_empty() {
        push(
            "尚未获得。升到 Lv2 会解锁第一次三选一。".to_string(),
            12.0,
            false,
            INK_DIM,
        );
    }
    for id in &pilot.taken {
        let Some(t) = config.pilot.talents.items.iter().find(|t| &t.id == id) else {
            // 配置里查不到：如实说，不假装它还在。
            push(format!("· {id}（配置里已不存在）"), 12.0, false, INK_DIM);
            continue;
        };
        let pending = if t.status == tog_config::pilot::TalentStatus::Live {
            ""
        } else {
            "（未实装）"
        };
        push(
            format!("· {} · {}{pending}", t.name, t.desc),
            12.0,
            false,
            INK,
        );
    }

    // ── 待解锁路径 ──
    push("解锁路径".to_string(), 13.0, true, INK_HOT);
    for lv in 1..=tog_core::pilot::MAX_LEVEL {
        let cfg = config.pilot.level(lv);
        let Some(tier) = cfg.talent_tier else {
            continue;
        };
        let (state, color) = if level >= lv {
            ("已解锁".to_string(), INK)
        } else {
            (format!("还差 {} 级", lv - level), INK_DIM)
        };
        push(
            format!(
                "· Lv{lv} {}档 · 三选一 · 人口 {} · {state}",
                tier.name(),
                cfg.deploy_cap
            ),
            12.0,
            false,
            color,
        );
    }

    if let Some(offer) = pilot.pending_talent() {
        push(
            format!(
                "待选：Lv{} {}档 {} 张 · 按 1/2/3 选",
                offer.level,
                offer.tier.name(),
                offer.ids.len()
            ),
            12.0,
            true,
            INK_HOT,
        );
    }
    out
}

/// 阵容容量跟着棋手等级与人口修正走。
///
/// # 为什么现在允许缩小
///
/// 原来只放大（`if cap > roster.capacity`），理由是"不能因为等级算错了把单位踢下去"。
/// 那个担心是对的，但结论错了：容量既然可以被天赋/铭文**减**（祭司 `DeployCap(-1)`），
/// 只放大等于让所有负修正失效——而失效是静默的，玩家只会觉得"这个棋手的代价好像不存在"。
///
/// 正确的做法是**缩上限不踢人**：
/// - 已经在场的单位不动（不会凭空少一个人）
/// - 场上人数 > 容量时，`has_room()` 自然为假，禁止继续上阵
/// - 玩家自己撤到不超编为止，界面上的 `n/cap` 会把这件事说清楚
fn sync_roster_capacity(
    mut roster: ResMut<crate::board::Roster>,
    pilot: Res<Pilot>,
    data: Res<GameData>,
) {
    let cap = usize::from(pilot.deploy_cap(&data.config));
    if cap == roster.capacity {
        return;
    }
    let before = roster.capacity;
    roster.set_capacity(cap);
    if cap > before {
        println!("人口上限提升到 {cap}（棋手 Lv{}）", pilot.level());
    } else {
        let why: Vec<String> = pilot
            .capacity_mods
            .iter()
            .map(|m| format!("{} {:+}", m.source, m.delta))
            .collect();
        println!(
            "人口上限降到 {cap}（棋手 Lv{}，{}）：场上 {} 尊，撤到 {cap} 以内前无法再上阵",
            pilot.level(),
            if why.is_empty() {
                "等级表".to_string()
            } else {
                why.join("、")
            },
            roster.gods.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(cost: u32) -> Card {
        Card {
            name: "试".to_string(),
            pantheon_id: "Metal".to_string(),
            pantheon: "儒".to_string(),
            pantheon_full: "礼乐·儒门".to_string(),
            role: "核心".to_string(),
            proto: ProtoKeyCfg::Mage,
            proto_label: "法师 · 法术".to_string(),
            tag: "礼序".to_string(),
            note: "位次加成源".to_string(),
            resonance: "礼法自然".to_string(),
            color: Color::srgb(0.78, 0.26, 0.22),
            art: tog_core::Art::Cleave,
            // 与下面的 `test_table` 对齐：夹具表只给 1 阶 100%，
            // 卡也就必须是 1 阶，否则"抽不出任何牌"——那测的是空池，不是刷新。
            rank: 1,
            cost,
            is_neutral: false,
            // 与上面 `role: "核心"` 一致。两个字段分开写是夹具的代价，
            // 但真实构造点（`CardPool::from_config`）用的是同一个 `god.role`。
            is_core: true,
            // 夹具卡没有经验被动。测"朱武在场返还"时单独构造，不靠改这一行。
            xp_on_level_up: 0,
        }
    }

    /// 测试用的概率表：与 `config/shop.ron` 同形，但刻意写小一点——
    /// 夹具要能一眼看出"这一格该出什么"，用真实表会把断言变成抄写。
    fn test_table() -> ShopTable {
        let rank = [
            [100, 0, 0, 0, 0, 0],
            [100, 0, 0, 0, 0, 0],
            [100, 0, 0, 0, 0, 0],
            [100, 0, 0, 0, 0, 0],
            [100, 0, 0, 0, 0, 0],
            [100, 0, 0, 0, 0, 0],
        ];
        let mut cat = [[0u32; 4]; 6];
        for row in &mut cat {
            row[CardKind::Hero.index()] = 100;
        }
        ShopTable::new(&rank, &cat).expect("夹具表应合法")
    }

    fn ctx() -> RerollCtx<'static> {
        RerollCtx {
            level: 1,
            top_rank: 1,
            pity: PityCfg {
                pantheon_misses: 4,
                rank_drought_waves: 6,
            },
            native: None,
            // 掷骰类测试要的是"纯随机货架"。教学货架由 `tutor_card` 单独测，
            // 混进这里会让"连续两回合不一样"这类断言依赖场上有没有人。
            pin: None,
        }
    }

    fn shop_with(cost: u32) -> Shop {
        Shop {
            open: true,
            offers: vec![Some(card(cost)), None, None],
            turn: 0,
            reroll_count: 0,
            refills: 0,
            pending_refill: Vec::new(),
            held: std::collections::HashMap::new(),
            hold_cap: 3,
            table: test_table(),
            pity: PityStreak::default(),
            offer_count: 3,
            run_seed: 0x1234_5678,
        }
    }

    /// 货架的名字快照。
    ///
    /// `Card` 没有 `PartialEq`（它带 `Color` 与一堆展示字段），而这里要比的
    /// 只是"换没换货"——比名字就够了，也让失败信息直接可读。
    fn names(offers: &[Option<Card>]) -> Vec<String> {
        offers
            .iter()
            .map(|o| o.as_ref().map_or_else(String::new, |c| c.name.clone()))
            .collect()
    }

    /// `slots` 格、前 `filled` 格有卡。
    fn hand(slots: usize, filled: usize) -> Hand {
        let mut s = vec![None; slots];
        for slot in s.iter_mut().take(filled) {
            *slot = Some(HandCard::Hero(card(9)));
        }
        Hand { slots: s }
    }

    fn stamina(current: u32) -> Stamina {
        Stamina {
            current,
            max: 12,
            per_turn: 3,
            reroll_cost: 1,
        }
    }

    #[test]
    fn buy_moves_card_and_spends_stamina() {
        let mut shop = shop_with(3);
        let mut hand = hand(3, 0);
        let mut st = stamina(8);
        let mut toast = Toast::default();

        buy(&mut shop, &mut hand, &mut st, &mut toast, 0);

        assert_eq!(st.current, 5, "应扣 3 点体力");
        assert!(hand.slots[0].is_some(), "卡应进第一格");
        assert!(shop.offers[0].is_none(), "货架该位置应清空");
    }

    /// 按钮与 `E` 走的是同一条买经验规则：补齐制扣体力、升级、弹出天赋三选一。
    ///
    /// 这条钉住的是**补齐制**：一次点击的价格 = 本级缺口，不是固定档。
    /// 钉法用"两次点击"而不是"扣了多少钱"——第一次点击必然升到 Lv2
    /// （缺口 7 全额付清），第二次点击的价格是 Lv2→3 的缺口 13，
    /// 于是两次之后体力恰好少了 7+13。若哪天有人把它改回"2 体力买 2 经验"，
    /// 这条会立刻红，而不是等到玩家发现"按钮写 13、扣了 2"。
    #[test]
    fn 买经验按补齐制一次付清本级缺口() {
        use crate::pilot::Pilot;
        use tog_config::pilot::PilotId;

        let data = GameData::load().expect("测试要能读到 config 目录");
        let mut p = Pilot::for_pilot(&data.config, PilotId::Traveler);
        let mut st = stamina(40);
        let mut toast = Toast::default();
        let rate = data.config.economy.stamina.xp_per_energy;

        // ① 第一次：Lv1→2 缺口 7，付 7×汇率，恰好升一级。
        let first = p.energy_to_next(&data.config).expect("Lv1 应可升级");
        assert_eq!(first, 7 * rate, "Lv1→2 的缺口是 7 经验");
        try_buy_pilot_xp(
            &mut st,
            &mut p,
            &crate::board::Roster::empty(3),
            &[],
            &data.config,
            &mut toast,
        );
        assert_eq!(p.level(), 2, "付清缺口必须升级");
        assert_eq!(st.current, 40 - first, "扣的必须是缺口，不是固定档");
        assert!(p.has_pending_talent(), "升级必须弹出天赋三选一");

        // ② 选掉天赋再买第二次：Lv2→3 缺口 13。
        let _ = p.pick_talent(0, &data.config);
        let second = p.energy_to_next(&data.config).expect("Lv2 应可升级");
        assert_eq!(second, 13 * rate, "Lv2→3 的缺口是 13 经验");
        try_buy_pilot_xp(
            &mut st,
            &mut p,
            &crate::board::Roster::empty(3),
            &[],
            &data.config,
            &mut toast,
        );
        assert_eq!(p.level(), 3);
        assert_eq!(st.current, 40 - first - second);
    }

    /// 体力不足时**一分不扣**，而且提示里要写出还差多少。
    ///
    /// 补齐制把"差一点"变成一件很贵的事：缺口 13 而手上 12，点一下
    /// 什么都不会发生。若不提示差额，玩家会以为按钮坏了——
    /// 这是补齐制唯一的体感代价，必须由文案补上。
    #[test]
    fn 体力不足时不扣钱且提示差额() {
        use crate::pilot::Pilot;
        use tog_config::pilot::PilotId;

        let data = GameData::load().expect("测试要能读到 config 目录");
        let mut p = Pilot::for_pilot(&data.config, PilotId::Traveler);
        let mut toast = Toast::default();
        let cost = p.energy_to_next(&data.config).expect("Lv1 应可升级");
        let mut st = stamina(cost - 1);

        try_buy_pilot_xp(
            &mut st,
            &mut p,
            &crate::board::Roster::empty(3),
            &[],
            &data.config,
            &mut toast,
        );
        assert_eq!(st.current, cost - 1, "不够就必须一分不扣");
        assert_eq!(p.level(), 1, "不够就不该升级");
        assert!(
            toast.text.contains("还差 1"),
            "提示要说清差多少，实际是「{}」",
            toast.text
        );
    }

    /// 天赋面板要同时回答两件事：我已经拿到什么、下一条在哪一级。
    #[test]
    fn 天赋面板列出已解锁与还差几级() {
        use crate::pilot::Pilot;
        use tog_config::pilot::PilotId;

        let data = GameData::load().expect("测试要能读到 config 目录");
        let mut p = Pilot::for_pilot(&data.config, PilotId::Traveler);

        // 一条都没拿：先说清楚"怎么才能拿到"。
        let empty = talent_book_lines(&p, &data.config);
        assert!(
            empty.iter().any(|l| l.text.contains("尚未获得")),
            "空账必须给出下一步，而不是一片空白"
        );

        p.add_xp(data.config.pilot.level(1).xp_to_next, &data.config);
        let picked = p.pick_talent(0, &data.config).expect("应能选中一张");
        let name = picked.0.name.clone();
        let lines = talent_book_lines(&p, &data.config);
        let text: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert!(
            text.iter().any(|t| t.contains("已解锁天赋（1）")),
            "拿了一张就该写 1"
        );
        assert!(
            text.iter()
                .any(|t| t.contains(&name) && t.contains(&picked.0.desc)),
            "已解锁列表要带效果说明"
        );
        assert!(
            text.iter()
                .any(|t| t.contains("Lv2") && t.contains("已解锁")),
            "Lv2 的档位应标已解锁"
        );
        assert!(
            text.iter().any(|t| t.contains("还差")),
            "未到的等级应写清差几级，而不是只画一个灰点"
        );
    }

    /// 货架高光只认"名字已经在场上"，不认手里有没有同名。
    #[test]
    fn 货架高光认已上阵的同名英雄() {
        use crate::board::{GodEntry, PantheonView, Roster};

        let god = |name: &str| GodEntry {
            id: 1,
            name: name.to_string(),
            pantheon: PantheonView {
                id: "Metal".to_string(),
                name: "金".to_string(),
                color: Color::WHITE,
                is_neutral: false,
            },
            proto: ProtoKeyCfg::Warrior,
            level: 1,
            merges: 0,
            awake: false,
            rank: 1,
            art: tog_core::Art::Cleave,
            row: 0,
            col: 3,
            is_core: false,
        };
        let mut roster = Roster::empty(3);
        assert!(roster.deploy(god("关胜")).is_some());
        let mut same = card(3);
        same.name = "关胜".to_string();
        let mut other = card(3);
        other.name = "朱仝".to_string();
        assert!(offer_is_deployed(&same, &roster));
        assert!(!offer_is_deployed(&other, &roster));
        // 手里有同名但没上场时不高光：高光问的是"买来能不能合成"。
        let empty = Roster::empty(3);
        assert!(!offer_is_deployed(&same, &empty));
    }

    /// 新牌排在最右已有牌之后，不去填左边打出去留下的洞。
    #[test]
    fn 新牌追加到手牌最右侧() {
        let mut h = hand(4, 0);
        h.slots[0] = Some(HandCard::Hero(card(9)));
        h.slots[2] = Some(HandCard::Hero(card(10)));
        assert!(h.push(HandCard::Hero(card(11))));
        assert!(h.slots[3].is_some(), "应落在第 3 格，不是空的第 1 格");
        assert!(
            h.slots[1].is_none(),
            "旧空位保持空，画面仍是左到右连续的一排"
        );

        // 右边顶到上限时才回退填洞，此时画面依然连贯。
        let mut full_right = hand(3, 0);
        full_right.slots[0] = Some(HandCard::Hero(card(9)));
        full_right.slots[2] = Some(HandCard::Hero(card(10)));
        assert!(full_right.push(HandCard::Hero(card(11))));
        assert!(full_right.slots[1].is_some());
    }

    #[test]
    fn buy_refuses_when_hand_full() {
        let mut shop = shop_with(3);
        let mut hand = hand(3, 3);
        let mut st = stamina(12);

        buy(&mut shop, &mut hand, &mut st, &mut Toast::default(), 0);

        assert_eq!(st.current, 12, "手牌满时不该扣体力");
        assert!(shop.offers[0].is_some(), "手牌满时货架不该清空");
    }

    #[test]
    fn buy_refuses_when_stamina_short() {
        let mut shop = shop_with(3);
        let mut hand = hand(3, 0);
        let mut st = stamina(2);

        buy(&mut shop, &mut hand, &mut st, &mut Toast::default(), 0);

        assert_eq!(st.current, 2, "体力不足时不该扣");
        assert!(hand.slots[0].is_none(), "体力不足时不该进手牌");
    }

    // ── 补货：买走一格补一格（[`refill_slot`] / [`refill_pending`]）──
    //
    // 规则原文在 `economy.ron` 的 `shop.reroll`：买牌后自动刷新**被买走的那一格**，
    // 不额外收费；整排刷新才花 1 点体力。这两条混成一条会写出两种都错的东西。

    fn wide_pool(n: usize) -> Vec<Card> {
        (0..n)
            .map(|i| {
                let mut c = card(3);
                c.name = format!("神{i}");
                c
            })
            .collect()
    }

    /// 补货用的抽货输入：分布照抄上货，但不借保底。
    fn refill_ctx(pool: &[Card]) -> DrawCtx<'_> {
        DrawCtx {
            pool,
            level: 1,
            top_rank: 2,
            native: None,
            count: 0,
            salt: 0,
            pity: None,
        }
    }

    /// 买走一格 → 那一格补一张新牌，**且只扣买牌的钱**。
    #[test]
    fn 买走一格之后补一张新牌() {
        let mut shop = shop_with(3);
        let mut hand = hand(3, 0);
        let mut st = stamina(8);
        buy(&mut shop, &mut hand, &mut st, &mut Toast::default(), 0);

        assert_eq!(st.current, 5, "只该扣买牌的 3 点");
        assert!(shop.offers[0].is_none(), "成交那一刻这一格是空的");
        assert_eq!(shop.pending_refill, vec![0], "买走的格子进补货队列");

        let pool = wide_pool(12);
        refill_pending(&mut shop, &refill_ctx(&pool));

        assert!(shop.offers[0].is_some(), "补货必须把那一格填回来");
        assert_eq!(shop.refills, 1, "补过一次");
        assert!(shop.pending_refill.is_empty(), "补完就该清队列");
        assert_eq!(st.current, 5, "补货不收费");
    }

    /// 补货的盐不能是 0。0 被整排上货占着，用了就是同一串散列——
    /// 第一次补货会把玩家刚买走的那张原样补回来（实测买走侯健、补回侯健）。
    #[test]
    fn 补货的盐从1起() {
        let shop = shop_with(3);
        assert_eq!(shop.refills, 0, "refills 的初值是 0");

        let salt = refill_salt(&shop);
        assert_eq!(salt, 1, "上货占了 0，第一次补货必须从 1 起");

        // 盐不同，散列就必须不同；相同则等于这一项没加。
        assert_ne!(
            shop_seed(7, 1, 0, 0),
            shop_seed(7, 1, 0, salt),
            "补货的种子不能与上货的种子撞上"
        );
    }

    /// 手牌满时成交不了，也就不该有"待补货"。
    #[test]
    fn 手牌满时不进补货队列() {
        let mut shop = shop_with(3);
        let mut hand = hand(3, 3);
        buy(
            &mut shop,
            &mut hand,
            &mut stamina(8),
            &mut Toast::default(),
            0,
        );
        assert!(shop.pending_refill.is_empty());
    }

    /// 补货不是一次「上货」，不能推进保底。
    ///
    /// 一回合最多补三格。让补货也吃保底，一次保底会在这个回合里被兑现三次，
    /// 每张都是顶阶——那不是保底，是送。
    #[test]
    fn 补货不推进保底计数() {
        let mut shop = shop_with(3);
        shop.pity.note_rank(false, 99);
        shop.pity.note_pantheon(false, 99);
        let before = (shop.pity.rank_drought_waves, shop.pity.pantheon_misses);
        assert_ne!(before, (0, 0), "先攒出非零计数，否则这条测不出东西");

        shop.pending_refill.push(0);
        let pool = wide_pool(12);
        refill_pending(&mut shop, &refill_ctx(&pool));

        assert_eq!(
            (shop.pity.rank_drought_waves, shop.pity.pantheon_misses),
            before,
            "补货不该推进保底"
        );
    }

    /// 整排上货会清掉待补货的格子——旧下标已经指不到原来那一格了。
    #[test]
    fn 整排上货会丢掉待补的格子() {
        let mut shop = shop_with(3);
        shop.pending_refill.push(2);
        let pool = wide_pool(12);
        reroll_offers(
            &mut shop,
            &pool,
            1,
            2,
            PityCfg {
                pantheon_misses: 0,
                rank_drought_waves: 0,
            },
            None,
            None,
        );
        assert!(
            shop.pending_refill.is_empty(),
            "整排换过之后补货会覆盖刚上货的某一格"
        );
    }

    /// 阶位是门：Lv1 只该出 1–2 阶的牌。
    ///
    /// 这条测的是"等级有没有真的影响商店"。老实现是均匀抽 3 张，
    /// 抽到奥丁（6 阶）与海姆达尔（1 阶）概率相同——等级只在人口上限上有一点回报。
    #[test]
    fn 阶位门控按棋手等级生效() {
        // 池子里放 6 阶与 1 阶各一半，Lv1 只能看到 1 阶。
        let mut pool: Vec<Card> = (0..8)
            .map(|i| {
                let mut c = card(3);
                c.name = format!("神{i}");
                c.rank = if i % 2 == 0 { 1 } else { 6 };
                c
            })
            .collect();
        // 夹具表把 1 阶写死 100%，所以 Lv1 的每一格都必须是 1 阶。
        let mut shop = shop_with(3);
        let mut st = stamina(20);
        let mut seen6 = 0;
        for _ in 0..40 {
            reroll(&mut shop, &pool, &mut st, &mut Toast::default(), &ctx());
            for o in shop.offers.iter().flatten() {
                if o.rank == 6 {
                    seen6 += 1;
                }
            }
        }
        assert_eq!(seen6, 0, "Lv1 不该刷出 6 阶牌");

        // 换一张"1 阶也出"的表：Lv6 的行给 6 阶 100%，此时 6 阶该出现。
        let table = {
            let mut rank = [[0u32; 6]; 6];
            for row in &mut rank {
                row[5] = 100;
            }
            let mut cat = [[0u32; 4]; 6];
            for row in &mut cat {
                row[CardKind::Hero.index()] = 100;
            }
            ShopTable::new(&rank, &cat).expect("表应合法")
        };
        shop.table = table;
        // 上一段已经花掉 20 点体力，这里补满，否则 40 次刷新全是"体力不足"，
        // 断言会以"抽不到 6 阶"的形式失败——而真正的原因是没刷新。
        st.current = 100;
        let mut seen6 = 0;
        for _ in 0..40 {
            reroll(&mut shop, &pool, &mut st, &mut Toast::default(), &ctx());
            for o in shop.offers.iter().flatten() {
                if o.rank == 6 {
                    seen6 += 1;
                }
            }
        }
        assert!(seen6 > 0, "6 阶行给满之后仍抽不到，说明阶位根本没接");
        pool.clear();
    }

    /// 持有满 3 张的那尊神不再出现在货架上。
    #[test]
    fn 持有上限会过滤掉已满的神() {
        let mut pool: Vec<Card> = (0..10)
            .map(|i| {
                let mut c = card(3);
                c.name = format!("神{i}");
                c
            })
            .collect();
        let mut shop = shop_with(3);
        let mut st = stamina(60);
        // 只留第一位可出：其余全部计满。
        for (i, c) in pool.iter().enumerate() {
            if i > 0 {
                shop.held.insert(c.name.clone(), shop.hold_cap);
            }
        }
        for _ in 0..30 {
            reroll(&mut shop, &pool, &mut st, &mut Toast::default(), &ctx());
            for o in shop.offers.iter().flatten() {
                assert_eq!(o.name, "神0", "已满的神不该再出现：{}", o.name);
            }
        }
        // 把最后一位也计满 → 一格都抽不出，说明过滤真的在起作用。
        shop.held.insert("神0".to_string(), shop.hold_cap);
        reroll(&mut shop, &pool, &mut st, &mut Toast::default(), &ctx());
        assert!(
            shop.offers.iter().all(Option::is_none),
            "全员持满时应抽不出牌，而不是无视上限照出"
        );
        pool.clear();
    }

    /// 同种子同结果、不同回合不同结果——种子的三个分量各管一件事。
    #[test]
    fn 种子三项缺一不可() {
        let a = shop_seed(42, 7, 0, 0);
        let b = shop_seed(42, 7, 0, 0);
        assert_eq!(a, b, "同输入必须同结果（录像要能复现）");
        assert_ne!(a, shop_seed(42, 8, 0, 0), "回合变了，种子必须变");
        assert_ne!(a, shop_seed(42, 7, 1, 0), "同回合连刷，种子必须变");
        assert_ne!(
            a,
            shop_seed(42, 7, 0, 1),
            "同一回合的第二次补货，种子必须变"
        );
        assert_ne!(a, shop_seed(43, 7, 0, 0), "换局，种子必须变");
    }

    #[test]
    fn reroll_charges_and_refills() {
        let pool: Vec<Card> = (1..=6).map(card).collect();
        let mut shop = shop_with(3);
        let mut st = stamina(5);

        reroll(&mut shop, &pool, &mut st, &mut Toast::default(), &ctx());

        assert_eq!(st.current, 4, "刷新应扣 1 点");
        assert_eq!(shop.offers.len(), 3, "货架应补满");
        assert!(shop.offers.iter().all(Option::is_some), "三格都该有卡");
    }

    #[test]
    fn reroll_refuses_when_stamina_short() {
        let pool: Vec<Card> = (1..=6).map(card).collect();
        let mut shop = shop_with(3);
        let mut st = stamina(0);
        let before: Vec<Option<Card>> = shop.offers.clone();

        reroll(&mut shop, &pool, &mut st, &mut Toast::default(), &ctx());

        assert_eq!(st.current, 0, "体力不足时不该扣");
        assert_eq!(shop.offers.len(), before.len());
    }

    /// 六张以内不重叠：间距就是卡宽 + 间距本身。
    #[test]
    fn 手牌六张以内不折叠() {
        for n in 1..=6 {
            assert!(
                (hand_step(n, HAND_CARD_W) - (HAND_CARD_W + HAND_GAP)).abs() < 1e-3,
                "{n} 张时不该折叠"
            );
        }
    }

    /// 超宽之后按公式压缩：既不溢出上限，也不缩成一堆。
    #[test]
    fn 手牌超宽时折叠且不溢出() {
        let n = 8usize;
        let step = hand_step(n, HAND_CARD_W);
        assert!(step < HAND_CARD_W, "八张必须开始重叠");
        let span = (n - 1) as f32 * step + HAND_CARD_W;
        assert!(
            span <= HAND_MAX_SPAN + 1e-3,
            "折叠后总宽 {span} 不该超过上限"
        );
        assert!(
            span + HAND_CARD_W + HAND_GAP > HAND_MAX_SPAN,
            "折叠后应尽量铺满，别缩成一堆"
        );
    }

    #[test]
    fn affordable_picks_the_first_buyable() {
        let mut shop = shop_with(5);
        shop.offers[1] = Some(card(2));
        assert_eq!(shop.affordable(3), Some(1), "5 买不起，应选中第 2 张");
        assert_eq!(shop.affordable(5), Some(0), "够钱时先买第一张");
        assert_eq!(shop.affordable(1), None, "都买不起时返回 None");
    }

    /// 逐回合开张：第 1 回合 0、拍卖回合 3、其余 1，且**只发一次**。
    ///
    /// 这条钉的是**接线**而不是规则。`config_contract` 已经钉住
    /// `natural.for_round` 返回什么，但"返回的那个数有没有真的加到棋手身上"
    /// 是另一段代码（`start_round` → `add_natural_xp`）。那一段写错的样子有三种：
    /// 忘加、加两遍、把拍卖回合算成 1+3=4——三种都不报错，
    /// 只有玩家那边的等级表会慢慢偏，而偏差会被归因成"数值没调好"。
    ///
    /// 走真接口而不是直接调 `add_natural_xp`：这个测试存在的理由，
    /// 就是它经过的路径必须和 `grant_stamina` 完全一样。
    #[test]
    fn 逐回合开张按规则发经验且不叠加拍卖() {
        let c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
        let pool: Vec<Card> = (0..8)
            .map(|i| {
                let mut k = card(3);
                k.name = format!("神{i}");
                k
            })
            .collect();
        let mut shop = shop_with(3);
        // 上限给足：这里要看的是经验，不是体力被截断后的分支。
        let mut stamina = Stamina {
            current: 0,
            max: 999,
            per_turn: 3,
            reroll_cost: 1,
        };
        let mut pilot = Pilot::from_config(&c);
        let roster = crate::board::Roster::empty(6);
        let curve = crate::pilot::xp_curve(&c);

        let mut total = 0;
        for round in 1..=22u8 {
            let r = start_round(
                &mut stamina,
                &mut pilot,
                &mut shop,
                &pool,
                &roster,
                &c,
                RoundOpen::Advance(round),
            );
            let want = c.pilot.natural.for_round(round);
            assert_eq!(
                r.xp_gained, want,
                "第 {round} 回合：报出来的经验与配置不一致"
            );
            total += want;
            assert_eq!(
                pilot.progress.xp_total(&curve),
                total,
                "第 {round} 回合：加到棋手身上的经验不是 Σ for_round"
            );
            // 策划案 §4.2 的第一条：第 1 回合开局必须是 Lv1 / 0 经验。
            if round == 1 {
                assert_eq!(pilot.level(), 1, "第 1 回合不许开局就升级");
                assert_eq!(pilot.progress.xp(), 0, "第 1 回合不发经验");
            }
        }

        // 22 波里拍卖落在 4/8/12/16/20 共 5 次，其余 16 次是普通回合：
        // Σ = 0 + 5×3 + 16×1 = 31。若把拍卖写成 1+3=4，这里会是 36。
        assert_eq!(
            total,
            5 * c.pilot.natural.auction + 16 * c.pilot.natural.battle,
            "Σ 应等于 5 次拍卖 + 16 次普通（第 1 回合 0）"
        );
        assert_eq!(total, 31, "22 波纯自然经验的累计值");
        assert!(
            pilot.progress.xp_total(&curve) < 87,
            "22 波纯自然经验不该够到满级（累计需求 87）"
        );
    }

    /// 朱武在场时，升级会返还经验，且**从自然经验这条路上也享受**。
    ///
    /// 这条钉的是接线的第三处：`start_round` 必须走 `gain_natural_xp`
    /// （先 `sync_xp_bonus` 再结算），而不是裸的 `add_xp`。
    /// 写错的样子很具体：花钱买的经验有返还、每波自然经验没有——
    /// 同一套规则两个价，而玩家只会觉得"返还时有时无"。
    #[test]
    fn 自然经验也享受升级返还() {
        use crate::board::{GodEntry, PantheonView};

        let c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
        let mut pool: Vec<Card> = (0..8)
            .map(|i| {
                let mut k = card(3);
                k.name = format!("神{i}");
                k
            })
            .collect();
        // 第一张挂上经验被动，模拟"朱武"。
        pool[0].xp_on_level_up = 2;

        let mut roster = crate::board::Roster::empty(6);
        roster.deploy(GodEntry {
            id: 1,
            name: pool[0].name.clone(),
            pantheon: PantheonView {
                id: "Metal".to_string(),
                name: "金".to_string(),
                color: Color::WHITE,
                is_neutral: false,
            },
            proto: ProtoKeyCfg::Mage,
            level: 1,
            merges: 0,
            awake: false,
            rank: 4,
            art: tog_core::Art::Bulwark,
            row: 0,
            col: 0,
            is_core: false,
        });

        let mut shop = shop_with(3);
        let mut stamina = Stamina {
            current: 0,
            max: 999,
            per_turn: 3,
            reroll_cost: 1,
        };
        let mut pilot = Pilot::from_config(&c);
        let curve = crate::pilot::xp_curve(&c);

        let mut natural = 0;
        let mut refunded = 0;
        for round in 1..=22u8 {
            let r = start_round(
                &mut stamina,
                &mut pilot,
                &mut shop,
                &pool,
                &roster,
                &c,
                RoundOpen::Advance(round),
            );
            natural += r.xp_gained;
            refunded += r.xp_refunded;
        }

        assert!(refunded > 0, "朱武在场，22 波里必然有升级，返还不能是 0");
        assert_eq!(
            pilot.progress.xp_total(&curve),
            natural + refunded,
            "进度 = 自然经验 + 升级返还，不能有第三个来源"
        );
        // 返还是"每升一级 +2"，所以它必然是偶数、且不超过 2×升级次数。
        assert_eq!(refunded % 2, 0, "每级返还 2 点，总量必为偶数");
        assert!(
            refunded <= 2 * u32::from(tog_core::pilot::MAX_LEVEL),
            "返还量 {refunded} 超过「每级 2 点 × 最多 5 次升级」"
        );
    }

    /// 新回合必须换货。
    /// 这条钉的是"回合之所以是回合"：只加体力不换货的话，第二波看到的
    /// 三张牌和第一波一模一样，整备就退化成"看旧货架"。
    ///
    /// 断言用"连续两回合的货架不同"而不是"与开局那手不同"：开局那手只有
    /// 两格是 `None`，换不换货都会"不同"——那种断言永远绿，也永远没用。
    #[test]
    fn 每回合开张会换货() {
        let c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
        let pool: Vec<Card> = (0..8)
            .map(|i| {
                let mut k = card(3);
                k.name = format!("神{i}");
                k
            })
            .collect();
        let mut shop = shop_with(3);
        let mut stamina = Stamina {
            current: 0,
            max: 12,
            per_turn: 3,
            reroll_cost: 1,
        };
        let mut pilot = Pilot::from_config(&c);
        let roster = crate::board::Roster::empty(6);

        let first = start_round(
            &mut stamina,
            &mut pilot,
            &mut shop,
            &pool,
            &roster,
            &c,
            RoundOpen::Advance(2),
        );
        assert_eq!(first.gained, 3, "常规回合按 per_turn 恢复");
        assert_eq!(shop.turn, 1);
        assert_eq!(shop.reroll_count, 0, "换了回合，手动刷新计数要归零");
        let a: Vec<String> = names(&shop.offers);

        start_round(
            &mut stamina,
            &mut pilot,
            &mut shop,
            &pool,
            &roster,
            &c,
            RoundOpen::Advance(3),
        );
        let b: Vec<String> = names(&shop.offers);
        assert_ne!(a, b, "连续两回合的货架不该一模一样");
    }

    /// 起手装备牌：张数对、互不相同、一律 T1、至少覆盖两个原型。
    ///
    /// "互不相同"这条不是洁癖：两张牌指向同一件库存时，第二张点下去
    /// `GearPool::grant` 会说"已经在库里，按 G 换人穿"——**一张点了没反应的牌**。
    /// 它只在"原型数 < 张数"时才会出现（第二轮从同一个 `order` 重头扫），
    /// 而现在 20 件只有 5 个原型，所以只有把 `start_gear` 调大才会撞上。
    #[test]
    fn 起手装备牌不重复且全是一阶() {
        fn idxs(slots: &[Option<HandCard>]) -> Vec<usize> {
            slots
                .iter()
                .flatten()
                .map(|h| match h {
                    HandCard::Gear(g) => {
                        assert_eq!(g.tier, 1, "起手一律 T1：给 T2 等于白送一次淬炼");
                        g.idx
                    }
                    other => panic!("起手只该发装备牌，实际 {}", other.kind_label()),
                })
                .collect()
        }

        let mut c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
        let mut slots = vec![None; 8];
        let n = fill_start_gear(&c, &mut slots, 0x5EED_0C0F_FEE1_D00D);
        assert_eq!(
            n,
            usize::from(c.shop.start_gear),
            "起手张数应等于 start_gear"
        );
        let a = idxs(&slots);
        assert_eq!(a.len(), n);
        let uniq: std::collections::BTreeSet<usize> = a.iter().copied().collect();
        assert_eq!(uniq.len(), a.len(), "两张牌指向同一件库存：{a:?}");

        // 张数超过原型数：第二轮必须跳过第一轮已经拿过的下标。
        let total = c.equipment.gear.len();
        assert!(total > 5, "夹具假设装备库不止 5 件，实际 {total}");
        c.shop.start_gear = u8::try_from(total).unwrap();
        let mut many = vec![None; total];
        let m = fill_start_gear(&c, &mut many, 0x5EED_0C0F_FEE1_D00D);
        assert_eq!(m, total);
        let b = idxs(&many);
        let uniq: std::collections::BTreeSet<usize> = b.iter().copied().collect();
        assert_eq!(uniq.len(), b.len(), "第二轮把自己又发了一遍：{b:?}");
    }

    /// 这条钉住用户报的"每次都是冰心"：20 件成装必须件件有机会当起手牌。
    ///
    /// 只用一条种子测不出这个问题——原来的写死种子在任何单条断言里都是
    /// "确定且合法"的。必须枚举足够多种子，看抽到的下标集合是否覆盖全部装备。
    #[test]
    fn 换种子能抽到全部二十件装备() {
        let c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
        let total = c.equipment.gear.len();
        assert!(total >= 20, "夹具假设至少 20 件成装，实际 {total}");
        let mut seen = std::collections::BTreeSet::new();
        // start_gear=1：每种子的第一件由洗牌顺序决定，20 件都该露面。
        for seed in 0..512u64 {
            let mut slots = vec![None; 1];
            assert_eq!(fill_start_gear(&c, &mut slots, seed), 1);
            if let Some(HandCard::Gear(g)) = &slots[0] {
                seen.insert(g.idx);
            }
        }
        assert_eq!(
            seen.len(),
            total,
            "512 颗种子只抽到 {} 件（共 {total} 件），有牌永远发不到",
            seen.len()
        );
    }

    /// 固定种子 = 固定起手，这是截图能逐像素 diff 的前提。
    #[test]
    fn 同一种子发出同一张牌() {
        let c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
        let mut a = vec![None; 1];
        let mut b = vec![None; 1];
        fill_start_gear(&c, &mut a, 2026);
        fill_start_gear(&c, &mut b, 2026);
        let name = |s: &[Option<HandCard>]| match &s[0] {
            Some(HandCard::Gear(g)) => g.name.clone(),
            other => panic!("起手只该发装备牌，实际 {other:?}"),
        };
        assert_eq!(name(&a), name(&b));
    }

    // ── 自动购买的挑选判据（[`auto_buy_pick`]）──
    //
    // 这四条规则是在三局全自动局里一条一条撞出来的，每一局的症状都一样：
    // 日志里没有一行「锦囊」。抽成纯函数之后，它们各自是一条 `assert`。

    fn board_hero(name: &str, proto: ProtoKeyCfg, awake: bool) -> crate::board::GodEntry {
        crate::board::GodEntry {
            id: 1,
            name: name.to_string(),
            pantheon: crate::board::PantheonView {
                id: "Metal".to_string(),
                name: "金".to_string(),
                color: Color::WHITE,
                is_neutral: false,
            },
            proto,
            level: 1,
            merges: 0,
            awake,
            rank: 1,
            art: tog_core::Art::Cleave,
            row: 0,
            col: 0,
            is_core: false,
        }
    }

    fn offered(name: &str, proto: ProtoKeyCfg, cost: u32) -> Option<Card> {
        let mut c = card(cost);
        c.name = name.to_string();
        c.proto = proto;
        Some(c)
    }

    /// 人口满了，货架上只有新面孔 → 不买。
    ///
    /// 买了它打不出去（`auto_deploy` 只挑能落地的），一波压一张，
    /// 手牌 8 格封死之后连同名都买不了——实测 20 波只成交 8 笔。
    #[test]
    fn 人口满时不买新面孔() {
        let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
        let offers = [offered("乙", ProtoKeyCfg::Mage, 3)];
        assert_eq!(auto_buy_pick(&offers, &gods, 9, false), None);
    }

    /// 人口满了，但货架上有同名 → 买，因为合并不需要空位。
    #[test]
    fn 人口满但有同名就买() {
        let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
        let offers = [
            offered("乙", ProtoKeyCfg::Mage, 3),
            offered("甲", ProtoKeyCfg::Mage, 3),
        ];
        assert_eq!(auto_buy_pick(&offers, &gods, 9, false), Some(1));
    }

    /// 同名但**已觉醒** → 不买：那张牌打不出去，只会永远占着一格。
    #[test]
    fn 已觉醒的同名不再买() {
        let gods = [board_hero("甲", ProtoKeyCfg::Mage, true)];
        let offers = [offered("甲", ProtoKeyCfg::Mage, 3)];
        assert_eq!(auto_buy_pick(&offers, &gods, 9, false), None);
    }

    /// 同名但形态不同 → 不买：`play_card` 会把它退回来（"同名但不是同一形态"），
    /// 买了等于白花 3 点体力。
    #[test]
    fn 同名不同形态不买() {
        let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
        let offers = [offered("甲", ProtoKeyCfg::Warrior, 3)];
        assert_eq!(auto_buy_pick(&offers, &gods, 9, false), None);
    }

    /// 手里没人、场上站得下 → 买"买得起的第一张"（空格跳过）。
    #[test]
    fn 站得下人时买第一张买得起的() {
        let gods: [crate::board::GodEntry; 0] = [];
        let offers = [None, offered("乙", ProtoKeyCfg::Mage, 3)];
        assert_eq!(auto_buy_pick(&offers, &gods, 9, true), Some(1));
    }

    /// 同名优先于新面孔：这是"合成能不能发生"的唯一开关。
    #[test]
    fn 同名优先于新面孔() {
        let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
        let offers = [
            offered("乙", ProtoKeyCfg::Mage, 3),
            offered("甲", ProtoKeyCfg::Mage, 3),
        ];
        assert_eq!(auto_buy_pick(&offers, &gods, 9, true), Some(1));
    }

    // ── 自动刷新的判据（[`auto_should_refresh`]）──
    //
    // 这套判据存在的理由只有一个：刷新是 1 点体力，是每回合那 6 点的
    // 主要去处之一。自动路径不刷，就会把"钱没花掉"量成"钱给多了"。

    fn hero_with_merges(merges: u8) -> crate::board::GodEntry {
        let mut g = board_hero("甲", ProtoKeyCfg::Mage, false);
        g.merges = merges;
        g
    }

    /// 本回合刷满 3 次就不再刷——不封顶的话这个系统每帧刷一次，
    /// 6 点体力在 6 帧里烧光，日志上像"体力凭空消失"。
    #[test]
    fn 刷够三次就不再刷() {
        let gods = [hero_with_merges(0)];
        assert!(auto_should_refresh(&gods, 2, 9, 3, 1, 3));
        assert!(!auto_should_refresh(&gods, 3, 9, 3, 1, 3));
    }

    /// 刷完还得买得起一张：否则那 1 点只买到"看过一次货架"。
    #[test]
    fn 刷完买不起就不刷() {
        let gods = [hero_with_merges(0)];
        assert!(
            !auto_should_refresh(&gods, 0, 3, 3, 1, 3),
            "3 点只够买一张，刷了就买不起"
        );
        assert!(
            auto_should_refresh(&gods, 0, 4, 3, 1, 3),
            "4 点 = 刷一次（1）+ 买一张（3）"
        );
    }

    /// 没有可合的目标就不刷：觉醒后同名不再生效，刷出来也合不了。
    #[test]
    fn 全场觉醒后不再刷() {
        let gods = [board_hero("甲", ProtoKeyCfg::Mage, true)];
        assert!(!auto_should_refresh(&gods, 0, 9, 3, 1, 3));
    }

    /// 叠满（`same_name_max_stacks`）的同名不再算可合。
    #[test]
    fn 叠满之后不再刷() {
        let gods = [hero_with_merges(3)];
        assert!(!auto_should_refresh(&gods, 0, 9, 3, 1, 3));
        assert!(auto_should_refresh(&gods, 0, 9, 3, 1, 4));
    }

    /// 买不起就不买（哪怕它是同名）。
    #[test]
    fn 买不起就不买() {
        let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
        let offers = [offered("甲", ProtoKeyCfg::Mage, 3)];
        assert_eq!(auto_buy_pick(&offers, &gods, 2, true), None);
    }

    // ── 教学货架（[`tutor_card`] / [`pin_offer`]）──
    //
    // 起手不发英雄牌之后，`docs/21 §4` 第 2 波那句「教『并（合成）』」落空了：
    // 同名只能等货架随机刷，而 Lv1 只出 1–2 阶，一局可能一次都不撞上。
    // 教学货架把它接回来：前几波把一张"打出去就能合成"的牌钉在第一格。
    //
    // 三条停止条件各一条 assert。它们的失效方式都长一样——**多给了一张**——
    // 而多给一张在实机里看不出来（货架本来就是随机的）。

    fn tutor_cfg(waves: u8) -> Config {
        let mut c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
        c.shop.pools.tutor_waves = waves;
        c
    }

    fn named_card(name: &str, rank: u8, proto: ProtoKeyCfg) -> Card {
        let mut c = card(3);
        c.name = name.to_string();
        c.rank = rank;
        c.proto = proto;
        c
    }

    #[test]
    fn 教学货架给一张能合的牌() {
        let c = tutor_cfg(3);
        let mut shop = shop_with(3);
        shop.turn = 1;
        let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
        let book = crate::board::MergeBook::default();
        let pool = [named_card("甲", 1, ProtoKeyCfg::Mage)];
        let got = tutor_card(&c, &shop, &gods, &book, &pool, 2)
            .expect("窗口内、没合过、手牌空 —— 应当给一张");
        assert_eq!(got.name, "甲");
        assert_eq!(got.rank, 1, "必须同阶：合成要求名字 + 阶位 + 形态三者一致");
        assert_eq!(got.proto, ProtoKeyCfg::Mage, "形态也要一致");
    }

    #[test]
    fn 教学窗口之外不给() {
        let c = tutor_cfg(3);
        let mut shop = shop_with(3);
        shop.turn = 4;
        let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
        let book = crate::board::MergeBook::default();
        let pool = [named_card("甲", 1, ProtoKeyCfg::Mage)];
        assert!(
            tutor_card(&c, &shop, &gods, &book, &pool, 2).is_none(),
            "第 4 波已经在教学窗口外"
        );
    }

    #[test]
    fn 配置为零等于关闭() {
        let c = tutor_cfg(0);
        let mut shop = shop_with(3);
        shop.turn = 1;
        let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
        let book = crate::board::MergeBook::default();
        let pool = [named_card("甲", 1, ProtoKeyCfg::Mage)];
        assert!(
            tutor_card(&c, &shop, &gods, &book, &pool, 2).is_none(),
            "tutor_waves = 0 是关闭，不是「窗口为 0 波」的特例"
        );
    }

    #[test]
    fn 已经合过就不再给() {
        let c = tutor_cfg(3);
        let mut shop = shop_with(3);
        shop.turn = 1;
        let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
        let pool = [named_card("甲", 1, ProtoKeyCfg::Mage)];
        let mut book = crate::board::MergeBook::default();
        let key = || crate::board::MergeKey::of("甲", 1, ProtoKeyCfg::Mage);
        book.record_copy(key(), 3); // 本体，不算合成
        assert!(
            tutor_card(&c, &shop, &gods, &book, &pool, 2).is_some(),
            "打出本体还不算学会合成"
        );
        book.record_copy(key(), 3); // 第一次合成
        assert!(
            tutor_card(&c, &shop, &gods, &book, &pool, 2).is_none(),
            "合过一次之后教学就该停"
        );
    }

    #[test]
    fn 已经买过两张同名就不再给() {
        let c = tutor_cfg(3);
        let mut shop = shop_with(3);
        shop.turn = 1;
        let gods = [board_hero("甲", ProtoKeyCfg::Mage, false)];
        let book = crate::board::MergeBook::default();
        let pool = [named_card("甲", 1, ProtoKeyCfg::Mage)];
        // 只买过一张 = 手上/场上那张是本体候选，他正需要第二张才能合。
        *shop.held.entry("甲".to_string()).or_insert(0) = 1;
        assert!(
            tutor_card(&c, &shop, &gods, &book, &pool, 2).is_some(),
            "只买过本体那张时，第二张正是要给的"
        );
        // 买过两张 = 那张打出去就是合成，再给只会占一格。
        *shop.held.entry("甲".to_string()).or_insert(0) = 2;
        assert!(
            tutor_card(&c, &shop, &gods, &book, &pool, 2).is_none(),
            "已经有一对本名，再给就是白占一格"
        );
    }

    #[test]
    fn 已觉醒的不教() {
        let c = tutor_cfg(3);
        let mut shop = shop_with(3);
        shop.turn = 1;
        let gods = [board_hero("甲", ProtoKeyCfg::Mage, true)];
        let book = crate::board::MergeBook::default();
        let pool = [named_card("甲", 1, ProtoKeyCfg::Mage)];
        assert!(
            tutor_card(&c, &shop, &gods, &book, &pool, 2).is_none(),
            "觉醒后的同名卡不再生效，给一张等于给一张永远打不出去的牌"
        );
    }

    #[test]
    fn 超出当前阶位上限的不教() {
        let c = tutor_cfg(3);
        let mut shop = shop_with(3);
        shop.turn = 1;
        let mut god = board_hero("甲", ProtoKeyCfg::Mage, false);
        god.rank = 5;
        let book = crate::board::MergeBook::default();
        let pool = [named_card("甲", 5, ProtoKeyCfg::Mage)];
        assert!(
            tutor_card(&c, &shop, &[god], &book, &pool, 2).is_none(),
            "教学货架不能成为买高阶卡的第二条路"
        );
    }

    #[test]
    fn 钉住时随机结果里已有同一张就挪到第一格() {
        let a = named_card("甲", 1, ProtoKeyCfg::Mage);
        let b = named_card("乙", 1, ProtoKeyCfg::Warrior);
        let mut offers = vec![Some(b), Some(a.clone()), None];
        pin_offer(&mut offers, a);
        assert_eq!(
            offers[0].as_ref().map(|c| c.name.as_str()),
            Some("甲"),
            "教学牌要在第一格"
        );
        let dup = offers
            .iter()
            .filter(|o| o.as_ref().is_some_and(|c| c.name == "甲"))
            .count();
        assert_eq!(dup, 1, "货架上只该有一张能合的，另一格是白占");
    }

    #[test]
    fn 钉住时没有重复就覆盖第一格() {
        let a = named_card("甲", 1, ProtoKeyCfg::Mage);
        let b = named_card("乙", 1, ProtoKeyCfg::Warrior);
        let mut offers = vec![Some(b), None, None];
        pin_offer(&mut offers, a);
        assert_eq!(offers[0].as_ref().map(|c| c.name.as_str()), Some("甲"));
        assert!(offers[1].is_none(), "只占第一格，不塌缩其余位置");
    }

    /// 端到端：`start_round` 必须真的把教学牌钉上去。
    ///
    /// 单测 `tutor_card` 与 `pin_offer` 都过，也可能一行都没接上——
    /// 本项目在 `docs/18 §6.18.6` / §6.22.6 栽过两次，症状都是"规则写好了，没人调它"。
    #[test]
    fn 开战前的货架第一格是教学牌() {
        let c = tutor_cfg(3);
        let mut shop = shop_with(3);
        let mut stamina = Stamina {
            current: 6,
            max: 14,
            per_turn: 6,
            reroll_cost: 1,
        };
        let mut pilot = Pilot::from_config(&c);
        let mut roster = crate::board::Roster::empty(3);
        roster
            .deploy(board_hero("甲", ProtoKeyCfg::Mage, false))
            .expect("空棋盘应当放得下");
        let pool = [named_card("甲", 1, ProtoKeyCfg::Mage)];
        start_round(
            &mut stamina,
            &mut pilot,
            &mut shop,
            &pool,
            &roster,
            &c,
            RoundOpen::Advance(1),
        );
        assert_eq!(
            shop.offers[0].as_ref().map(|c| c.name.as_str()),
            Some("甲"),
            "第 1 波开战前的货架第一格应当是那尊神的同名卡"
        );
    }

    /// 背水那一次是补满，不是 +per_turn。
    ///
    /// 这一条与上一条分开写：`refill` 与"换货"是两件事，
    /// 合在一个测试里的话，`refill` 写错会被"货架换了"的绿色掩盖过去。
    #[test]
    fn 背水补满体力而不是加几点() {
        let c = Config::load_dir(&Config::default_dir()).expect("配置应能加载");
        let pool: Vec<Card> = (0..8)
            .map(|i| {
                let mut k = card(3);
                k.name = format!("神{i}");
                k
            })
            .collect();
        let mut shop = shop_with(3);
        let mut stamina = Stamina {
            current: 2,
            max: 12,
            per_turn: 3,
            reroll_cost: 1,
        };
        let mut pilot = Pilot::from_config(&c);
        let roster = crate::board::Roster::empty(6);

        // `None`：背水重打同一波，不结算自然经验。
        let r = start_round(
            &mut stamina,
            &mut pilot,
            &mut shop,
            &pool,
            &roster,
            &c,
            RoundOpen::Retry { refill: true },
        );
        assert_eq!(stamina.current, 12, "背水 = 补满");
        assert_eq!(r.gained, 10);
        assert!(r.refilled);
    }

    /// 天赋的三条非战斗效果必须真的落到运行时：刷新价、手牌格、每波香火。
    ///
    /// 这三条曾经是"配置里写着 Live、代码里没人读"的典型：
    /// `TalentEffect::is_live` 判它们能承接，但没有任何系统去读。
    /// 症状是玩家抽到「节用」之后刷新还是要 1 点体力，而界面说降了。
    ///
    /// 这条测试跑的是**系统本身**（不是它内部的算式）：
    /// 只有这样才能证明"接线接上了"，而不只是"加减法没写错"。
    #[test]
    fn 天赋的刷新价手牌格与香火会真的变() {
        let c =
            tog_config::Config::load_dir(&tog_config::Config::default_dir()).expect("配置应能加载");
        let rules = c.rules().expect("grades.ron 应能折成规则包");
        let plan = c.run_plan(1).expect("幕一应能装配");
        let session = crate::run::Session {
            run: crate::run::build_run(&plan, &rules),
            plan,
            rank_levels: c.shop.pools.rank_levels,
            merge_levels: c.shop.pools.same_name_levels,
            merge_max: c.shop.pools.same_name_max_stacks,
            awake_mult: c.shop.pools.awake_pv_mult,
            pact_need: 3,
            rallied: false,
            round_no: None,
            xp_round: 0,
        };

        let base_reroll = c.economy.stamina.reroll_cost;
        let base_slots = usize::from(c.economy.stamina.hand_slots);

        let mut pilot = Pilot::for_pilot(&c, tog_config::pilot::PilotId::Ascetic);
        pilot.taken = vec![
            "silver_thrift".to_string(), // 刷新 −1
            "silver_slot".to_string(),   // 手牌 +2
            "silver_tithe".to_string(),  // 每波香火 +300
        ];

        let mut app = App::new();
        app.insert_resource(crate::data::GameData {
            config: c.clone(),
            rules,
            dir: tog_config::Config::default_dir(),
        })
        .insert_resource(pilot)
        .insert_resource(Stamina {
            current: 8,
            max: 12,
            per_turn: 3,
            reroll_cost: base_reroll,
        })
        .insert_resource(Hand {
            slots: vec![None; base_slots],
        })
        .insert_resource(session)
        .add_systems(Update, sync_talent_effects);
        app.update();

        let stamina = app.world().resource::<Stamina>();
        assert_eq!(
            stamina.reroll_cost,
            base_reroll - 1,
            "「节用」应把刷新价降 1"
        );

        let hand = app.world().resource::<Hand>();
        assert_eq!(
            hand.slots.len(),
            base_slots + 2,
            "「扩席」应加两格，且原有格不许动"
        );

        let s = app.world().resource::<crate::run::Session>();
        assert_eq!(
            s.run.faith_bonus_per_wave(),
            300,
            "「什一税」的每波香火应写进 Run，而不是在结算后补一笔"
        );
    }
}
