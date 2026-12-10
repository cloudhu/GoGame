//! 香火：+N，只增不减。

use crate::cards::*;

/// `Run::faith` 是累计值，没有上限也没有扣减路径。
pub(super) fn apply(n: u32, t: &mut EffectTable) -> String {
    t.session.run.add_faith(u64::from(n));
    format!("香火 +{n}")
}
