//! The parts of a grep-style search tool. See `docs/DESIGN.md`.

pub mod contents;
pub mod glob;
pub mod ignore;
pub mod matcher;
pub mod printer;
pub mod searcher;
pub mod walk;
