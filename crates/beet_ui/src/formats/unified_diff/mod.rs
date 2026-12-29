//! Patches: a unified diff or git patch, ie a review's `changes.patch`, read
//! as a document and drawn as a page of its changes.
//!
//! [`UnifiedDiffParser`] reads the file into an `<article>` carrying its [`UnifiedDiff`],
//! the repositories, files and hunks it holds and where each was checked
//! out. Drawing it is one pass in [`DrawSet`], ahead of the highlighter, so
//! each hunk is a `diff` fence the highlighter colors as any other:
//!
//! ```mermaid
//! flowchart TD
//!     file[changes.patch] --> parser[UnifiedDiffParser: an article carrying its UnifiedDiff]
//!     parser --> draw[draw_unified_diffs, in DrawSet]
//!     draw --> files[a section a repository and a file, its hunks as diff fences]
//!     draw --> tree[the tree of its files, each linking to its section]
//!     draw --> links[a page's links into its files opening their hunks]
//!     files --> highlight[the highlighter colors each hunk]
//! ```
//!
//! - Each file's section shows its marker (`+` added, `-` removed, `>`
//!   renamed, `~` changed), its path, its counts, and its hunks with the
//!   lines between them folded.
//! - The tree sits beside the files, sticky as the page scrolls, its folders
//!   joined where one holds one, and marks the file being read
//!   ([`ScrollTargetGroup`]); on a narrow screen and in the terminal it sits
//!   above them.
//! - A file's path and a hunk's header open the editor at that line
//!   (`zed://file/<path>:<line>`) where the patch's repository names a root
//!   on this machine ([`LocalMachine`]), and show the path alone elsewhere.
//! - An editor link elsewhere on the page, ie a concept diff's symbol, into
//!   a file the patch holds lands on the hunk holding its line instead.
mod parser;
mod unified_diff;
mod unified_diff_plugin;
mod view;
pub use parser::*;
pub use unified_diff::*;
pub use unified_diff_plugin::*;
pub use view::*;
