//! 数据加载：`config/*.ron` → [`GameData`]。
//!
//! # 为什么在 `main` 里加载，而不是做成 Plugin
//! 配置缺失是**启动期致命错误**，不该等到第一个系统跑起来才发现。
//! 做成 Plugin 的话，加载失败后 `GameData` 资源不存在，后面每个 `Res<GameData>`
//! 都会 panic，报错信息会指向"资源不存在"而不是"哪个文件的哪一行写错了"。
//!
//! 现在 `main` 先加载、失败就打印完整错误链并以非零码退出，
//! 成功才把 [`GameData`] 插进 App——第一次运行就能看到"缺哪个文件"。

use anyhow::{Context, Result};
use bevy::prelude::Resource;
use std::path::PathBuf;
use tog_config::Config;
use tog_core::Rules;

/// 一局游戏需要的全部静态数据。
///
/// `config` 保留原始结构，供 UI 读名称、文案、房间表；
/// `rules` 是已经转换并校验过的规则参数，供战斗与等级计算使用。
#[derive(Resource)]
pub struct GameData {
    /// 原始配置。
    pub config: Config,
    /// 规则参数包。
    pub rules: Rules,
    /// 实际加载的目录（排查"读的不是我以为的那份配置"时用）。
    pub dir: PathBuf,
}

impl GameData {
    /// 从默认目录加载并校验。
    ///
    /// # Errors
    /// 文件缺失、RON 语法错误、跨文件校验失败、规则参数越界时返回带上下文的错误。
    pub fn load() -> Result<Self> {
        let dir = Config::default_dir();
        let config =
            Config::load_dir(&dir).with_context(|| format!("加载配置目录 {}", dir.display()))?;
        config
            .validate()
            .with_context(|| format!("校验配置目录 {}", dir.display()))?;
        let rules = config
            .rules()
            .with_context(|| format!("构造规则参数 {}", dir.display()))?;
        Ok(Self { config, rules, dir })
    }

    /// 一行摘要，启动时打印，便于确认读的是哪份配置。
    #[must_use]
    pub fn summary(&self) -> String {
        format!(
            "{} | 阵营 {} 个 / 词条 {} 条 / 流派 {} 套 | 等级 {}-{} | 999 级倍率 ×{:.2}",
            self.dir.display(),
            self.config.factions.elemental().count(),
            self.config.factions.tags.len(),
            self.config.factions.loadouts.len(),
            self.rules.level.range().min,
            self.rules.level.range().max,
            self.rules.level.mult(self.rules.level.range().max),
        )
    }
}
