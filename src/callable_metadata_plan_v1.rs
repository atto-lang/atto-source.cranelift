//! Shape-only metadata planning; not a checker-issued execution witness.
pub const CAP: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    I64,
    // The shared shape planner retains non-i64 types for its model tests;
    // the closed executable metadata profile constructs only I64.
    #[allow(dead_code)]
    Boolean,
    #[allow(dead_code)]
    String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot<'a> {
    pub name: &'a str,
    pub ty: Type,
    pub has_default: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item<'a> {
    pub name: &'a str,
    pub ty: Type,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Limit,
    Schema,
    Unknown,
    Duplicate,
    Type,
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    mapping: [usize; CAP],
    supplied: usize,
    defaults: u32,
}
impl Plan {
    pub fn source_to_slot(&self) -> &[usize] {
        &self.mapping[..self.supplied]
    }
    pub fn default_mask(&self) -> u32 {
        self.defaults
    }
}

fn valid_name(s: &str) -> bool {
    let alpha = |b: u8| b.is_ascii_alphabetic() || b == b'_';
    let mut bytes = s.bytes();
    s.len() <= 128
        && s != "self"
        && s != "this"
        && bytes.next().map(alpha).unwrap_or(false)
        && bytes.all(|b| alpha(b) || b.is_ascii_digit())
}

/// Does not resolve declarations, evaluate expressions or authorize lowering.
/// Immutable borrowed inputs; ordinary formals are collision checks only.
pub fn build(schema: &[Slot<'_>], items: &[Item<'_>], ordinary: &[&str]) -> Result<Plan, Error> {
    if schema.len() > CAP || items.len() > CAP || ordinary.len() > CAP {
        return Err(Error::Limit);
    }
    if schema.is_empty() {
        return Err(Error::Schema);
    }
    for (i, s) in schema.iter().enumerate() {
        if !valid_name(s.name)
            || schema[..i].iter().any(|p| p.name == s.name)
            || ordinary.contains(&s.name)
        {
            return Err(Error::Schema);
        }
    }
    let mut plan = Plan {
        mapping: [0; CAP],
        supplied: items.len(),
        defaults: 0,
    };
    let mut seen = 0u32;
    for (i, item) in items.iter().enumerate() {
        let j = schema
            .iter()
            .position(|s| s.name == item.name)
            .ok_or(Error::Unknown)?;
        let bit = 1u32 << j;
        if seen & bit != 0 {
            return Err(Error::Duplicate);
        }
        if schema[j].ty != item.ty {
            return Err(Error::Type);
        }
        seen |= bit;
        plan.mapping[i] = j;
    }
    for (j, s) in schema.iter().enumerate() {
        let bit = 1u32 << j;
        if seen & bit == 0 {
            if !s.has_default {
                return Err(Error::Missing);
            }
            plan.defaults |= bit;
        }
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    const NAMES: [&str; CAP] = [
        "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p",
    ];
    fn schema() -> [Slot<'static>; CAP] {
        std::array::from_fn(|i| Slot {
            name: NAMES[i],
            ty: Type::I64,
            has_default: true,
        })
    }
    #[test]
    fn all_capacity_subsets_and_orders() {
        let schema = schema();
        let all = (1u32 << CAP) - 1;
        for mask in 0..=all {
            for reverse in [false, true] {
                let expected: Vec<usize> = (0..CAP)
                    .map(|i| if reverse { CAP - 1 - i } else { i })
                    .filter(|&j| mask & (1u32 << j) != 0)
                    .collect();
                let items: Vec<Item<'_>> = expected
                    .iter()
                    .map(|&j| Item {
                        name: NAMES[j],
                        ty: Type::I64,
                    })
                    .collect();
                let p = build(&schema, &items, &["args"]).unwrap();
                assert_eq!(p.source_to_slot(), expected.as_slice());
                assert_eq!(p.default_mask(), all ^ mask);
                let supplied = p
                    .source_to_slot()
                    .iter()
                    .fold(0u32, |a, &j| a | (1u32 << j));
                assert_eq!(supplied, mask);
                assert_eq!(supplied & p.default_mask(), 0);
                assert_eq!(supplied | p.default_mask(), all);
            }
        }
    }
    #[test]
    fn mixed_required_and_ordered_subsets() {
        const TYPES: [Type; 3] = [Type::I64, Type::Boolean, Type::String];
        let all = (1u32 << CAP) - 1;
        let mut checked = 0;
        let mut denied = 0;
        for mask in 0..=all {
            let required = 1u32 << (mask as usize % CAP);
            let schema: [Slot<'static>; CAP] = std::array::from_fn(|j| Slot {
                name: NAMES[j],
                ty: TYPES[j % 3],
                has_default: required & (1u32 << j) == 0,
            });
            for reverse in [false, true] {
                let order: Vec<usize> = (0..CAP)
                    .map(|i| if reverse { CAP - 1 - i } else { i })
                    .filter(|&j| mask & (1u32 << j) != 0)
                    .collect();
                let items: Vec<_> = order
                    .iter()
                    .map(|&j| Item {
                        name: NAMES[j],
                        ty: TYPES[j % 3],
                    })
                    .collect();
                let p = build(&schema, &items, &["args"]);
                if mask & required == 0 {
                    assert_eq!(p, Err(Error::Missing));
                    denied += 1;
                } else {
                    let p = p.unwrap();
                    assert_eq!(p.source_to_slot(), order.as_slice());
                    assert_eq!(p.default_mask(), all ^ mask);
                }
                checked += 1;
            }
        }
        assert_eq!((checked, denied), (131072, 81920));
        fn visit(order: &mut Vec<usize>, mask: u32, counts: &mut [usize; 3]) {
            counts[0] += 1;
            let mut schema: [Slot<'static>; CAP] = std::array::from_fn(|j| Slot {
                name: NAMES[j],
                ty: TYPES[j % 3],
                has_default: true,
            });
            let mut items: Vec<_> = order
                .iter()
                .map(|&j| Item {
                    name: NAMES[j],
                    ty: TYPES[j % 3],
                })
                .collect();
            fn check(
                schema: &[Slot<'_>],
                items: &[Item<'_>],
                expected: Option<Error>,
                order: &[usize],
                mask: u32,
                counts: &mut [usize; 3],
            ) {
                let p = build(schema, items, &["args"]);
                counts[1] += 1;
                if let Some(e) = expected {
                    assert_eq!(p, Err(e));
                    counts[2] += 1;
                } else {
                    let p = p.unwrap();
                    assert_eq!(p.source_to_slot(), order);
                    assert_eq!(p.default_mask(), 65535 ^ mask);
                }
            }
            check(&schema, &items, None, order, mask, counts);
            schema[0].has_default = false;
            schema[15].has_default = false;
            check(
                &schema,
                &items,
                if mask & 0x8001 == 0x8001 {
                    None
                } else {
                    Some(Error::Missing)
                },
                order,
                mask,
                counts,
            );
            schema[0].has_default = true;
            schema[15].has_default = true;
            items.push(Item {
                name: "unknown",
                ty: Type::I64,
            });
            check(&schema, &items, Some(Error::Unknown), order, mask, counts);
            items.pop();
            if let Some(&last) = order.last() {
                items.push(items[0]);
                check(&schema, &items, Some(Error::Duplicate), order, mask, counts);
                items.pop();
                let n = items.len() - 1;
                items[n].ty = TYPES[(last + 1) % 3];
                check(&schema, &items, Some(Error::Type), order, mask, counts);
            }
            for j in [0usize, 2, 4, 6, 9, 11, 13, 15] {
                let bit = 1u32 << j;
                if mask & bit != 0 {
                    continue;
                }
                order.push(j);
                visit(order, mask | bit, counts);
                order.pop();
            }
        }
        let mut counts = [0; 3];
        visit(&mut Vec::new(), 0, &mut counts);
        assert_eq!(counts, [109601, 548003, 354244]);
        println!(
            "METADATA_PERMUTATION_HOST_ONLY paths={} checks={} denied={}",
            counts[0], counts[1], counts[2]
        );
    }
    #[test]
    fn schema_identifier_boundaries() {
        let mut checks = 0;
        let mut verify = |name: &str, valid: bool| {
            let schema = [Slot {
                name,
                ty: Type::I64,
                has_default: true,
            }];
            let p = build(&schema, &[], &[]);
            if valid {
                let p = p.unwrap();
                assert!(p.source_to_slot().is_empty());
                assert_eq!(p.default_mask(), 1);
            } else {
                assert_eq!(p, Err(Error::Schema));
            }
            checks += 1;
        };
        for c in 0u32..256 {
            let alpha = (65..=90).contains(&c) || (97..=122).contains(&c) || c == 95;
            let digit = (48..=57).contains(&c);
            let ch = char::from_u32(c).unwrap();
            verify(&ch.to_string(), alpha);
            verify(&format!("x{ch}"), alpha || digit);
        }
        for n in [127, 128, 129] {
            verify(&"a".repeat(n), n <= 128);
        }
        for n in ["", "self", "this"] {
            verify(n, false);
        }
        for n in ["Self", "This", "self_", "this1"] {
            verify(n, true);
        }
        assert_eq!(checks, 522);
        println!("METADATA_SCHEMA_HOST_ONLY {checks}");
    }
    #[test]
    fn negatives() {
        let mut schema = schema();
        for i in 0..CAP {
            schema[i].has_default = false;
            assert_eq!(build(&schema, &[], &[]), Err(Error::Missing));
            schema[i].has_default = true;
        }
        let item = Item {
            name: "a",
            ty: Type::I64,
        };
        assert_eq!(build(&schema, &[item, item], &[]), Err(Error::Duplicate));
        assert_eq!(
            build(
                &schema,
                &[Item {
                    name: "a",
                    ty: Type::String
                }],
                &[]
            ),
            Err(Error::Type)
        );
        assert_eq!(
            build(
                &schema,
                &[Item {
                    name: "args",
                    ty: Type::I64
                }],
                &["args"]
            ),
            Err(Error::Unknown)
        );
        assert_eq!(build(&schema, &[], &["a"]), Err(Error::Schema));
        assert_eq!(build(&[], &[], &[]), Err(Error::Schema));
        assert_eq!(build(&[schema[0]; CAP + 1], &[], &[]), Err(Error::Limit));
        assert_eq!(build(&[schema[0], schema[0]], &[], &[]), Err(Error::Schema));
        assert_eq!(
            build(
                &[Slot {
                    name: "self",
                    ..schema[0]
                }],
                &[],
                &[]
            ),
            Err(Error::Schema)
        );
    }
}
