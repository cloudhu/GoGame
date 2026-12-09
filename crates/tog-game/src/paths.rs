//! 素材目录在哪儿：**一个出口**。
//!
//! # 它解决的问题
//!
//! `assets/` 在仓库里只有一处（`crates/tog-game/assets`），而进程的工作目录
//! 有四种可能：`cargo run` 的仓库根、`cargo test` 的 `target/debug/deps`、
//! 直接双击 exe 时的任意目录、打包后的安装目录。Bevy 自己的规则是
//! `BEVY_ASSET_ROOT` → `CARGO_MANIFEST_DIR`（**运行期**环境变量）→ 可执行文件
//! 所在目录，而"运行期有没有 `CARGO_MANIFEST_DIR`"取决于**谁**启动了进程：
//! `cargo run` 会给，双击 exe 不给。
//!
//! 于是同一份构建，两种启动方式得到两个答案。这个模块把答案收成一个函数，
//! 并把它同时喂给两个读者：
//!
//! 1. `AssetPlugin.file_path`——真正加载素材的那一层；
//! 2. 音效的启动预检（`sfx::setup_bank`）——决定"要不要报缺文件"的那一层。
//!
//! 只修一个的话症状很隐蔽：预检说"16 个音效都在"，加载器却在另一个目录里找，
//! 结果是一片安静而没有一条错误日志。**两个读者必须问同一个函数**。
//!
//! # 为什么优先用编译期常量而不是运行期环境变量
//!
//! `env!("CARGO_MANIFEST_DIR")` 在编译期展开，它记录的永远是**构建这台机器上
//! 源码的位置**。开发机上千真万确，而且它正好覆盖"直接跑 target/debug/*.exe"
//! 这个最容易踩坑的路径——那条路径下运行期环境变量是空的。
//!
//! 打包分发时那个目录不存在，`is_dir()` 为假，于是自然落到"可执行文件同级"
//! 这条约定上——两条路各管一种场景，不需要再加一个开关。

use std::path::{Path, PathBuf};

/// 素材目录的绝对路径。
///
/// 顺序见模块文档。返回的路径**不保证存在**：全都找不到时返回编译期那个
/// 位置，让报错信息指向"它本该在哪"，而不是指向一个临时目录。
#[must_use]
pub(crate) fn asset_dir() -> PathBuf {
    // ① 显式覆盖。截图脚本与 CI 用它把素材指到别处。
    if let Ok(dir) = std::env::var("TOG_ASSET_DIR") {
        return PathBuf::from(dir);
    }
    // ② Bevy 自己的根。设了它就该按它走，否则"Bevy 在一处、预检在另一处"。
    if let Ok(root) = std::env::var("BEVY_ASSET_ROOT") {
        return PathBuf::from(root).join("assets");
    }
    // ③ 编译期记录的源码位置：`cargo run` / `cargo test` / 直接跑 exe 三条路
    //    都落在这里，也是开发机上唯一正确答案。
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    if manifest.is_dir() {
        return manifest;
    }
    // ④ 可执行文件同级：发布版的约定布局。
    if let Some(dir) = exe_dir().map(|d| d.join("assets"))
        && dir.is_dir()
    {
        return dir;
    }
    // ⑤ 从可执行文件与工作目录分别向上找。`target/debug/x.exe` 在仓库内，
    //    往上走几层就能碰到仓库根；`assets` 在 `crates/tog-game/` 下，
    //    所以这一条只在"有人把 assets 挪到仓库根"时才命中——留着是为了
    //    让目录布局变了之后还有一条不需要改代码的退路。
    if let Some(dir) = exe_dir().and_then(|d| find_upwards(&d)) {
        return dir;
    }
    if let Some(dir) = std::env::current_dir().ok().and_then(|d| find_upwards(&d)) {
        return dir;
    }
    manifest
}

/// 可执行文件所在目录。
fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

/// 从 `start` 开始逐级向上找 `assets/`，找到就返回。
fn find_upwards(start: &Path) -> Option<PathBuf> {
    let mut dir = Some(start);
    while let Some(d) = dir {
        let candidate = d.join("assets");
        if candidate.is_dir() {
            return Some(candidate);
        }
        dir = d.parent();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 解析出来的目录里真的能找到素材。
    ///
    /// # 这条测试为什么能抓住"音效失效"
    ///
    /// `cargo test` 的进程**没有** `CARGO_MANIFEST_DIR` 环境变量，工作目录也不是
    /// `crates/tog-game`——它和"直接双击 exe"是同一类处境。旧的
    /// `sfx::asset_root()` 在这条路上回落到 `./assets`，于是一次报出
    /// "音效缺失 16 个"，而文件明明就在仓库里。
    #[test]
    fn 解析出的素材目录里真的有声效() {
        let dir = asset_dir();
        let probe = dir.join("sfx").join("ui_click.wav");
        assert!(
            probe.is_file(),
            "素材目录解析错了：{}（找不到 {}）",
            dir.display(),
            probe.display()
        );
        assert!(
            dir.is_absolute(),
            "必须是绝对路径：`AssetPlugin.file_path` 会把它 join 到 Bevy 的根上，\
             相对路径会被拼成 target/debug/assets"
        );
    }

    /// 向上查找只认"含 `assets/` 的那一级"，不认碰巧存在的同名文件。
    #[test]
    fn 向上查找认目录不认文件() {
        let deep = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        assert_eq!(
            find_upwards(&deep),
            Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("assets")),
            "从 src/ 往上第一级带 assets/ 的就是 crate 根"
        );
    }
}
