//! Command machinery two or more commands share.
//!
//! Each noun keeps its own file directly under `command/` for its arguments
//! and its handlers; what commands share lives here, in files named for what
//! they hold (STD-02 R49): `common::input` reads a tool's JSON text through
//! its type's own `FromStr`; `common::workspace` turns the `hub` and `node`
//! outcomes, which share their shapes, into payloads.

pub(crate) mod input;
pub(crate) mod workspace;
