//! 音效：把"发生了什么"翻成一段声音。
//!
//! # 它解决的不是"安静"
//!
//! 界面与战斗**本来就有**视觉反馈：按钮会变色、命中会冒粒子。缺声音的
//! 真正代价是**节奏感**——玩家在读伤害数字时，眼睛必须一直盯着画面；
//! 有了声音，"这一下打中了"可以只用耳朵确认，视线就能留在阵型上。
//!
//! # 为什么是队列，而不是在每个调用点 spawn
//!
//! 调用点分布在 `vfx` / `cards` / `menu` / `gear_ui` 好几处，每处都要
//! `Commands` + `AssetServer` + 音量计算 + 节流判重。写四遍就是四份会各自
//! 漂移的样板，而漂移的症状只是"某个按钮声音特别大"。
//!
//! 收成一个 [`SfxQueue`] 之后，调用点只负责说"发生了什么"，
//! **多响、多密、放不放**全在 [`flush_queue`] 一处决定。
//!
//! # 一帧里响了五次怎么办
//!
//! ATB 同时到点时真的会发生。同名音效在 `min_gap` 内只放一次——
//! 不是"丢掉后面的"，而是"这一帧这条已经响过了"。不节流的话同一段波形
//! 叠五层会变成噪音，而"打得快"反而听不出来。
//!
//! # 素材从哪来
//!
//! `tools/gen_sfx.py` 程序化合成，`assets/sfx/*.wav` 入库。
//! 不入库外部素材的理由写在那个脚本的模块文档里（许可链条 + 可改性）。
//! 文件缺失时这一层**静默降级为无声**，但会在启动日志里写一行——
//! 音效坏了不该让游戏跑不起来，可也不能让它悄悄没了。
//!
//! # 为什么换成 `bevy_kira_audio`（本项目第一个第三方插件）
//!
//! 原来的播放层是 Bevy 自带的 `bevy_audio`：每次响 spawn 一个挂着
//! `AudioPlayer` 的实体，靠 `PlaybackMode::Despawn` 在播完后自己销毁。
//! 它能用，但把三件事都留给了调用方：
//!
//! 1. **没有通道**。"把所有音效一起停掉""给音效一个独立音量"都无处安放，
//!    只能每次播放时把主音量乘进单条声音里——于是拖音量滑块时，
//!    正在响的那半秒**不跟手**。
//! 2. **生命周期挂在实体上**。一局打下来要 spawn/despawn 几千个音频实体，
//!    它们不占声音，只占调度；而"到底是谁在播"要靠查实体才知道。
//! 3. **没有淡入淡出与效果器**。将来要给 BGM 做交叉淡化、给命中加低通，
//!    得自己写一套。
//!
//! `kira` 是一个独立的音频引擎，上面三点都是它的原生能力；`bevy_kira_audio`
//! 只是把它接进 ECS。选它而不是 `bevy_audio` 的增强库，是因为它的模型
//! 与本项目已经写好的这一层**对得上**：
//!
//! | 本项目的概念 | kira 的概念 |
//! |---|---|
//! | `SfxQueue` 一帧一放 | `AudioChannel::play` 排队，Drop 时提交 |
//! | 主音量（全局） | 通道音量（对在播的声音也生效） |
//! | 类别权重（ui/战斗/反应） | 单条声音的音量 |
//! | `min_gap` 节流 | 仍是这一层的事——kira 不管"该不该响" |
//!
//! 换句话说：**判据留在我们这边，出声交给插件**。"什么时候该响、多密、
//! 放不放"是游戏规则，换哪个音频库都不该变；"怎么把 PCM 推到声卡"才是
//! 插件该管的事。这一层因此只换了后半截。
//!
//! ## 接入插件踩到的两个坑
//!
//! 1. **必须关掉 Bevy 的 `audio` 特性**。两者都注册 `AudioSource` 的加载器
//!    与音频后端，同时开着是"谁先注册谁生效"的静默竞争。代价是 Bevy 的默认
//!    特性要显式列回来（`2d` / `3d` / `ui`），见 `Cargo.toml`。
//! 2. **素材目录要自己定**。插件的加载器走 `AssetServer`，而 `AssetServer`
//!    的根目录由 Bevy 在运行期推断——直接跑 exe 时推断错，于是"文件在、
//!    一声不响"。见 [`crate::paths`]。

use std::collections::HashMap;

use bevy::prelude::*;
use bevy_kira_audio::prelude::{AudioApp, AudioChannel, AudioControl, AudioSource, Decibels};

use crate::data::GameData;
use tog_config::audio::{AudioFile, SfxKind};

/// 一个音效。枚举而不是字符串：拼错一个 id 在字符串方案里是静默失效，
/// 在这里是编译错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Sfx {
    /// 按钮点击。
    Click,
    /// 悬停。
    Hover,
    /// 开战鼓点。
    BattleStart,
    /// 金系命中。
    HitMetal,
    /// 木系命中。
    HitWood,
    /// 水系命中。
    HitWater,
    /// 火系命中。
    HitFire,
    /// 土系命中。
    HitEarth,
    /// 爆发。
    Burst,
    /// 蒸发。
    Vapour,
    /// 滋生。
    Nurture,
    /// 阵亡。
    Death,
    /// 胜利。
    Win,
    /// 失败。
    Lose,
    /// 穿装备。
    Equip,
    /// 卸装备。
    Unequip,
}

impl Sfx {
    /// 全部音效。启动时按它逐个加载，`--check` 与日志也按它核对。
    pub(crate) const ALL: [Self; 16] = [
        Self::Click,
        Self::Hover,
        Self::BattleStart,
        Self::HitMetal,
        Self::HitWood,
        Self::HitWater,
        Self::HitFire,
        Self::HitEarth,
        Self::Burst,
        Self::Vapour,
        Self::Nurture,
        Self::Death,
        Self::Win,
        Self::Lose,
        Self::Equip,
        Self::Unequip,
    ];

    /// 资源文件名（不含目录）。
    ///
    /// 与 `tools/gen_sfx.py` 的键**逐字对应**：两边各写一份名字会分叉，
    /// 而分叉的症状只是"这个声音没了"。
    #[must_use]
    pub(crate) fn file(self) -> &'static str {
        match self {
            Self::Click => "ui_click.wav",
            Self::Hover => "ui_hover.wav",
            Self::BattleStart => "battle_start.wav",
            Self::HitMetal => "hit_metal.wav",
            Self::HitWood => "hit_wood.wav",
            Self::HitWater => "hit_water.wav",
            Self::HitFire => "hit_fire.wav",
            Self::HitEarth => "hit_earth.wav",
            Self::Burst => "react_burst.wav",
            Self::Vapour => "react_vapour.wav",
            Self::Nurture => "react_nurture.wav",
            Self::Death => "death.wav",
            Self::Win => "win.wav",
            Self::Lose => "lose.wav",
            Self::Equip => "equip.wav",
            Self::Unequip => "unequip.wav",
        }
    }

    /// 类别：决定读哪个音量权重。
    #[must_use]
    pub(crate) fn kind(self) -> SfxKind {
        match self {
            Self::Click | Self::Hover | Self::Equip | Self::Unequip => SfxKind::Ui,
            Self::Burst | Self::Vapour | Self::Nurture => SfxKind::Reaction,
            _ => SfxKind::Battle,
        }
    }
}

/// 命中音：按攻击者的五行。
///
/// `None`（没有五行）返回 `None` 而不是兜底成某一个元素——
/// 给旧单位配一个"随便一个"命中音，会让"这场没有五行"变得看不出来。
#[must_use]
pub(crate) fn hit_sound(element: Option<tog_core::Element>) -> Option<Sfx> {
    Some(match element? {
        tog_core::Element::Metal => Sfx::HitMetal,
        tog_core::Element::Wood => Sfx::HitWood,
        tog_core::Element::Water => Sfx::HitWater,
        tog_core::Element::Fire => Sfx::HitFire,
        tog_core::Element::Earth => Sfx::HitEarth,
    })
}

/// 反应音。附着不响：它每两次命中就有一次，响了会把反应的声音盖住。
#[must_use]
pub(crate) fn reaction_sound(kind: tog_core::combat::ReactionKind) -> Option<Sfx> {
    use tog_core::combat::ReactionKind as R;
    match kind {
        R::Burst => Some(Sfx::Burst),
        R::Vaporize => Some(Sfx::Vapour),
        R::Nurture => Some(Sfx::Nurture),
        R::Attach => None,
    }
}

/// 待播放的音效队列。
///
/// 有上限：一帧里堆几百条只可能是某处循环写错了，
/// 而"无限增长"的表现是内存慢慢涨 + 声音越来越糊，很难归因。
#[derive(Resource, Default)]
pub(crate) struct SfxQueue {
    pending: Vec<Sfx>,
}

impl SfxQueue {
    /// 排一个音效。满了就丢新的——旧的更接近"刚刚发生"。
    pub(crate) fn push(&mut self, sfx: Sfx) {
        const CAP: usize = 24;
        if self.pending.len() < CAP {
            self.pending.push(sfx);
        }
    }
}

/// 已加载的音效。
#[derive(Resource)]
pub(crate) struct SfxBank {
    handles: HashMap<Sfx, Handle<AudioSource>>,
    cfg: AudioFile,
    /// 上一次播放的时刻，用于同名音效节流。
    last: HashMap<Sfx, f32>,
}

impl SfxBank {
    /// 音效总开关当前是开还是关。
    #[must_use]
    pub(crate) fn enabled(&self) -> bool {
        self.cfg.enabled
    }

    /// 当前主音量。
    #[must_use]
    pub(crate) fn master(&self) -> f32 {
        self.cfg.master_volume
    }

    /// 开/关音效，返回切换后的状态。
    ///
    /// 改的是**运行时这份拷贝**（`SfxBank.cfg`），不回写 `audio.ron`：
    /// 见 [`crate::settings`] 的模块文档。`flush_queue` 每帧都读这份拷贝，
    /// 所以下一次要响的音效立刻按新值走，不需要重启。
    pub(crate) fn toggle(&mut self) -> bool {
        self.cfg.enabled = !self.cfg.enabled;
        self.cfg.enabled
    }

    /// 主音量按 10% 一档走，返回新值。
    pub(crate) fn step_master(&mut self, up: bool) -> f32 {
        self.cfg.master_volume = crate::settings::step_volume(self.cfg.master_volume, up);
        self.cfg.master_volume
    }
}

/// 音效专用通道。
///
/// # 为什么单开一条，而不是用默认的 `Audio`
///
/// 默认通道（`AudioChannel<MainTrack>`）留给将来的 BGM。音效与 BGM 的
/// 音量必须能分开调——"关掉音效"不该把音乐一起关掉，而这件事在
/// `bevy_audio` 时代只能靠"每条声音各乘一遍"来模拟。
///
/// 有了这条通道，主音量就是**通道音量**：拖滑块时正在响的那半秒也跟着变，
/// 而设置页的开关只需要改通道音量 + 不再排队新声音。
#[derive(Resource)]
pub(crate) struct SfxChannel;

/// 音效插件。
pub(crate) struct SfxPlugin;

impl Plugin for SfxPlugin {
    fn build(&self, app: &mut App) {
        app.add_audio_channel::<SfxChannel>()
            .init_resource::<SfxQueue>()
            .init_resource::<ChannelGain>()
            .add_systems(Startup, setup_bank)
            // 音量同步排在播放之前：同一帧里"调大音量 + 播一条"要按新音量走。
            .add_systems(Update, (sync_channel_volume, flush_queue).chain());
    }
}

/// 线性增益 → 分贝。
///
/// # 为什么要换单位
///
/// 配置里写的是 0..1 的线性增益（"主音量 0.6"读起来像 60%），而 kira 的
/// 音量是分贝。换算公式是 `20 × log10(g)`，两条边界必须单独处理：
/// - `g == 0` 时 `log10` 是负无穷，`Decibels(-inf)` 会让后端算 NaN；
/// - 低于 `SILENCE`（-60dB）的值 kira 一律当静音，提前夹住免得写出 -300dB。
fn gain_to_db(gain: f32) -> Decibels {
    if !gain.is_finite() || gain <= 0.0 {
        return Decibels::SILENCE;
    }
    Decibels((20.0 * gain.log10()).max(Decibels::SILENCE.0))
}

/// 已经落到通道上的增益。
///
/// # 为什么不用 `Res<SfxBank>::is_changed()`
///
/// 第一版就是这么写的，而它是错的：`flush_queue` 每帧都要写 `bank.last`
/// （节流表），`ResMut` 一解引用就把"已改变"标上了。于是"有声音的那一帧"
/// 下一帧必然被当成"音量变了"，又给后端塞一条 `set_volume`——正是这个
/// 判断想省掉的东西。
///
/// 记一个"落过的值"就没有这种耦合：谁改 `SfxBank` 都不影响这里，
/// 只有**最终增益真的不同**才写。
#[derive(Resource)]
struct ChannelGain(f32);

impl Default for ChannelGain {
    fn default() -> Self {
        // `NaN` 保证第一帧一定不相等，于是必定写一次。
        //
        // 用 0.0 做初值会漏掉一种情况：配置把主音量写成 0.0 时"相等"成立，
        // 一次都不写，通道停在 kira 的默认 0dB（= 满音量）上，而
        // `flush_queue` 又因为类别权重 > 0 照样播放——结果是"设了静音，
        // 声音最大"。NaN 让初值不可能等于任何合法增益。
        Self(f32::NAN)
    }
}

/// 把主音量落到通道上。
///
/// # 为什么是通道音量而不是每条声音各乘一遍
///
/// 通道音量对**正在播**的声音也生效：拖滑块或按开关时，那半秒还没放完的
/// 命中音会立刻跟着变。乘进单条声音的话，它只能影响"下一次播放"。
fn sync_channel_volume(
    bank: Res<SfxBank>,
    mut applied: ResMut<ChannelGain>,
    channel: Res<AudioChannel<SfxChannel>>,
) {
    // 关掉音效时把通道压到静音：已经在响的那半秒也随之停，而不是等它自然结束。
    let gain = if bank.cfg.enabled {
        bank.cfg.master_volume
    } else {
        0.0
    };
    if (applied.0 - gain).abs() < 1e-4 {
        return;
    }
    applied.0 = gain;
    channel.set_volume(gain_to_db(gain));
}

/// 启动时把全部音效挂上。
///
/// 先 `std::fs` 探一遍文件在不在，再交给 `AssetServer`：
/// Bevy 在文件缺失时只打一条 error 日志，而那条日志会被后面几十行
/// 启动输出淹没——"游戏没声音"于是变成一个要翻日志才知道原因的问题。
///
/// # 为什么探的是 [`crate::paths::asset_dir`] 而不是 Bevy 的根
///
/// 那个函数同时喂给了 `AssetPlugin.file_path`，所以"探的地方"和
/// "加载的地方"必然是同一个。各自推断一次的话，两者会在直接跑 exe 时
/// 分道扬镳：预检说"16 个都在"，加载器却在另一个目录里找，结果一片安静
/// 而没有一条错误日志。
fn setup_bank(mut commands: Commands, assets: Res<AssetServer>, data: Res<GameData>) {
    let cfg = data.config.audio;
    let root = crate::paths::asset_dir().join("sfx");
    let mut handles = HashMap::new();
    let mut missing = Vec::new();
    for sfx in Sfx::ALL {
        let file = sfx.file();
        if !root.join(file).is_file() {
            missing.push(file);
            continue;
        }
        handles.insert(sfx, assets.load(format!("sfx/{file}")));
    }

    if cfg.enabled && !missing.is_empty() {
        println!(
            "! 音效缺失 {} 个（{:?}）：这些音效不会响。跑 `python tools/gen_sfx.py` 生成。\
             探的目录是 {}",
            missing.len(),
            missing,
            root.display()
        );
    } else if cfg.enabled {
        println!(
            "▶ 音效就绪：{} 个 · 主音量 {:.2}（ui {:.2} / 战斗 {:.2} / 反应 {:.2}）",
            handles.len(),
            cfg.master_volume,
            cfg.ui,
            cfg.battle,
            cfg.reactions
        );
    }
    if !cfg.enabled {
        println!("▶ 音效已关闭（config/audio.ron 的 enabled: false）");
    }

    commands.insert_resource(SfxBank {
        handles,
        cfg,
        last: HashMap::new(),
    });
}

/// 把队列里的音效放出去。
///
/// # 为什么不再 spawn 实体
///
/// `bevy_audio` 的模型是"一条声音 = 一个实体"，播完靠 `PlaybackMode::Despawn`
/// 销毁。`kira` 的模型是"一条声音 = 一个实例句柄"，实例由插件自己回收——
/// 这一层连句柄都不用接（`PlayAudioCommand` 在语句结束 `Drop` 时提交命令），
/// 于是每帧只剩下"要不要播"的判断，没有实体生命周期要维护。
fn flush_queue(
    time: Res<Time>,
    mut queue: ResMut<SfxQueue>,
    mut bank: ResMut<SfxBank>,
    channel: Res<AudioChannel<SfxChannel>>,
) {
    if queue.pending.is_empty() {
        return;
    }
    // 关掉音效时整批丢弃：`sync_channel_volume` 已经把通道压到静音，
    // 这里再拦一道是为了不白建实例（静音实例照样占后端的声部）。
    if !bank.cfg.enabled {
        queue.pending.clear();
        return;
    }
    let now = time.elapsed_secs();
    // 按下标逐个取，最后 `clear`：`drain(..).collect()` 每帧新建一个 `Vec`
    // （clippy 也会指出来），而 `clear()` 把已分配的那块内存留给下一帧。
    let count = queue.pending.len();
    for i in 0..count {
        let Some(sfx) = queue.pending.get(i).copied() else {
            continue;
        };
        // 先 clone 出 handle：下面要写 `bank.last`，而 `handles` 的借用
        // 会一直活到播出去为止——拆成"先取、后写"就没有重叠了。
        let Some(handle) = bank.handles.get(&sfx).cloned() else {
            continue;
        };
        // 节流：同一条在窗口内已经响过就跳过。
        if let Some(&at) = bank.last.get(&sfx)
            && now - at < bank.cfg.min_gap
        {
            continue;
        }
        bank.last.insert(sfx, now);
        // 单条声音只带**类别权重**：主音量在通道上，两层各管一段，
        // 这样拖主音量滑块时正在响的声音也会跟着变。
        let weight = bank.cfg.kind_weight(sfx.kind());
        if weight <= 0.0 {
            continue;
        }
        channel.play(handle).with_volume(gain_to_db(weight));
    }
    queue.pending.clear();
}

/// 全集去重检查用：`Sfx::ALL` 里不能有重复项。
///
/// 重复会让"逐条加载"少加载一个，而症状只是"某个音效从来没有响过"。
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn 音效枚举没有重复项() {
        let set: HashSet<Sfx> = Sfx::ALL.into_iter().collect();
        assert_eq!(set.len(), Sfx::ALL.len(), "Sfx::ALL 里有重复项");
    }

    /// 五种五行各有各的音，且互不相同。
    ///
    /// 这条钉的是需求里"命中反馈要能听出五行"——全用同一个音就等于没有五行。
    #[test]
    fn 五种五行命中音各不相同() {
        let sounds: Vec<Sfx> = tog_core::Element::ALL
            .into_iter()
            .map(|e| hit_sound(Some(e)).expect("每种五行都该有命中音"))
            .collect();
        let set: HashSet<Sfx> = sounds.iter().copied().collect();
        assert_eq!(set.len(), 5, "五行命中音有重复：{sounds:?}");
    }

    /// 没有五行就不响：给一个兜底音会让"这场没有五行"看不出来。
    #[test]
    fn 没有五行没有命中音() {
        assert_eq!(hit_sound(None), None);
    }

    /// 三种反应各有各的音，附着不响。
    #[test]
    fn 反应音按类型分派() {
        use tog_core::combat::ReactionKind as R;
        assert_eq!(reaction_sound(R::Burst), Some(Sfx::Burst));
        assert_eq!(reaction_sound(R::Vaporize), Some(Sfx::Vapour));
        assert_eq!(reaction_sound(R::Nurture), Some(Sfx::Nurture));
        assert_eq!(reaction_sound(R::Attach), None, "附着不该响");
        // 三个必须互不相同：同音会让玩家分不清"爆发"与"蒸发"。
        let set: HashSet<Sfx> = [R::Burst, R::Vaporize, R::Nurture]
            .into_iter()
            .filter_map(reaction_sound)
            .collect();
        assert_eq!(set.len(), 3);
    }

    /// 队列有上限；满了丢新的而不是无限涨。
    #[test]
    fn 队列不会无限增长() {
        let mut q = SfxQueue::default();
        for _ in 0..200 {
            q.push(Sfx::Click);
        }
        assert_eq!(q.pending.len(), 24);
    }

    /// 线性增益 → 分贝：三个边界都要对，否则会静音或炸响。
    ///
    /// # 为什么值得单独测
    ///
    /// 换插件时最容易错的就是这一步：配置里是 0..1 的线性值（"0.6 像 60%"），
    /// 而 kira 要分贝。写反了（把 0.6 当 dB 传）听感上只是"声音小了一点点"，
    /// 写漏了边界则 `log10(0) = -inf` 会让后端算出 NaN——症状是**整条通道**
    /// 变哑，而不是一条音效，且没有任何日志。
    #[test]
    fn 线性增益换分贝的三个边界() {
        // 满增益 = 0dB（不增不减）。
        assert!((gain_to_db(1.0).0 - 0.0).abs() < 1e-4);
        // 半增益 = −6.02dB，这是"听起来小一半"的真实数字，不是 −3。
        assert!((gain_to_db(0.5).0 + 6.0206).abs() < 1e-3);
        // 零增益与非法值都必须落到静音下限，而不是 −inf / NaN。
        assert_eq!(gain_to_db(0.0), Decibels::SILENCE);
        assert_eq!(gain_to_db(-1.0), Decibels::SILENCE);
        assert_eq!(gain_to_db(f32::NAN), Decibels::SILENCE);
        // 单调：增益越大分贝越大。写反比较号的话上面几条可能照样过。
        assert!(gain_to_db(0.8).0 > gain_to_db(0.4).0);
    }

    /// 配置里的三个类别权重，换算成最终音量后仍然是"反应 > 战斗 > 界面"。
    ///
    /// 这条钉的是 `audio.ron` 那句设计意图："反应比普攻稀有，所以要响一点"。
    /// 换音频库时音量公式会重写一遍，而重写最可能丢的就是这个相对关系。
    #[test]
    fn 类别权重的相对大小不变() {
        let cfg = AudioFile::default();
        let ui = cfg.volume_for(SfxKind::Ui);
        let battle = cfg.volume_for(SfxKind::Battle);
        let react = cfg.volume_for(SfxKind::Reaction);
        assert!(react > battle, "反应 {react} 该比战斗 {battle} 响");
        assert!(battle > ui, "战斗 {battle} 该比界面 {ui} 响");
        // 通道音量 × 单条音量 = `volume_for`，两层乘起来必须等于原来的一个数。
        for kind in [SfxKind::Ui, SfxKind::Battle, SfxKind::Reaction] {
            let split = cfg.master_volume * cfg.kind_weight(kind);
            assert!(
                (split - cfg.volume_for(kind)).abs() < 1e-6,
                "{kind:?} 两层音量对不上"
            );
        }
    }
}
