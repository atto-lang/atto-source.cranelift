//! Reads and checks event-sourced durable actors.
//!
//! The other files here come from `frontend/src` in atto-source.llvm, at the commit in
//! `SOURCE`. Change them there, and run `scripts/copy-event-sourced-reader.sh`. CI checks
//! that they are unchanged. All compilers must agree on this form, because they share the
//! stored data.
// The copies follow the style of their own repository.
#![allow(dead_code, clippy::all)]

#[rustfmt::skip]
mod diag;
#[rustfmt::skip]
pub mod event_sourced;
#[rustfmt::skip]
mod lexer;
#[rustfmt::skip]
mod primitive_spelling;
