//! 常规设置：界面上真能改的那几项。
//!
//! # 为什么音量不在这张表里
//!
//! 音量与音效开关已经有真源——`config/audio.ron`，运行时由 [`crate::sfx::SfxBank`]
//! 持有一份拷贝。再造一个 `Settings.master` 就有两份值，而"改了一份、播的是
//! 另一份"**不会报错**：玩家把音量拉到 100%，听到的还是 60%。
//!
//! 所以设置页只放配置里没有的两项（倍速、显示模式）；音量那一栏直接读写
//! `SfxBank.cfg`，全仓库只有一个音量。
//!
//! # 改动不落盘
//!
//! 关掉游戏，音量回到 `audio.ron` 的值，倍速回到 4×。这是**刻意**的：
//! 落盘依赖一个存档系统，而本仓库还没有（`docs/18` 的「主菜单」一节已记录
//! 「全新的存档」目前只是"把整局拉回 `Startup`"）。
//! 写一个"只存设置、不存进度"的文件，等于手工造出存档系统的一半外壳——
//! 将来接真存档时还得再迁一次格式。
//!
//! # 倍速为什么进 Resource 而不是留 `const`
//!
//! `PLAYBACK_SPEED` 原来是 `state.rs` 的常量 4.0。演示期它是 "4 倍速"，
//! 但玩家看得清一场战斗的合理速度是因人而异的；而且它一旦可调，
//! **默认值必须仍是 4.0**——所有历史实机读数（`TOG_AUTOPLAY` 的帧数、
//! 时长）都是在这个速度下取的，改默认值等于把旧基线全作废。

use bevy::prelude::*;
use bevy::window::{MonitorSelection, PrimaryWindow, WindowMode};

/// 战斗倍速的可选档位。
///
/// 不用滑杆：档位是"看得清 / 看得快"这种定性选择，
/// 而 3.7× 和 4.2× 之间的差别没人能感觉出来。
pub(crate) const SPEEDS: [f32; 3] = [1.0, 2.0, 4.0];

/// 常规设置。
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub(crate) struct Settings {
    /// 战斗播放倍速。
    pub(crate) speed: f32,
    /// 是否全屏。
    pub(crate) fullscreen: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            // 与旧常量一致：见本模块文档最后一段。
            speed: 4.0,
            fullscreen: false,
        }
    }
}

impl Settings {
    /// 倍速的显示文字。
    #[must_use]
    pub(crate) fn speed_label(&self) -> String {
        format!("{:.0}×", self.speed)
    }

    /// 显示模式的显示文字。
    #[must_use]
    pub(crate) fn window_label(&self) -> &'static str {
        if self.fullscreen { "全屏" } else { "窗口" }
    }

    /// 切到下一档倍速，返回切完的值。
    pub(crate) fn cycle_speed(&mut self) -> f32 {
        self.speed = next_speed(self.speed);
        self.speed
    }

    /// 切换全屏，返回切完的状态。
    pub(crate) fn toggle_window(&mut self) -> bool {
        self.fullscreen = !self.fullscreen;
        self.fullscreen
    }
}

/// 下一档倍速（到顶回到第一档）。
///
/// 认不出的值按"最后一档"处理而不是回第一档：这样从外部写进来的
/// 非法速度（比如 3.0）按一下是 4.0，方向仍是"更快"。
#[must_use]
pub(crate) fn next_speed(cur: f32) -> f32 {
    let idx = SPEEDS
        .iter()
        .position(|s| (s - cur).abs() < 1e-4)
        .unwrap_or(SPEEDS.len() - 1);
    SPEEDS[(idx + 1) % SPEEDS.len()]
}

/// 音量按 10% 一档走。
///
/// # 为什么先加再吸附，而不是"先对齐到档位再走一档"
///
/// 后者从 `0.75` 出发，向上会先归到 `0.8` 再 +1 档变成 `0.9`——`0.85`
/// 被跳过了；向下则是 `0.7`。同一个起点，上下不对称。
/// 而"严格加 0.1"从任何起点出发都只动一档，`0.75` → `0.85` / `0.65`。
///
/// 加完吸附到两位小数：`f32` 上 `0.6 + 0.1 = 0.7000001`，
/// 一路加下去会在 `1.0000001` 这种地方被 `clamp` 咬住，
/// 表现为"按到 100% 之后要再按两下才降"。
#[must_use]
pub(crate) fn step_volume(v: f32, up: bool) -> f32 {
    let v = v.clamp(0.0, 1.0);
    let next = if up { v + 0.1 } else { v - 0.1 };
    ((next * 100.0).round() / 100.0).clamp(0.0, 1.0)
}

/// 音量的显示文字。
#[must_use]
pub(crate) fn volume_label(v: f32) -> String {
    format!("{:.0}%", (v.clamp(0.0, 1.0) * 100.0).round())
}

/// 设置插件。
pub(crate) struct SettingsPlugin;

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Settings>().add_systems(
            Update,
            apply_window_mode.run_if(resource_changed::<Settings>),
        );
    }
}

/// 把 `Settings.fullscreen` 落到窗口上。
///
/// 单个系统而不是在按钮的回调里直接改窗口：显示模式还会被别的路径改变
/// （将来的命令行开关、系统快捷键），而"谁最后写的"这种问题
/// 在只有一个写入口时不存在。
fn apply_window_mode(
    settings: Res<Settings>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
) {
    let want = if settings.fullscreen {
        WindowMode::BorderlessFullscreen(MonitorSelection::Primary)
    } else {
        WindowMode::Windowed
    };
    for mut window in &mut windows {
        // 相同就不写：写一次 `mode` 会触发一次窗口重建（交换链重配），
        // 而 `resource_changed` 在首帧也会成立。
        if window.mode != want {
            window.mode = want;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 三档循环，且**默认值必须是 4.0**。
    ///
    /// 后一条守的是历史基线：`TOG_AUTOPLAY` 的帧数与时长读数全是在
    /// 4 倍速下取的，把默认改成 1.0 会让所有旧读数失去可比性，
    /// 而症状只是"自动局忽然慢了 4 倍"——看起来像性能退化。
    #[test]
    fn 倍速循环且默认不变() {
        assert!((Settings::default().speed - 4.0).abs() < 1e-6);
        assert!((next_speed(1.0) - 2.0).abs() < 1e-6);
        assert!((next_speed(2.0) - 4.0).abs() < 1e-6);
        assert!(
            (next_speed(4.0) - 1.0).abs() < 1e-6,
            "到顶要回到第一档，不能停在 4× 上"
        );
    }

    /// 认不出的倍速按最后一档处理，方向仍然是"更快"。
    #[test]
    fn 未知倍速按最后一档处理() {
        assert!((next_speed(3.0) - 1.0).abs() < 1e-6);
        assert!((next_speed(0.0) - 1.0).abs() < 1e-6);
    }

    /// 音量一档一档走，到头就停。
    #[test]
    fn 音量按十个百分点走且不越界() {
        assert!((step_volume(0.6, true) - 0.7).abs() < 1e-6);
        assert!((step_volume(0.6, false) - 0.5).abs() < 1e-6);
        assert!(
            (step_volume(1.0, true) - 1.0).abs() < 1e-6,
            "顶到 100% 就停"
        );
        assert!((step_volume(0.0, false) - 0.0).abs() < 1e-6, "底到 0% 就停");
    }

    /// 配置里手写的非整十音量，一档就是 0.1，上下的幅度一致。
    ///
    /// 这条守的是"档位跳格"：曾经的做法是先对齐到 10% 的格子再走一档，
    /// 于是 `0.75` 向上跳到 `0.9`（`0.85` 没了）、向下到 `0.7`。
    #[test]
    fn 非整十音量只动一档() {
        assert!((step_volume(0.75, true) - 0.85).abs() < 1e-6);
        assert!((step_volume(0.75, false) - 0.65).abs() < 1e-6);
    }

    /// 连按到头之后，第一下就要能降下来。
    ///
    /// `f32` 累加会漂到 `1.0000001`，被 `clamp` 咬住之后
    /// "按 + 没反应、按 − 也没反应"——症状是音量条卡在 100%。
    #[test]
    fn 音量连按到头后立刻能降() {
        let mut v = 0.6f32;
        for _ in 0..10 {
            v = step_volume(v, true);
        }
        assert!((v - 1.0).abs() < 1e-6, "加到顶就是 100%，不能过冲");
        assert!(
            (step_volume(v, false) - 0.9).abs() < 1e-6,
            "顶上的第一下就该降"
        );
    }

    /// 显示文字。
    #[test]
    fn 显示文字() {
        assert_eq!(volume_label(0.6), "60%");
        assert_eq!(volume_label(0.755), "76%");
        assert_eq!(Settings::default().speed_label(), "4×");
        assert_eq!(Settings::default().window_label(), "窗口");
        assert_eq!(
            Settings {
                fullscreen: true,
                ..Settings::default()
            }
            .window_label(),
            "全屏"
        );
    }
}
