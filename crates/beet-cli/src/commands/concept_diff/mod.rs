//! `beet concept-diff`, what a change did to the symbols and pages of a
//! source folder: the folders read ([`SourceTree`]), compared
//! ([`SourceTreeDiff`]) and printed ([`ConceptDiffMarkdown`]).
mod concept_diff;
mod concept_diff_markdown;
mod source_tree;
mod source_tree_diff;
pub use concept_diff::*;
use concept_diff_markdown::*;
use source_tree::*;
use source_tree_diff::*;
