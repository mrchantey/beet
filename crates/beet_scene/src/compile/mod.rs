//! The compiler: a branch of a package compiled into scenes and one package
//! record, in the package's space, then frozen as a release and published.
//!
//! Three records for one package, each an entity body keyed by its identity
//! ([`EntityCollection`]), beside the scenes they share, the record family
//! itself `beet_core`'s:
//!
//! - a **branch record** ([`BranchRecord`], `<package>:<branch>`) is the
//!   working files, rewritten by every edit;
//! - a **package record** ([`PackageRecord`], the same rkey) is that branch
//!   compiled, its scenes and the package meta, stale once the branch moves
//!   past the [`SourceBranch`] it names, each scene its source compiles to
//!   beside the scene the branch's patches resolve it to
//!   ([`SceneRef::patched`]), and each patch the branch keeps with what
//!   resolve made of it ([`KeptPatches`]);
//! - a **release** ([`ReleaseRecord`], `<package>:<version>`) is a package
//!   record frozen under its version, its body copied whole with each scene
//!   resolved ([`SceneRef::resolved`]), created and never rewritten, the newest with
//!   no prerelease also copied to `latest`; a patch entering an instance,
//!   which no frozen scene can hold, it keeps whole among its
//!   [`KeptPatches`], laid as it loads ([`BranchPatches::frozen`]);
//! - a **patch record** ([`PatchRecord`], keyed by its branch and target) is
//!   one edit an editor made to a document's scene, one op at one target
//!   ([`PatchOp`]), which every compile of
//!   its branch lays over the scene its source compiles to until it is
//!   discarded ([`BranchPatches`]);
//! - a **scene record** ([`SceneRecord`], keyed by its body's cid) is one
//!   document compiled, shared by every branch and release whose document did
//!   not change, its meta hoisted from its body ([`SceneMetaHoist`]), its
//!   schema ([`DocumentSchema`]) from the field components among it. A
//!   compiled scene carries no time, so one commit compiles to the same
//!   scene records on every machine; the package and release records keep
//!   their `created` ([`Provenance`]) and name the git commit compiled
//!   ([`SourceCommit`], marked dirty where the package's directory held
//!   changes).
//!
//! A package uses another through a [`Dependency`], by address, by path or
//! both, and names its documents through the dependency's prefix, only by a
//! name it [`Exports`]. The compile resolves each dependency first
//! ([`PackageResolver`]) and pins the record it read on the package record:
//! a version requirement to a release, the public repo's first and then the
//! package's space where it holds a credential, `#branch` to a branch's
//! package record, a path to the package compiled beside it. A release whose
//! scenes hold a type this binary reflects differently ([`TypeSchemas`]) is
//! passed over. A pinned release is re-read every compile, refused naming both cids where it was rewritten,
//! and moved only by an explicit update, the release pins committed beside
//! the entry in `derived/dependencies.json` ([`PackageCompiler::PINS`]), so a
//! fresh clone compiles against what its author's did and the compile
//! rewrites the file only where a pin moves; a branch, whose earlier record
//! no repo keeps, is pinned again each compile. A runtime reads every pin
//! verified ([`PackageLoader::dependency`]), so a branch moved since the
//! compile is refused rather than run beside what the compile read of it.
//! What the package's documents name of a dependency is read from its
//! records alone, never a body: a document's scene record for the props
//! check and its load set, which the dependent's own sets take whole, so a
//! dependency's change rewrites the package record and recompiles nothing.
//!
//! A derivation the entry declares names its output folder
//! ([`DerivedFolder`]), so a document names a file it makes before it exists,
//! a warning until then ([`MissingDerivedFiles`]), and what its manifest lists
//! is a file of the package however the workspace's `.gitignore` leaves it
//! out, which a dependent names through its exports.
//!
//! The package meta checks what one document cannot: every instance's props
//! complete against its target's [`DocumentSchema`] (a schema named by document
//! resolving, none naming itself through required fields alone), every
//! `$prop` read is declared, and no document instantiates itself. Each load
//! set carries its members' requirements ([`LoadSet::requires`]) and the
//! eagerest runtime they need in a tab ([`LoadSet::need`], hoisted from each
//! scene's [`RuntimeNeed`]).
//!
//! The runtimes a package ships ([`ExportRuntimes`]) are written with their
//! crates, each declared runtime's features expanded through the compiling
//! binary's registration ([`PackageCompiler::with_registration`]), and their
//! builds are files of the package however its ignores leave `runtime/` out.
//! The one its entry runs on per platform ([`EntryRuntimes`]) is the first
//! meeting the entry's requirement among its own, then each direct
//! dependency's in declaration order, a
//! [`runtime_priority`](Dependency::runtime_priority) dependency first; a
//! platform whose every runtime is known to fall short refuses the compile,
//! and one the compile cannot expand is taken unverified. The store a tab
//! keeps its user's records in ([`EntryUserStore`]) is read off the entry for
//! that runtime. A patched scene
//! is checked too, an instance its patches leave failing a warning rather
//! than a refusal, since the patches are the user's version. What the
//! compile could not do without refusing (a runtime declared and never
//! built, pins it could not write, a patch whose source moved, one of those
//! reaching its entity by a counted key the move can have renumbered, or a
//! patch whose target is gone) lands on the package record as
//! [`CompileWarnings`],
//! which `beet check` reports.
//!
//! Two verbs follow a compile ([`PackageReleaser`]). *Release* freezes a
//! package record in the package's space, so a release may stay private, at
//! the version its changes require: what a dependent can rely on
//! ([`PackageSurface`]) compares with the newest release's, each change a
//! fix, an addition or a break ([`SurfaceDiff`]), and the version is the
//! newest's next for the highest of them or the declared one where that is
//! higher ([`ReleaseBasis`]).
//! *Publish* copies a release to the account's public repo byte for byte with
//! every scene and blob it names, so the copy's cid is the space's and the two
//! agree exactly when their cids do; asked to, it also writes the account's
//! [`HomeRecord`]. A release refuses a `#branch` dependency and a publish a
//! dependency on a release that is not itself published. A release is
//! verified by compiling its commit afresh and comparing the content
//! ([`PackageContent`]), every file, scene and component by cid with the
//! records' own times, sources and versions set aside.
//!
//! [`PackageCompiler`] writes into the package's space under a source
//! directory's `.beet/pds/`, the layout [`EmulatorPds`] keeps, so a source
//! directory's compiled form reads exactly as a hosted one does. `beet
//! compile`, `beet release`, `beet publish` and `beet verify` are the verbs.
//!
//! A compile is also the source directory's push to its branch, and `beet
//! pull` the way back ([`SourceSync`]): a structured file the entry names in
//! [`AutomergeFiles`] is held in the branch as an Automerge document, applied
//! as a change on the heads the directory last synced at, so edits made in
//! the branch from elsewhere merge, and a pull refuses over a file changed
//! since the last sync ([`DirtySource`]).
//!
//! A document is read whole to be parsed, and any other file never is: it is
//! hashed as it is indexed, then copied under that cid from the source to the
//! space, or from the space to the source, a part at a time. A document takes
//! many times its size to compile, what its parser says
//! ([`DocParser::memory`]), so one this process has no memory for fails the
//! compile by name before it is parsed ([`DocumentTooLarge`]).
//!
//! ```mermaid
//! flowchart TD
//!     files[the package's files] --> resolve_deps[each dependency resolved and pinned]
//!     resolve_deps --> lower[each document lowered by its parser]
//!     lower --> resolve[every DocPath resolved: own, exported or a prelude's]
//!     resolve --> skeleton[its skeleton in a compile world]
//!     skeleton --> scene[scene meta hoisted: a scene record]
//!     scene --> package[package meta: props, cycles, load sets]
//!     package --> records[branch record and package record]
//!     records --> release[release: the package record frozen in the space]
//!     release --> publish[publish: the release copied to the public repo]
//! ```
// the record family is `beet_core`'s, named by the docs above
#[cfg(doc)]
use crate::prelude::*;
#[cfg(doc)]
use beet_core::prelude::*;
#[cfg(doc)]
use beet_net::prelude::*;
mod account_check;
mod collection_check;
mod derived_files;
mod document;
mod document_scripts;
mod document_set;
mod entry_user_store;
mod former_package;
mod git_ignore;
mod package_compiler;
mod package_content;
mod package_derivation;
mod package_meta;
mod package_releaser;
mod package_resolver;
mod package_surface;
mod release_basis;
mod schema_defs;
mod source_sync;
mod space_writer;
mod surface_diff;
use derived_files::*;
use document::*;
use document_scripts::*;
use document_set::*;
pub use former_package::*;
pub use git_ignore::*;
pub use package_compiler::*;
pub use package_content::*;
use package_derivation::*;
pub use package_releaser::*;
#[cfg(all(test, feature = "bsx"))]
pub(crate) use package_resolver::test as dependency_fixtures;
pub use package_resolver::*;
pub use package_surface::*;
pub use release_basis::*;
pub use source_sync::*;
pub use space_writer::*;
pub use surface_diff::*;
