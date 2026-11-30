//! The panes of the shells the window shows: the hub that holds them, how
//! each is attached and sized, how terminals start, and what the prompt
//! hands on.

mod attach;
mod hub;
mod size;
mod start;
mod typing;

pub(crate) use attach::*;
pub(crate) use hub::*;
pub(crate) use size::*;
pub(crate) use start::adroit_program;
