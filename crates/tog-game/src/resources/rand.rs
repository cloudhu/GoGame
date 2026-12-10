//! rand —— 整备阶段唯一的随机源。
//!
//! # 为什么从 `Deploy` 里搬出来
//!
//! 它原来叫 `Deploy.rng`，注释写着"这一局的唯一随机源"。但那句话本身就
//! 说明了问题：**一个字段服务三个互不相干的消费者**——自动布阵挑格、
//! 锦囊开奖、效果牌开装备。于是开一张锦囊要对 `Deploy` 取 `ResMut`，
//! 而它根本不关心布阵状态；换来的代价是这两条系统与任何读写 `Deploy`
//! 的系统都不能并行，签名上还看不出这层耦合。
//!
//! 裁定依据（`docs/39`）：**一个类型只回答一个问题。** `Deploy` 回答
//! "玩家手上那张牌要放哪"，`Rng` 回答"下一个数是多少"。
//!
//! # 为什么自己写 LCG，不引 `rand`
//!
//! 第一，落点与开奖要**可复现**：同一个种子重跑，同一张牌落在同一格、
//! 同一个锦囊开出同一张效果牌，测试才能断言、截图才能复现。
//! 第二，整备阶段的随机不进战斗循环，不需要密码学强度——
//! 战斗的确定性由 `tog-core` 保证。
//!
//! # 不复位
//!
//! 与搬出来之前一致：`Deploy` 是 `init_resource`，跨局不重建，`rng` 也随之
//! 连续。**这不是疏漏**：重开一局本来就不承诺"与上一局同一序列"，
//! 承诺的是"同一局内两次相同输入得到相同结果"。把它改成重开即复位是另一
//! 个决定，要配一条"重开之后第一张牌落在同一格"的测试，本轮不做。

use bevy::prelude::*;

/// 整备阶段唯一的随机源。
#[derive(Resource)]
pub(crate) struct Rng {
    /// 线性同余的状态。非零种子（见 [`Default`]）。
    state: u64,
}

impl Default for Rng {
    fn default() -> Self {
        Self {
            // LCG 从 0 出发会永远输出 0（乘加都落在 0 上），于是"随机选位"
            // 会退化成"永远选第一个空格"——这种退化不报错，
            // 只在玩到第二十张牌时让人隐约觉得"怎么总放同一个角"。
            state: 0x5DEE_CE66_D0C8_1B3F,
        }
    }
}

impl Rng {
    /// 下一个 32 位随机数（高 31 位）。
    pub(crate) fn next(&mut self) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        // 取高位：LCG 的低位周期短，直接用 `% n` 会看到明显的交替规律。
        self.state >> 33
    }

    /// `0..n` 里的一个下标。`n == 0` 时返回 0（调用方应先判空）。
    ///
    /// 抽出来是因为"取模之前先 `max(1)` 防除零"这件事在三个地方各写了一遍，
    /// 而三处里只要有一处忘了写，就是一次除零 panic。
    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 同一颗种子给出同一串数() {
        let mut a = Rng::default();
        let mut b = Rng::default();
        for _ in 0..16 {
            assert_eq!(a.next(), b.next());
        }
    }

    #[test]
    fn 连续取模不会退化成同一个值() {
        let mut rng = Rng::default();
        let picks: Vec<usize> = (0..8).map(|_| rng.below(4)).collect();
        assert!(
            picks.iter().any(|p| *p != picks[0]),
            "LCG 的低位周期短，取模前必须取高位；这里八个值全等说明退化成了常数：{picks:?}"
        );
    }

    #[test]
    fn 上界为零时不除零() {
        let mut rng = Rng::default();
        assert_eq!(rng.below(0), 0);
    }
}
