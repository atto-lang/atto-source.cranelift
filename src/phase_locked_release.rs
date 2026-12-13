//! Pure host timing arithmetic; not a timer registration or guest scheduling API.
//! Parity with Java #2172, LLVM #1243 and Forge #453.
//! Values use the nonnegative signed-64 nanosecond domain. Cursor 0 means
//! no release published. Rejection is side-effect free; no allocation/clock read.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Release {
    pub index: i64,
    pub delay_ns: i64,
    pub skipped: i64,
}

/// Select the latest due index, or the next future index if nothing is due.
/// Reserve a representable successor index even when the selected release is due.
pub fn next_release(period: i64, last: i64, elapsed: i64) -> Option<Release> {
    if period <= 0 || last < 0 || elapsed < 0 {
        return None;
    }
    let next = last.checked_add(1)?;
    let index = next.max(elapsed / period);
    if index == i64::MAX {
        return None;
    }
    let release = index.checked_mul(period)?;
    Some(Release {
        index,
        delay_ns: if release > elapsed {
            release - elapsed
        } else {
            0
        },
        skipped: index - next,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_enumeration() {
        let mut cases = 0;
        for period in 1..=16 {
            for last in 0..=24 {
                for elapsed in 0..=256 {
                    let mut index = last + 1;
                    let mut release = index * period;
                    while release + period <= elapsed {
                        index += 1;
                        release += period;
                    }
                    assert_eq!(
                        next_release(period, last, elapsed),
                        Some(Release {
                            index,
                            delay_ns: (release - elapsed).max(0),
                            skipped: index - last - 1,
                        })
                    );
                    cases += 1;
                }
            }
        }
        assert_eq!(cases, 102_800);
        println!("PHASE_LOCKED_RELEASE_ENUM_PASS cases={cases}");
    }

    fn widened(period: i64, last: i64, elapsed: i64) -> Option<Release> {
        let (p, l, e) = (i128::from(period), i128::from(last), i128::from(elapsed));
        if p <= 0 || l < 0 || e < 0 {
            return None;
        }
        let index = (l + 1).max(e / p);
        let release = index * p;
        if index >= i128::from(i64::MAX) || release > i128::from(i64::MAX) {
            return None;
        }
        Some(Release {
            index: i64::try_from(index).unwrap(),
            delay_ns: i64::try_from((release - e).max(0)).unwrap(),
            skipped: i64::try_from(index - l - 1).unwrap(),
        })
    }

    #[test]
    fn signed_boundary_and_widened_oracle() {
        let m = i64::MAX;
        let values = [i64::MIN, -1, 0, 1, 2, 3, m / 2, m / 2 + 1, m - 2, m - 1, m];
        let mut cases = 0;
        for p in values {
            for l in values {
                for e in values {
                    assert_eq!(next_release(p, l, e), widened(p, l, e), "{p} {l} {e}");
                    cases += 1;
                }
            }
        }
        assert_eq!(cases, 1331);
        assert_eq!(next_release(1, 0, m), None);
        assert_eq!(next_release(1, m - 1, m - 1), None);
        assert_eq!(next_release(m, 1, 0), None);
        assert_eq!(
            next_release(m, 0, 0),
            Some(Release {
                index: 1,
                delay_ns: m,
                skipped: 0
            })
        );
        assert_eq!(
            next_release(1, 0, m - 1),
            Some(Release {
                index: m - 1,
                delay_ns: 0,
                skipped: m - 2
            })
        );
        println!("PHASE_LOCKED_RELEASE_BOUNDARY_PASS cases={cases}");
    }
}
