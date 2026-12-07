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

use std::collections::HashMap;

use bevy::audio::{PlaybackMode, Volume};
use bevy::prelude::*;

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

/// 悬停音效。挂在按钮上（`observe`）。
///
/// 只给**按钮**用，不给棋盘格子和卡牌用：格子的悬停每帧都会因为鼠标
/// 划过一片区域而连续触发，那不是"我在选这个"，是"鼠标从上面路过"。
pub(crate) fn hover_sfx(_: On<PointerOver>, mut queue: ResMut<SfxQueue>) {
    queue.push(Sfx::Hover);
}

/// 音效插件。
pub(crate) struct SfxPlugin;

impl Plugin for SfxPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SfxQueue>()
            .add_systems(Startup, setup_bank)
            .add_systems(Update, flush_queue);
    }
}

/// 找 `assets/` 目录，规则与 Bevy 的 `FileAssetReader` 逐条对齐。
///
/// # 为什么不能直接写 `Path::new("assets")`
///
/// `cargo run` 时 `AssetServer` 的根是 `CARGO_MANIFEST_DIR`（即
/// `crates/tog-game/assets`），而进程的工作目录是仓库根——两者差一层。
/// 用相对路径探文件会得到"16 个音效全都不存在"的结论（文件其实在），
/// 于是加载被整批跳过、游戏静音，而报错信息还指向生成脚本。
/// 打包后的可执行文件没有 `CARGO_MANIFEST_DIR`，回落当前目录。
///
/// 顺序照抄 Bevy：`BEVY_ASSET_ROOT` → `CARGO_MANIFEST_DIR` → 当前目录。
fn asset_root() -> std::path::PathBuf {
    if let Ok(root) = std::env::var("BEVY_ASSET_ROOT") {
        return std::path::PathBuf::from(root).join("assets");
    }
    if let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") {
        let dir = std::path::PathBuf::from(manifest).join("assets");
        if dir.is_dir() {
            return dir;
        }
    }
    std::path::PathBuf::from("assets")
}

/// 启动时把全部音效挂上。
///
/// 先 `std::fs` 探一遍文件在不在，再交给 `AssetServer`：
/// Bevy 在文件缺失时只打一条 error 日志，而那条日志会被后面几十行
/// 启动输出淹没——"游戏没声音"于是变成一个要翻日志才知道原因的问题。
fn setup_bank(mut commands: Commands, assets: Res<AssetServer>, data: Res<GameData>) {
    let cfg = data.config.audio;
    let root = asset_root().join("sfx");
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
            "! 音效缺失 {} 个（{:?}）：这些音效不会响。跑 `python tools/gen_sfx.py` 生成。",
            missing.len(),
            missing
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
/// # 为什么用 `PlaybackMode::Despawn`
///
/// 播完就销毁实体。`Once` 模式会让每条播过的音频实体一直留在世界里，
/// 一局打下来是几千个空实体——它们不占声音，只占调度。
fn flush_queue(
    time: Res<Time>,
    mut queue: ResMut<SfxQueue>,
    mut bank: ResMut<SfxBank>,
    mut commands: Commands,
) {
    if queue.pending.is_empty() {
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
        // 会一直活到 spawn 为止——拆成"先取、后写"就没有重叠了。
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
        let vol = bank.cfg.volume_for(sfx.kind());
        if vol <= 0.0 {
            continue;
        }
        commands.spawn((
            AudioPlayer::new(handle),
            PlaybackSettings {
                volume: Volume::Linear(vol),
                mode: PlaybackMode::Despawn,
                ..default()
            },
        ));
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
}
