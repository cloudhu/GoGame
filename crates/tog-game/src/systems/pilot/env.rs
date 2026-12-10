//! 开发期开关：`TOG_DEMO_PILOT_LV` 与 `TOG_DEMO_PILOT`。
//!
//! # 为什么需要这两个
//!
//! 四位棋手的代价与收益互斥，而默认是穿越者。没有开关的话，
//! "守炉人起手 −4 体力"、"祭司每回合 +1"这两条在实机上**永远看不到**。
//! 本项目的记录里，"只靠单测证明"已经骗过两次（薪火接线、助燃接线都是
//! 量的与玩的两个游戏）。有了这个开关，实机日志里能直接读到
//! `体力 4/12` 与一行不扣体力的升阶。

use tog_config::pilot::PilotId;
use tog_core::pilot::MAX_LEVEL;

/// 调试开关：`TOG_DEMO_PILOT_LV=n`。
///
/// 越界值被夹到 1–6 而不是报错：这是个开发期开关，
/// 打错一个数字就崩窗口会让截图流程很难受；而它永远不会进正式构建的玩法路径。
#[must_use]
pub fn demo_level() -> Option<u8> {
    std::env::var("TOG_DEMO_PILOT_LV")
        .ok()
        .and_then(|s| s.trim().parse::<u8>().ok())
        .map(|lv| lv.clamp(1, MAX_LEVEL))
}

/// 调试开关：`TOG_DEMO_PILOT=Keeper`（按 `PilotId` 的名字，大小写不敏感）。
///
/// 认不出来就当作没设，而不是 panic：开发期开关打错一个字母就崩窗口，
/// 会让截图与验证流程很难受；它永远不会进正式玩法路径。
#[must_use]
pub fn demo_pilot() -> Option<PilotId> {
    let raw = std::env::var("TOG_DEMO_PILOT").ok()?;
    let raw = raw.trim();
    PilotId::ALL
        .into_iter()
        .find(|id| format!("{id:?}").eq_ignore_ascii_case(raw))
}
