#![forbid(unsafe_code)]
//! Checked host-only scalar cleanup ordinal map. No guest frame or scheduler authority.

pub fn prefix_mask(count: u32) -> Option<u64> {
    match count {
        0..=63 => Some((1_u64 << count) - 1),
        64 => Some(u64::MAX),
        _ => None,
    }
}

pub fn valid_mask(capacity: u32, mask: u64) -> bool {
    prefix_mask(capacity)
        .is_some_and(|limit| mask & !limit == 0 && mask & mask.wrapping_add(1) == 0)
}

pub fn next_init(capacity: u32, mask: u64) -> Option<u32> {
    if !valid_mask(capacity, mask) {
        return None;
    }
    let count = mask.count_ones();
    (count < capacity).then_some(count)
}

pub fn next_drop(capacity: u32, mask: u64) -> Option<u32> {
    if !valid_mask(capacity, mask) {
        return None;
    }
    mask.count_ones().checked_sub(1)
}

pub fn complete(capacity: u32, mask: u64) -> bool {
    prefix_mask(capacity) == Some(mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oracle(mask: u64) -> Option<u32> {
        let mut seen_zero = false;
        let mut count = 0;
        for bit in 0..64 {
            if mask & (1_u64 << bit) == 0 {
                seen_zero = true;
            } else if seen_zero {
                return None;
            } else {
                count += 1;
            }
        }
        Some(count)
    }

    fn compare(capacity: u32, mask: u64, ordinal: Option<u32>) {
        let admitted = ordinal.filter(|&count| capacity <= 64 && count <= capacity);
        assert_eq!(valid_mask(capacity, mask), admitted.is_some());
        assert_eq!(
            next_init(capacity, mask),
            admitted.filter(|&count| count < capacity)
        );
        assert_eq!(
            next_drop(capacity, mask),
            admitted.and_then(|count| count.checked_sub(1))
        );
        assert_eq!(complete(capacity, mask), admitted == Some(capacity));
    }

    #[test]
    fn exact_host_helper_matches_independent_bit_oracle() {
        let mut cases = 0;
        for mask in 0..=u16::MAX {
            let mask = u64::from(mask);
            let expected = oracle(mask);
            for capacity in 0..=16 {
                compare(capacity, mask, expected);
                cases += 1;
            }
        }
        for capacity in 0..=64 {
            for count in 0..=capacity {
                let mut mask = 0;
                for bit in 0..count {
                    mask |= 1_u64 << bit;
                }
                assert_eq!(prefix_mask(count), Some(mask));
                compare(capacity, mask, oracle(mask));
                cases += 1;
                for bit in 0..64 {
                    let changed = mask ^ (1_u64 << bit);
                    compare(capacity, changed, oracle(changed));
                    cases += 1;
                }
            }
        }
        for capacity in [65, u32::MAX] {
            for mask in [0, 1, u64::MAX] {
                compare(capacity, mask, oracle(mask));
                cases += 1;
            }
            assert_eq!(prefix_mask(capacity), None);
        }
        assert_eq!(cases, 1_253_543);
        println!("HOST_HELPER_ONLY comparisons={cases}");
    }

    #[test]
    fn full_width_and_reverse_drop_do_not_wrap() {
        assert_eq!(prefix_mask(64), Some(u64::MAX));
        assert_eq!(next_init(64, u64::MAX), None);
        assert_eq!(next_drop(64, u64::MAX), Some(63));
        assert_eq!(next_drop(0, 0), None);
        assert_eq!(next_init(64, 0), Some(0));
        assert_eq!(next_init(64, 0b101), None);
        assert_eq!(next_drop(64, 0b101), None);
    }
}
