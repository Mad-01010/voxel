//! Trees and forests: a port of TFC's forest feature and its tree templates.
//!
//! - [`template`]: reading TFC's tree structure files, and turning and flipping them.
//! - [`tree`]: placing one tree.
//! - [`forest`]: which chunks are wooded, which species grow where, and placing a
//!   chunk's trees.
//! - [`table`]: TFC's species and tree configs, generated from its JSON.

pub mod forest;
pub mod table;
pub mod template;
pub mod tree;
