//! Defines persisted record shapes; imports no sibling modules.
//!
//! Record shapes: what the store persists and what reads return.
//!
//! Type definitions only, each with the constructor or parser that enforces
//! its own invariant, serde and `Display`. No function here decides anything
//! about two records, reads the clock or touches a file
//! (`scripts/check-dependency-direction.sh`).
