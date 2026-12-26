//! `beet concept-diff`, what a change did to the symbols and documents of a
//! source folder: the folders read ([`SourceFolder`]), compared
//! ([`FolderDiff`]) and printed ([`ConceptDiffMarkdown`]).
mod concept_diff;
mod concept_diff_markdown;
mod folder_diff;
mod source_folder;
pub use concept_diff::*;
use concept_diff_markdown::*;
use folder_diff::*;
use source_folder::*;
