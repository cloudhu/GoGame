//! 一块牌子由哪些部件组成：一根血条、一根充能条、一行名字。
//!
//! 尺寸是**写死的**而不是按棋盘格算的：牌子是屏幕空间的东西，
//! 它不该随镜头远近变大变小——那会让远处的单位血条细得像头发丝。

use bevy::prelude::*;

/// 牌宽（像素）。要放得下 `关胜 Lv138 ●●○`——比只写名字等级宽一档，
/// 窄了会把合成进度挤出牌外，而进度正是"还差几张觉醒"的唯一读数。
pub(crate) const PLATE_W: f32 = 88.0;

/// 血条 / 蓝条宽度。
pub(crate) const BAR_W: f32 = 68.0;

/// 血条高度。
pub(crate) const HP_H: f32 = 5.0;

/// 蓝条高度。比血条细一档：优先读的是血。
pub(crate) const ATB_H: f32 = 3.0;

/// 一块牌的总高：一行文本 + 间隙 + 血条 + 间隙 + 蓝条 + 头顶留白。
///
/// 写成一个常数而不是让布局自己撑：牌的 `top` 要按"底边对齐投影点"算，
/// 而布局高度只有排完版才知道。用常数把两者对齐，
/// 代价是改字号时这里要跟着改——但那是可控的一处，而"等布局算完再回头改位置"
/// 会晚一帧，表现为牌跟着单位移动时轻微抖动。
pub(crate) const PLATE_H: f32 = 34.0;

/// 血条色。**红=存活**，与棋盘上的敌我识别同一套直觉。
pub(crate) const HP_COLOR: Color = Color::srgb(0.86, 0.24, 0.22);

/// 蓝条色。行动条选青蓝而不是深蓝：压在深色棋盘上，深蓝几乎看不见。
pub(crate) const ATB_COLOR: Color = Color::srgb(0.32, 0.68, 0.98);

/// 觉醒后的名字色（白金）。与「未觉醒一律白字」拉开档次，
/// 玩家扫一眼棋盘就知道哪一尊是金身。
pub(crate) const AWAKE_INK: Color = Color::srgb(1.00, 0.93, 0.62);

/// 敌方的名字色：褪色的玫瑰灰。
///
/// 不用纯白：六尊白字牌飘在两半场，敌我识别只剩下模型颜色一个信号，
/// 而模型在俯视 + 缩放下本来就小。名字色是**第二个**信号，
/// 它必须一眼就把两半场分开。饱和度低也是有意的——敌方不该抢饱和度，
/// 那是己方的识别规则（见 `enemy_preview` 的配色注释）。
pub(crate) const ENEMY_INK: Color = Color::srgb(0.80, 0.64, 0.64);

/// 敌方的金身色：余烬金。
///
/// 比己方的白金暗一档并且偏橙：两边的 BOSS/觉醒单位要能各自被认出来，
/// 而不是"两尊都发金光，分不清是谁家的"。
pub(crate) const ENEMY_AWAKE_INK: Color = Color::srgb(0.96, 0.72, 0.46);

/// 条槽底色。
///
/// 不能太暗：槽是"满值"的参照物，槽看不见，玩家就不知道血还剩多少——
/// 一条 60% 的红条写在纯黑背景上，读起来和一条 100% 的红条没有区别，
/// 因为读者无从判断"到底了没有"。第一版用了 0.02 的近黑色，
/// 放大截图里红条后面的槽完全融进棋盘。
pub(crate) const TRACK: Color = Color::srgba(0.13, 0.15, 0.21, 0.86);

/// 牌层的根。铺满屏幕，**完全不拦点击**——它压在棋盘上方，
/// 一旦可拾取，玩家点格子布阵会点在牌上。
///
/// 但**单块牌本体**是可拾取的（`spawn_plate` 里挂 `Pickable`）：
/// 它只有 88×34px、钉在单位头顶上方，不覆盖任何格子。
/// 点它是"查看这尊神的属性"，点下面的格子仍是布阵/撤下——
/// 两者落点不同，picking 的优先级因此不会把布阵吃掉。
#[derive(Component)]
pub(crate) struct PlateLayer;

/// 牌属于哪一边。决定这行字去哪儿查数据、用什么颜色。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PlateSide {
    Player,
    Enemy,
}

/// 一尊单位在当前棋盘上的身份。
///
/// 单靠 `id` 其实也够（玩家 1..=6、敌方 100..=102 不重叠），但把边带上，
/// "名字去哪里查""这行字用什么色"这两件由边决定的事就不用每个调用点
/// 各自再写一遍 match——漏掉一处的症状是"敌方牌短暂显示成我方名字"。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct PlateKey {
    pub side: PlateSide,
    pub id: u32,
}

impl PlateKey {
    /// 己方第 `id` 尊（`GodEntry::id`）。
    pub(crate) fn player(id: u32) -> Self {
        Self {
            side: PlateSide::Player,
            id,
        }
    }

    /// 敌方第 `id` 尊（`EnemyUnit::id`）。
    pub(crate) fn enemy(id: u32) -> Self {
        Self {
            side: PlateSide::Enemy,
            id,
        }
    }
}

/// 一块单位牌。
#[derive(Component)]
pub(crate) struct UnitPlate {
    /// 对应 `GodEntry::id` 或 `EnemyUnit::id`。
    pub(crate) key: PlateKey,
    /// 已经写进 UI 的整行文本（名字 + 等级 + 觉醒/合成进度）。变了才重写——
    /// 每帧重写会触发整段文本重排。
    ///
    /// 存整串而不是只存等级：觉醒与合成进度都会改这一行，
    /// 只比等级的话，叠到 2/3 与觉醒当天都不会刷新。
    pub(crate) shown_label: String,
    /// 已经写进 UI 的血量比。
    pub(crate) shown_hp: f32,
    /// 已经写进 UI 的行动条比。
    pub(crate) shown_atb: f32,
}

/// 血条填充节点。存 key 是为了把"哪个单位的条"这件事写进组件，
/// 而不是靠父子层级去猜——层级一改，猜法就错。
#[derive(Component)]
pub(crate) struct PlateHp(pub(crate) PlateKey);

/// 蓝条填充节点。
#[derive(Component)]
pub(crate) struct PlateAtb(pub(crate) PlateKey);

/// 名称 + 等级文本。
#[derive(Component)]
pub(crate) struct PlateLabel(pub(crate) PlateKey);

/// 牌上那一行字，连同它的颜色。
///
/// 把颜色和文本绑在一起返回，是因为两者都由同一个判断（觉醒与否 / 属于哪边）
/// 决定。分开算就得在调用点再 match 一次边与觉醒，而那正是最容易漏改的地方。
pub(crate) struct PlateFace {
    pub(crate) text: String,
    pub(crate) color: Color,
}
