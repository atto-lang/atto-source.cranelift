//! Shape-only metadata planning; not a checker-issued execution witness.
pub const CAP: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type { I64, Boolean, String }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot<'a> { pub name: &'a str, pub ty: Type, pub has_default: bool }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item<'a> { pub name: &'a str, pub ty: Type }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error { Limit, Schema, Unknown, Duplicate, Type, Missing }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan { mapping: [usize; CAP], supplied: usize, defaults: u32 }
impl Plan {
    pub fn source_to_slot(&self) -> &[usize] { &self.mapping[..self.supplied] }
    pub fn default_mask(&self) -> u32 { self.defaults }
}

fn valid_name(s: &str) -> bool {
    let alpha = |b: u8| b.is_ascii_alphabetic() || b == b'_';
    let mut bytes = s.bytes();
    s.len() <= 128 && s != "self" && s != "this"
        && bytes.next().map(alpha).unwrap_or(false)
        && bytes.all(|b| alpha(b) || b.is_ascii_digit())
}

/// Does not resolve declarations, evaluate expressions or authorize lowering.
/// Immutable borrowed inputs; ordinary formals are collision checks only.
pub fn build(schema: &[Slot<'_>], items: &[Item<'_>], ordinary: &[&str]) -> Result<Plan, Error> {
    if schema.len() > CAP || items.len() > CAP || ordinary.len() > CAP { return Err(Error::Limit); }
    if schema.is_empty() { return Err(Error::Schema); }
    for (i, s) in schema.iter().enumerate() {
        if !valid_name(s.name) || schema[..i].iter().any(|p| p.name == s.name)
            || ordinary.contains(&s.name) { return Err(Error::Schema); }
    }
    let mut plan = Plan { mapping: [0; CAP], supplied: items.len(), defaults: 0 };
    let mut seen = 0u32;
    for (i, item) in items.iter().enumerate() {
        let j = schema.iter().position(|s| s.name == item.name).ok_or(Error::Unknown)?;
        let bit = 1u32 << j;
        if seen & bit != 0 { return Err(Error::Duplicate); }
        if schema[j].ty != item.ty { return Err(Error::Type); }
        seen |= bit;
        plan.mapping[i] = j;
    }
    for (j, s) in schema.iter().enumerate() {
        let bit = 1u32 << j;
        if seen & bit == 0 {
            if !s.has_default { return Err(Error::Missing); }
            plan.defaults |= bit;
        }
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    const NAMES: [&str; CAP] = ["a","b","c","d","e","f","g","h","i","j","k","l","m","n","o","p"];
    fn schema() -> [Slot<'static>; CAP] {
        std::array::from_fn(|i| Slot { name: NAMES[i], ty: Type::I64, has_default: true })
    }
    #[test]
    fn all_capacity_subsets_and_orders() {
        let schema = schema();
        let all = (1u32 << CAP) - 1;
        for mask in 0..=all {
            for reverse in [false, true] {
                let expected: Vec<usize> = (0..CAP).map(|i| if reverse { CAP - 1 - i } else { i })
                    .filter(|&j| mask & (1u32 << j) != 0).collect();
                let items: Vec<Item<'_>> = expected.iter().map(|&j| Item { name: NAMES[j], ty: Type::I64 }).collect();
                let p = build(&schema, &items, &["args"]).unwrap();
                assert_eq!(p.source_to_slot(), expected.as_slice());
                assert_eq!(p.default_mask(), all ^ mask);
                let supplied = p.source_to_slot().iter().fold(0u32, |a,&j| a | (1u32<<j));
                assert_eq!(supplied, mask);
                assert_eq!(supplied & p.default_mask(), 0);
                assert_eq!(supplied | p.default_mask(), all);
            }
        }
    }
    #[test]
    fn negatives() {
        let mut schema = schema();
        for i in 0..CAP {
            schema[i].has_default = false;
            assert_eq!(build(&schema, &[], &[]), Err(Error::Missing));
            schema[i].has_default = true;
        }
        let item = Item { name: "a", ty: Type::I64 };
        assert_eq!(build(&schema, &[item,item], &[]), Err(Error::Duplicate));
        assert_eq!(build(&schema, &[Item { name: "a", ty: Type::String }], &[]), Err(Error::Type));
        assert_eq!(build(&schema, &[Item { name: "args", ty: Type::I64 }], &["args"]), Err(Error::Unknown));
        assert_eq!(build(&schema, &[], &["a"]), Err(Error::Schema));
        assert_eq!(build(&[], &[], &[]), Err(Error::Schema));
        assert_eq!(build(&[schema[0]; CAP+1], &[], &[]), Err(Error::Limit));
        assert_eq!(build(&[schema[0],schema[0]], &[], &[]), Err(Error::Schema));
        assert_eq!(build(&[Slot { name: "self", ..schema[0] }], &[], &[]), Err(Error::Schema));
    }
}
