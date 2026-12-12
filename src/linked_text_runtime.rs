//! Invocation-owned immutable text for trusted linked JIT guests.
//! Native helpers receive integer handles. Each handle denotes one UTF-8
//! value, and canonical interning makes handle equality content equality.
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_HANDLES: usize = 65_536;

#[derive(Default)]
struct TextRegion {
    content: Vec<Rc<String>>,
    handles: HashMap<Rc<String>, i64>,
    bytes: usize,
}

impl TextRegion {
    fn get(&self, handle: i64) -> Option<Rc<String>> {
        let index = usize::try_from(handle).ok()?.checked_sub(1)?;
        self.content.get(index).cloned()
    }

    fn remaining(&self) -> usize {
        MAX_BYTES - self.bytes
    }

    fn publish(&mut self, text: String) -> Option<i64> {
        if let Some(handle) = self.handles.get(&text) {
            return Some(*handle);
        }
        if self.content.len() >= MAX_HANDLES || text.len() > self.remaining() {
            return None;
        }
        self.bytes += text.len();
        let text = Rc::new(text);
        self.content.push(text.clone());
        let handle = self.content.len() as i64;
        self.handles.insert(text, handle);
        Some(handle)
    }
}

thread_local! {
    static ACTIVE: RefCell<Option<TextRegion>> = const { RefCell::new(None) };
}

struct Invocation;

impl Drop for Invocation {
    fn drop(&mut self) {
        ACTIVE.with(|slot| {
            slot.replace(None);
        });
    }
}

pub(super) fn run(
    literals: &[String],
    invoke: impl FnOnce() -> Result<i64, String>,
) -> Result<i64, String> {
    let mut region = TextRegion::default();
    for literal in literals {
        region
            .publish(literal.clone())
            .ok_or("E_LINK_TEXT_BUDGET")?;
    }
    let _invocation = ACTIVE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_some() {
            return Err("E_LINK_TEXT_REENTRANT");
        }
        *slot = Some(region);
        Ok(Invocation)
    })?;
    invoke()
}

fn operate(operation: impl FnOnce(&mut TextRegion) -> Option<i64>) -> i64 {
    ACTIVE.with(|slot| slot.borrow_mut().as_mut().and_then(operation).unwrap_or(0))
}

pub(super) extern "C" fn concat(left: i64, right: i64) -> i64 {
    operate(|region| {
        let left = region.get(left)?;
        let right = region.get(right)?;
        let length = left.len().checked_add(right.len())?;
        if length > region.remaining() {
            return None;
        }
        let mut result = String::with_capacity(length);
        result.push_str(&left);
        result.push_str(&right);
        region.publish(result)
    })
}

pub(super) extern "C" fn replace(source: i64, needle: i64, replacement: i64) -> i64 {
    operate(|region| {
        let text = region.get(source)?;
        let needle = region.get(needle)?;
        let replacement = region.get(replacement)?;
        if needle.is_empty() {
            return None;
        }
        let matches = text.matches(needle.as_str()).count();
        if matches == 0 {
            return Some(source);
        }
        // The count describes disjoint original spans, so the subtraction
        // cannot underflow. Check growth before allocating the replacement.
        let untouched = text.len() - matches * needle.len();
        let length = matches
            .checked_mul(replacement.len())?
            .checked_add(untouched)?;
        if length > region.remaining() {
            return None;
        }
        let mut result = String::with_capacity(length);
        let mut from = 0;
        for (at, _) in text.match_indices(needle.as_str()) {
            result.push_str(&text[from..at]);
            result.push_str(&replacement);
            from = at + needle.len();
        }
        result.push_str(&text[from..]);
        region.publish(result)
    })
}
