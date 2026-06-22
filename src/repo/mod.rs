//! Repository intelligence: scanning, the heuristic repo map, and git helpers.

pub mod diff;
pub mod repomap;
pub mod scanner;

pub use scanner::{Category, Scan};
