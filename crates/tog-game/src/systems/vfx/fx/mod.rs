//! 一种特效的完整寿命：组件 + 出生 + 每帧推进，三件套放在同一个文件里。
//!
//! # 为什么按"特效"分而不是按"阶段"分
//!
//! 按阶段分（所有 spawn 一个文件、所有 tick 一个文件）读起来"整齐"，
//! 但改一件事要开两个文件、还要在几十个函数里找那一个；按特效分，
//! 改"箭怎么飞"只开 `projectile.rs`，而它自己的 spawn/tick 就在手边。
//!
//! 每个文件都自带"它为什么存在"的说明——这不是啰嗦，是这类纯表现代码
//! 出错时**不会报错**（错的是画面，不是类型），唯一能留下线索的就是注释。

mod dissolve;
mod flash;
mod float_text;
mod lunge;
mod projectile;
mod shake;
mod spark;

pub(crate) use dissolve::*;
pub(crate) use flash::*;
pub(crate) use float_text::*;
pub(crate) use lunge::*;
pub(crate) use projectile::*;
pub(crate) use shake::*;
pub(crate) use spark::*;
