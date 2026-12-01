//! Minecraft's position seed and `java.util.Random`-compatible LCG for weighted model choice.

const MULTIPLIER: u64 = 0x5_DEEC_E66D;
const MASK: u64 = (1 << 48) - 1;

/// Minecraft's `Mth.getSeed(x, y, z)`.
#[must_use]
pub fn position_seed([x, y, z]: [i32; 3]) -> i64 {
    let l = i64::from(x.wrapping_mul(3_129_871))
        ^ i64::from(z).wrapping_mul(116_129_781)
        ^ i64::from(y);
    let l = l
        .wrapping_mul(l)
        .wrapping_mul(42_317_861)
        .wrapping_add(l.wrapping_mul(11));
    l.wrapping_shr(16)
}

/// The legacy LCG used by `java.util.Random` and Minecraft's `LegacyRandomSource`.
pub struct JavaRandom {
    seed: u64,
}

impl JavaRandom {
    /// Seeds the generator like `new Random(seed)`.
    #[must_use]
    pub const fn new(seed: i64) -> Self {
        Self {
            seed: (u64::from_ne_bytes(seed.to_ne_bytes()) ^ MULTIPLIER) & MASK,
        }
    }

    fn next(&mut self, bits: u32) -> i32 {
        self.seed = self.seed.wrapping_mul(MULTIPLIER).wrapping_add(0xB) & MASK;
        let value = self.seed.wrapping_shr(48_u32.saturating_sub(bits)) & 0xFFFF_FFFF;
        i32::from_ne_bytes(u32::try_from(value).unwrap_or(0).to_ne_bytes())
    }

    /// `Random.nextLong()`.
    pub fn next_long(&mut self) -> i64 {
        let hi = i64::from(self.next(32));
        let lo = i64::from(self.next(32));
        hi.wrapping_shl(32).wrapping_add(lo)
    }
}

/// Picks an index from `weights` like `WeightedRandom.getWeightedItem(list,
/// Math.abs((int) random.nextLong()) % totalWeight)`.
pub fn pick_weighted(random: &mut JavaRandom, weights: impl Iterator<Item = u32> + Clone) -> usize {
    let total = weights.clone().fold(0_u32, u32::saturating_add);
    if total == 0 {
        return 0;
    }
    let low = i32::from_ne_bytes(
        u32::try_from(u64::from_ne_bytes(random.next_long().to_ne_bytes()) & 0xFFFF_FFFF)
            .unwrap_or(0)
            .to_ne_bytes(),
    );
    let mut roll = low.unsigned_abs().checked_rem(total).unwrap_or(0);
    for (i, w) in weights.enumerate() {
        if roll < w {
            return i;
        }
        roll = roll.saturating_sub(w);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_java_reference_values() {
        // new java.util.Random(0).nextLong() == -4962768465676381896
        assert_eq!(JavaRandom::new(0).next_long(), -4_962_768_465_676_381_896);
        assert_eq!(position_seed([0, 0, 0]), 0);
    }
}
