//! Post-build validation: the "type-checked feeling" for a no-code site.
//!
//! A compiler never sees a markup site, so three classes of mistake that Rust
//! would catch slip through to a blank page or a dead link. [`render_diagnostics`]
//! recovers them by walking a built render tree against the live route set and
//! [`RuleSet`], emitting a [`Diagnostic`] for each:
//!
//! - an **unknown uppercase tag** (`<Foo/>`) resolving to no component, resource,
//!   template or tag-resolver — surfaced as the [`TemplateError`] the build rides,
//!   or as a literal uppercase [`Element`] that slipped through;
//! - a **broken internal href** (`href="/.."`) with no matching route, the
//!   one check a link gets;
//! - an **unknown class** with no matching selector in the [`RuleSet`].
//!
//! Beside them [`CheckReport::check_routes`] checks each page's [`DocMeta`]
//! against the [`DocMetaRules`], a [`DocMeta`](DiagnosticKind::DocMeta)
//! diagnostic per violation.
//!
//! Each check's severity is configurable through the [`RenderDiagnostics`]
//! resource (a site patches it like `RuntimeConfig`). The error-level diagnostics
//! gate `beet check` and `export-pdf`.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;
use bevy::reflect::TypeRegistry;

/// The severity of a render [`Diagnostic`], also the per-check configuration in
/// [`RenderDiagnostics`]: a check set to [`Off`](Self::Off) emits nothing.
#[derive(
	Debug,
	Default,
	Clone,
	Copy,
	PartialEq,
	Eq,
	Hash,
	Reflect,
	PartialOrd,
	Ord,
	Serialize,
)]
pub enum DiagnosticSeverity {
	/// The check is disabled and emits no diagnostic.
	Off,
	/// A warning: logged, but does not fail a gated entry point.
	Warn,
	/// An error: logged and fails `beet check` with a non-zero exit.
	#[default]
	Error,
}

/// Which check produced a [`Diagnostic`], so a consumer can group or re-route
/// by kind independent of the configured [`DiagnosticSeverity`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect, Serialize)]
pub enum DiagnosticKind {
	/// A tag, a spread or a scene body's key resolving to no
	/// component/resource/template/tag-resolver ([`Unregistered`]), incl a
	/// build [`TemplateError`].
	Unregistered,
	/// An action answering a request that nothing names a path for, ie a bare
	/// `<ServePackage/>` where a `<Route path="package" {ServePackage}/>` was
	/// meant ([`RouteTreeBuilder::unmounted`]).
	UnmountedAction,
	/// An internal `href="/.."` with no matching route in the route tree.
	BrokenHref,
	/// A url a standard.site document was ever published at, as the site's
	/// derived index remembers it, that neither routes nor redirects: a
	/// reader holding it, or an announcement's card as the AppView first
	/// indexed it, finds nothing.
	DeadPublishedUrl,
	/// A `class`/[`Classes`] token with no matching selector in the [`RuleSet`].
	UnknownClass,
	/// A derived file the document declares, or an output it lists, absent
	/// from its store, or a file of an output folder a document names
	/// before it is made ([`MissingDerivedFiles`]).
	MissingDerivedFile,
	/// A derived file the document declares whose sources changed or whose ttl
	/// ran out: it still serves, but no longer says what its sources do.
	StaleDerivedFile,
	/// A derived file only its verb writes
	/// ([`Derivation::written_by`](beet_net::prelude::Derivation::written_by))
	/// absent from its store: the verb has not run yet, and the site serves
	/// without it.
	UnwrittenDerivedFile,
	/// A page's [`DocMeta`] breaking the [`DocMetaRules`].
	DocMeta,
	/// A branch's patch whose document's source changed under it since it
	/// was made, until the patch is discarded
	/// ([`CompileWarning::MovedPatch`](beet_core::prelude::CompileWarning::MovedPatch)).
	MovedPatch,
	/// A moved patch reaching its entity through a key markup counted, which
	/// the source change can have renumbered onto a sibling
	/// ([`CompileWarning::PositionalPatch`](beet_core::prelude::CompileWarning::PositionalPatch)).
	PositionalPatch,
	/// A branch's patch whose target is gone from its scene, kept until the
	/// target returns
	/// ([`CompileWarning::OrphanedPatch`](beet_core::prelude::CompileWarning::OrphanedPatch)).
	OrphanedPatch,
	/// An instance a branch's patches leave failing, its props refused by the
	/// schema as the patches left it
	/// ([`CompileWarning::FailingInstance`](beet_core::prelude::CompileWarning::FailingInstance)).
	FailingInstance,
	/// A document that failed to compile, its page showing its last version that
	/// did and why it is out of date, or the refusal alone
	/// ([`CompileWarning::FailedDocument`](beet_core::prelude::CompileWarning::FailedDocument)).
	FailedDocument,
	/// The count of patches the branch keeps
	/// ([`KeptPatches`](beet_core::prelude::KeptPatches)), which travel by
	/// sync and never by git, so an author sees what a fresh clone of the
	/// sources would lack.
	KeptPatches,
	/// Anything else the package's compile could not do and recorded on its
	/// package record ([`CompileWarnings`](beet_core::prelude::CompileWarnings)):
	/// a runtime declared but never built, dependency pins it could not write.
	CompileWarning,
	/// The package's next release breaks from its newest one, so a dependent
	/// requiring that one by caret is left behind, which an author may not
	/// have meant.
	BreakingRelease,
	/// A collection granting a verb to a `role:` the package's account has
	/// none of, so nobody holds it by that.
	UnknownRole,
	/// A folder with a store of its own that is not backed up, or an earlier
	/// backup of one, since the package's space would let in somebody the
	/// folder refuses ([`BackupReaders`](beet_net::prelude::BackupReaders)).
	RefusedBackup,
	/// Saved entries of a list kept on this machine that no longer fit its
	/// fields ([`PackageEntries`](beet_scene::prelude::PackageEntries)).
	EntriesLeft,
	/// What a check a plugin adds found wrong with the package
	/// ([`PackageCheck`]).
	PackageCheck,
	/// What a check a plugin adds says of a page ([`PageCheck`]).
	PageCheck,
	/// Two stored types naming one def id, so the binary cannot name either
	/// in a scene body ([`DefIds`](beet_core::prelude::DefIds)). Always an
	/// [`Error`](DiagnosticSeverity::Error), since no site can serve around it.
	MalformedRegistry,
}

impl From<&CompileWarning> for DiagnosticKind {
	fn from(warning: &CompileWarning) -> Self {
		match warning {
			CompileWarning::MovedPatch { .. } => Self::MovedPatch,
			CompileWarning::PositionalPatch { .. } => Self::PositionalPatch,
			CompileWarning::OrphanedPatch { .. } => Self::OrphanedPatch,
			CompileWarning::FailingInstance { .. } => Self::FailingInstance,
			CompileWarning::FailedDocument { .. } => Self::FailedDocument,
			_ => Self::CompileWarning,
		}
	}
}

/// Configures the [`DiagnosticSeverity`] of each check `beet check` runs,
/// overridable by a site like
/// [`RuntimeConfig`](beet_core::prelude::RuntimeConfig) (it is a reflected
/// resource, patchable from markup).
///
/// Defaults recover the typed-build guarantees: an unknown tag, a route
/// mounted at no path, a broken internal href and a published url that no longer routes or redirects are
/// hard [`Error`](DiagnosticSeverity::Error)s, while an unknown class is
/// a [`Warn`](DiagnosticSeverity::Warn) (a one-off marker class with no rule is sometimes
/// intentional; classes carry no rule-existence guarantee even in Rust). A
/// missing derived file is a warning, as a stale one is: whether it exists is
/// a freshness question the next `<Derive/>` answers, which a fresh checkout
/// has not run yet, and one only its verb writes is a warning when missing,
/// since the verb not having run yet is no fault. A
/// discovered file that could not be served is an error, since the site serves
/// without it too, and metadata breaking the [`DocMetaRules`] is an error,
/// since it would fail to syndicate. An edit whose source moved under it is
/// a warning, since the edit is the user's choice and still serves, as is one
/// of those reaching its entity by a counted key, which may now land on a
/// neighbor, and so is
/// an instance an edit leaves failing, which renders its refusal in its place while
/// a rename of a field and its instances is under way. A document that fails
/// to compile is an error, though its siblings serve. The patches a branch
/// keeps are counted as a warning, since a fresh clone of the sources lacks
/// them until they sync. What a compile could not do is a warning: the
/// package serves, short of what the warning names. A release that would
/// break from the one before it is a warning, since it is the author's to
/// make, and so is a grant to a role the package's account lacks, since the
/// role may yet be made, and a folder that is not backed up for who would read
/// it, since the folder serves. What a plugin's own check finds is an error.
#[derive(Debug, Clone, Resource, Reflect)]
#[reflect(Resource, Default)]
pub struct RenderDiagnostics {
	/// A tag, spread or body key resolving to nothing. Default [`Error`](DiagnosticSeverity::Error).
	pub unregistered: DiagnosticSeverity,
	/// An action answering at no path. Default [`Error`](DiagnosticSeverity::Error).
	pub unmounted_action: DiagnosticSeverity,
	/// An internal href with no matching route. Default [`Error`](DiagnosticSeverity::Error).
	pub broken_href: DiagnosticSeverity,
	/// A url ever published that neither routes nor redirects. Default [`Error`](DiagnosticSeverity::Error).
	pub dead_published_url: DiagnosticSeverity,
	/// A class with no matching selector. Default [`Warn`](DiagnosticSeverity::Warn).
	pub unknown_class: DiagnosticSeverity,
	/// A declared derived file that is absent. Default [`Warn`](DiagnosticSeverity::Warn).
	pub missing_derived_file: DiagnosticSeverity,
	/// A declared derived file that is stale. Default [`Warn`](DiagnosticSeverity::Warn).
	pub stale_derived_file: DiagnosticSeverity,
	/// A derived file only its verb writes that is absent. Default [`Warn`](DiagnosticSeverity::Warn).
	pub unwritten_derived_file: DiagnosticSeverity,
	/// A page's metadata breaking the rules. Default [`Error`](DiagnosticSeverity::Error).
	pub doc_meta: DiagnosticSeverity,
	/// A patch whose source moved under it. Default [`Warn`](DiagnosticSeverity::Warn).
	pub moved_patch: DiagnosticSeverity,
	/// A moved patch reaching its entity by a counted key. Default [`Warn`](DiagnosticSeverity::Warn).
	pub positional_patch: DiagnosticSeverity,
	/// A patch whose target is gone. Default [`Warn`](DiagnosticSeverity::Warn).
	pub orphaned_patch: DiagnosticSeverity,
	/// An instance a branch's patches leave failing. Default [`Warn`](DiagnosticSeverity::Warn).
	pub failing_instance: DiagnosticSeverity,
	/// A document that failed to compile. Default [`Error`](DiagnosticSeverity::Error).
	pub failed_document: DiagnosticSeverity,
	/// The count of patches the branch keeps. Default [`Warn`](DiagnosticSeverity::Warn).
	pub kept_patches: DiagnosticSeverity,
	/// What the package's compile could not do. Default [`Warn`](DiagnosticSeverity::Warn).
	pub compile_warning: DiagnosticSeverity,
	/// A next release breaking from the newest. Default [`Warn`](DiagnosticSeverity::Warn).
	pub breaking_release: DiagnosticSeverity,
	/// A grant to a role the package's account lacks. Default [`Warn`](DiagnosticSeverity::Warn).
	pub unknown_role: DiagnosticSeverity,
	/// A folder not backed up, for who would read it. Default [`Warn`](DiagnosticSeverity::Warn).
	pub refused_backup: DiagnosticSeverity,
	/// Saved entries a list's fields leave behind. Default [`Warn`](DiagnosticSeverity::Warn).
	pub entries_left: DiagnosticSeverity,
	/// What a plugin's check found. Default [`Error`](DiagnosticSeverity::Error).
	pub package_check: DiagnosticSeverity,
	/// What a plugin's check says of a page. Default [`Warn`](DiagnosticSeverity::Warn).
	pub page_check: DiagnosticSeverity,
}

impl Default for RenderDiagnostics {
	fn default() -> Self {
		Self {
			unregistered: DiagnosticSeverity::Error,
			unmounted_action: DiagnosticSeverity::Error,
			broken_href: DiagnosticSeverity::Error,
			dead_published_url: DiagnosticSeverity::Error,
			unknown_class: DiagnosticSeverity::Warn,
			missing_derived_file: DiagnosticSeverity::Warn,
			stale_derived_file: DiagnosticSeverity::Warn,
			unwritten_derived_file: DiagnosticSeverity::Warn,
			doc_meta: DiagnosticSeverity::Error,
			moved_patch: DiagnosticSeverity::Warn,
			positional_patch: DiagnosticSeverity::Warn,
			orphaned_patch: DiagnosticSeverity::Warn,
			failing_instance: DiagnosticSeverity::Warn,
			failed_document: DiagnosticSeverity::Error,
			kept_patches: DiagnosticSeverity::Warn,
			compile_warning: DiagnosticSeverity::Warn,
			breaking_release: DiagnosticSeverity::Warn,
			unknown_role: DiagnosticSeverity::Warn,
			refused_backup: DiagnosticSeverity::Warn,
			entries_left: DiagnosticSeverity::Warn,
			package_check: DiagnosticSeverity::Error,
			page_check: DiagnosticSeverity::Warn,
		}
	}
}

impl RenderDiagnostics {
	/// The configured [`DiagnosticSeverity`] for a [`DiagnosticKind`].
	pub fn severity(&self, kind: DiagnosticKind) -> DiagnosticSeverity {
		match kind {
			DiagnosticKind::Unregistered => self.unregistered,
			DiagnosticKind::UnmountedAction => self.unmounted_action,
			DiagnosticKind::BrokenHref => self.broken_href,
			DiagnosticKind::DeadPublishedUrl => self.dead_published_url,
			DiagnosticKind::UnknownClass => self.unknown_class,
			DiagnosticKind::MissingDerivedFile => self.missing_derived_file,
			DiagnosticKind::StaleDerivedFile => self.stale_derived_file,
			DiagnosticKind::UnwrittenDerivedFile => self.unwritten_derived_file,
			DiagnosticKind::DocMeta => self.doc_meta,
			DiagnosticKind::MovedPatch => self.moved_patch,
			DiagnosticKind::PositionalPatch => self.positional_patch,
			DiagnosticKind::OrphanedPatch => self.orphaned_patch,
			DiagnosticKind::FailingInstance => self.failing_instance,
			DiagnosticKind::FailedDocument => self.failed_document,
			DiagnosticKind::KeptPatches => self.kept_patches,
			DiagnosticKind::CompileWarning => self.compile_warning,
			DiagnosticKind::BreakingRelease => self.breaking_release,
			DiagnosticKind::UnknownRole => self.unknown_role,
			DiagnosticKind::RefusedBackup => self.refused_backup,
			DiagnosticKind::EntriesLeft => self.entries_left,
			DiagnosticKind::PackageCheck => self.package_check,
			DiagnosticKind::PageCheck => self.page_check,
			DiagnosticKind::MalformedRegistry => DiagnosticSeverity::Error,
		}
	}
}

/// A single problem found by [`render_diagnostics`]: its [`DiagnosticKind`], the
/// resolved [`DiagnosticSeverity`], a human message, where it was written when its
/// document's format says, and the originating route path when known (the
/// entry-point drivers set it per route).
///
/// Serialized as `beet check --accept=application/json` answers each one,
/// its position the `path:line:col` a person reads:
///
/// ```json
/// {"kind":"BrokenHref","severity":"Error","message":"..","position":"routes/index.md:3:5","route":"recipes"}
/// ```
#[derive(Debug, Clone, Get, Reflect, Serialize)]
pub struct Diagnostic {
	/// The check that produced this diagnostic.
	pub kind: DiagnosticKind,
	/// The resolved severity (always [`Warn`](DiagnosticSeverity::Warn) or
	/// [`Error`](DiagnosticSeverity::Error); an [`Off`](DiagnosticSeverity::Off) check emits nothing).
	pub severity: DiagnosticSeverity,
	/// A concise, author-facing description of the problem.
	pub message: String,
	/// Where the entity it is of was written, `routes/index.md:3:5`.
	pub position: Option<SourcePosition>,
	/// The route path this was found on, set by the per-route drivers.
	pub route: Option<FwdPath>,
}

impl Diagnostic {
	/// A diagnostic with no route context (the drivers attach it via
	/// [`Self::with_route`]).
	pub fn new(
		kind: DiagnosticKind,
		severity: DiagnosticSeverity,
		message: String,
	) -> Self {
		Self {
			kind,
			severity,
			message,
			position: None,
			route: None,
		}
	}

	/// Declare where what it is of was written, if anything says.
	pub fn with_position(mut self, position: Option<SourcePosition>) -> Self {
		self.position = position;
		self
	}

	/// The [`Unregistered`](DiagnosticKind::Unregistered) diagnostic for one
	/// component a loader held unresolved, by the name its source wrote.
	///
	/// The loader warns and builds on, so the whole document loads in every
	/// binary; this is the other half of that bargain, raised by a pass whose
	/// binary registers what its features have, where a held component means
	/// a typo or a feature left out. A type only a browser or a Worker acts on
	/// is registered natively too, a declaration that lands nothing there, ie
	/// [`IndexedDbStore`].
	///
	/// It says which it is as far as `registry`, and `binary`'s knowledge of
	/// its other builds, can tell ([`UnregisteredReport::message`]).
	pub fn unregistered(
		registry: &TypeRegistry,
		binary: Option<&CrateRegistration>,
		name: &str,
		severity: DiagnosticSeverity,
	) -> Self {
		Self::new(
			DiagnosticKind::Unregistered,
			severity,
			UnregisteredReport::message(registry, binary, name),
		)
	}

	/// Tag this diagnostic with the route it was found on.
	pub fn with_route(mut self, route: FwdPath) -> Self {
		self.route = Some(route);
		self
	}

	/// Whether this is an [`Error`](DiagnosticSeverity::Error)-level diagnostic, ie one that
	/// gates `beet check`.
	pub fn is_error(&self) -> bool {
		self.severity == DiagnosticSeverity::Error
	}

	/// Where it was found, `[/route] path:line:col`, less whatever is unknown,
	/// `None` where nothing is.
	pub fn place(&self) -> Option<String> {
		let route = self
			.route
			.as_ref()
			.map(|route| format!("[{}]", route.with_leading_slash()));
		let position = self.position.as_ref().map(ToString::to_string);
		let place = route
			.into_iter()
			.chain(position)
			.collect::<Vec<_>>()
			.join(" ");
		(!place.is_empty()).then_some(place)
	}
}

/// One problem and every [`Diagnostic`] that says it, in the order found: what
/// has one cause, ie a feature the build leaves out, reads as one thing to mend
/// however many files it shows in.
#[derive(Debug, Clone)]
pub struct Problem<'a>(Vec<&'a Diagnostic>);

impl<'a> Problem<'a> {
	/// The problems `diagnostics` are of, those of one kind, severity and
	/// message being one.
	pub fn of(
		diagnostics: impl IntoIterator<Item = &'a Diagnostic>,
	) -> Vec<Self> {
		let mut problems = Vec::<Self>::new();
		let mut indices = HashMap::<_, usize>::default();
		for diagnostic in diagnostics {
			let index = *indices
				.entry((
					diagnostic.kind,
					diagnostic.severity,
					diagnostic.message.as_str(),
				))
				.or_insert(problems.len());
			match problems.get_mut(index) {
				Some(problem) => problem.0.push(diagnostic),
				None => problems.push(Self(vec![diagnostic])),
			}
		}
		problems
	}

	/// How severe it is.
	pub fn severity(&self) -> DiagnosticSeverity { self.0[0].severity }

	/// It on one line, its place first where it is in one alone.
	pub fn heading(&self) -> String {
		match self.0.as_slice() {
			[only] => only.to_string(),
			several => several[0].message.clone(),
		}
	}

	/// Each place it is in, none where the heading says the one it has.
	pub fn places(&self) -> Vec<String> {
		match self.0.as_slice() {
			[_] => Vec::new(),
			several => several
				.iter()
				.filter_map(|diagnostic| diagnostic.place())
				.collect(),
		}
	}

	/// Log it at the level matching its [`DiagnosticSeverity`].
	pub fn log(&self) {
		match self.severity() {
			DiagnosticSeverity::Error => error!("{self}"),
			DiagnosticSeverity::Warn => warn!("{self}"),
			DiagnosticSeverity::Off => {}
		}
	}
}

/// The [`heading`](Self::heading), then each of the [`places`](Self::places) on
/// a line of its own.
impl core::fmt::Display for Problem<'_> {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(&self.heading())?;
		for place in self.places() {
			write!(f, "\n  {place}")?;
		}
		Ok(())
	}
}

/// `[/route] path:line:col: message`, less whatever is unknown.
impl core::fmt::Display for Diagnostic {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		if let Some(place) = self.place() {
			f.write_str(&place)?;
			f.write_str(match self.position {
				Some(_) => ": ",
				None => " ",
			})?;
		}
		f.write_str(&self.message)
	}
}

/// Run the three render checks over the built tree rooted at `root`, returning a
/// [`Diagnostic`] per problem whose check is not [`Off`](DiagnosticSeverity::Off).
///
/// Walks the [`Element`]/[`Attribute`]/[`Classes`] tree with [`DiagnosticsQuery`]
/// (a [`SystemParam`], not ad-hoc world poking), validating internal hrefs
/// against `route_tree` and classes against `rule_set`. Any [`TemplateError`] or
/// [`Unregistered`] on the tree folds in as an
/// [`Unregistered`](DiagnosticKind::Unregistered) error, one per name, so a
/// no-code author sees the build failure loudly rather than as a blank page.
pub(crate) fn render_diagnostics(
	world: &mut World,
	root: Entity,
	route_tree: &RouteTree,
	rule_set: &RuleSet,
	config: &RenderDiagnostics,
) -> Vec<Diagnostic> {
	world.with_state::<DiagnosticsQuery, _>(|query| {
		query.collect(root, route_tree, rule_set, config)
	})
}

/// The render-tree traversal backing [`render_diagnostics`]: every [`Element`]
/// (with its attributes/classes) plus any [`TemplateError`] or
/// [`Unregistered`] reachable from a render root.
#[derive(SystemParam)]
pub(super) struct DiagnosticsQuery<'w, 's> {
	elements: ElementQuery<'w, 's>,
	errors: Query<'w, 's, &'static TemplateError>,
	unregistered: UnregisteredQuery<'w, 's>,
	children: Query<'w, 's, &'static Children>,
	sources: SourceQuery<'w, 's>,
	packages: LinkedPackageQuery<'w, 's>,
	types: Res<'w, AppTypeRegistry>,
	binaries: Query<'w, 's, &'static CrateRegistration>,
}

impl DiagnosticsQuery<'_, '_> {
	/// Collect every diagnostic under `root` (see [`render_diagnostics`]).
	pub fn collect(
		&self,
		root: Entity,
		route_tree: &RouteTree,
		rule_set: &RuleSet,
		config: &RenderDiagnostics,
	) -> Vec<Diagnostic> {
		let mut out = Vec::new();
		// a build failure rides `TemplateError` and an unresolvable component
		// rides `Unregistered`; fold every one reachable from the root in as
		// an unregistered error so neither is silently dropped.
		self.collect_build_errors(root, config, &mut out);
		// then the per-element href/class/literal-uppercase-tag checks, in
		// document order. An inline `<svg>` (a rendered diagram) is skipped
		// whole: a picture's classes are its renderer's, styled by nothing
		// beet declares.
		let mut stack = vec![root];
		while let Some(entity) = stack.pop() {
			if let Ok(el) = self.elements.get(entity) {
				if el.tag() == "svg" {
					continue;
				}
				self.check_element(&el, route_tree, rule_set, config, &mut out);
			}
			if let Ok(children) = self.children.get(entity) {
				stack.extend(children.iter().rev());
			}
		}
		out
	}

	/// Fold every [`TemplateError`] and [`Unregistered`] in `root`'s subtree
	/// into an [`Unregistered`](DiagnosticKind::Unregistered) error: the
	/// surfacing path for a build that bailed, and for one whose tag or spread
	/// resolved to nothing and was held instead. One that bailed on a derived
	/// file not made yet is a
	/// [`MissingDerivedFile`](DiagnosticKind::MissingDerivedFile) instead, as
	/// it is to a compile.
	fn collect_build_errors(
		&self,
		root: Entity,
		config: &RenderDiagnostics,
		out: &mut Vec<Diagnostic>,
	) {
		let mut stack = vec![root];
		while let Some(entity) = stack.pop() {
			if let Ok(error) = self.errors.get(entity) {
				let (kind, message) = match self.underived(entity, error) {
					Some(path) => (
						DiagnosticKind::MissingDerivedFile,
						format!(
							"names `{path}`, a derived file not made yet: \
							 `<Derive/>` makes it"
						),
					),
					None => (
						DiagnosticKind::Unregistered,
						format!("template build error: {}", error.error),
					),
				};
				out.push(
					Diagnostic::new(kind, config.severity(kind), message)
						.with_position(self.sources.position(entity)),
				);
			}
			if let Ok(children) = self.children.get(entity) {
				stack.extend(children.iter());
			}
		}
		let severity = config.severity(DiagnosticKind::Unregistered);
		if severity != DiagnosticSeverity::Off {
			out.extend(self.unregistered(root, severity));
		}
		out.retain(|diagnostic| diagnostic.severity != DiagnosticSeverity::Off);
	}

	/// The file `error` found missing at `entity`, where a derivation of the
	/// package writes into the folder holding it.
	fn underived(
		&self,
		entity: Entity,
		error: &TemplateError,
	) -> Option<FwdPath> {
		let missing = CloneError::find::<MissingDocument>(&error.error)?;
		self.packages
			.get(entity)
			.ok()?
			.package()
			.body()
			.try_get::<DerivedFolders>()
			.ok()??
			.holding(&missing.path)
			.next()?;
		missing.path.clone().xmap(Some)
	}

	/// One diagnostic per component held [`Unregistered`] under `root`.
	pub fn unregistered(
		&self,
		root: Entity,
		severity: DiagnosticSeverity,
	) -> Vec<Diagnostic> {
		let registry = self.types.read();
		let binary = self.binary();
		self.unregistered
			.collect(root)
			.into_iter()
			.flat_map(|(entity, unregistered)| {
				let position = self.sources.position(entity);
				unregistered
					.keys()
					.map(|name| {
						Diagnostic::unregistered(
							&registry, binary, name, severity,
						)
						.with_position(position.clone())
					})
					.collect::<Vec<_>>()
			})
			.collect()
	}

	/// The binary this runs in, where it registers itself.
	fn binary(&self) -> Option<&CrateRegistration> {
		self.binaries
			.iter()
			.find(|registration| registration.skip_prefix())
	}

	/// Run the per-element checks (literal uppercase tag, internal href, classes).
	fn check_element(
		&self,
		el: &ElementView,
		route_tree: &RouteTree,
		rule_set: &RuleSet,
		config: &RenderDiagnostics,
		out: &mut Vec<Diagnostic>,
	) {
		let position = || self.sources.position(el.entity);
		// an uppercase tag that survived as a literal element resolved to nothing.
		let tag_severity = config.severity(DiagnosticKind::Unregistered);
		if tag_severity != DiagnosticSeverity::Off && is_uppercase_tag(el.tag())
		{
			out.push(
				Diagnostic::unregistered(
					&self.types.read(),
					self.binary(),
					el.tag(),
					tag_severity,
				)
				.with_position(position()),
			);
		}

		// an internal href (`/..`) must resolve to a route; external/anchor hrefs
		// are skipped.
		let href_severity = config.severity(DiagnosticKind::BrokenHref);
		if href_severity != DiagnosticSeverity::Off
			&& let Some(href) = el
				.attribute("href")
				.and_then(|attr| attr.value.as_str().ok())
			&& let Some(segments) = internal_href_segments(href)
			&& route_tree.find(&segments).is_none()
		{
			out.push(
				Diagnostic::new(
					DiagnosticKind::BrokenHref,
					href_severity,
					format!(
						"broken internal link `href=\"{href}\"`: no matching route"
					),
				)
				.with_position(position()),
			);
		}

		// each class token must match a selector in the live rule set, except the
		// framework-emitted syntax-highlight classes: the `hl-<capture>` token spans
		// and the code-fence language hint on a `<code>` element (eg `rust`, `sh`).
		// The highlighter emits them; they may legitimately have no style rule
		// (a token falls back to the default text color), and would otherwise warn
		// on every code block of every page.
		let class_severity = config.severity(DiagnosticKind::UnknownClass);
		if class_severity != DiagnosticSeverity::Off {
			let in_code = el.tag() == "code";
			for class in el.iter_classes() {
				if in_code || class.starts_with("hl-") {
					continue;
				}
				if !rule_set_has_class(rule_set, &class) {
					out.push(
						Diagnostic::new(
							DiagnosticKind::UnknownClass,
							class_severity,
							format!(
								"unknown class `{class}`: no matching style rule"
							),
						)
						.with_position(position()),
					);
				}
			}
		}
	}
}

/// Whether a tag resolves by name (a component/resource/template) rather than as
/// an HTML element: a capitalized tag, or a `path::to::X` whose final segment is
/// capitalized. Mirrors the BSX resolver's `is_uppercase_tag`.
fn is_uppercase_tag(tag: &str) -> bool {
	tag.rsplit("::")
		.next()
		.unwrap_or(tag)
		.starts_with(|ch: char| ch.is_uppercase())
}

/// The `/`-split segments of an *internal* href worth route-checking, or `None`
/// for an href to skip: an external scheme (`http(s)://`, `mailto:`, `tel:`, ..),
/// a fragment (`#anchor`), a protocol-relative (`//host`) or a non-rooted
/// relative href. A bare `/` yields the empty-segment root.
fn internal_href_segments(href: &str) -> Option<Vec<SmolStr>> {
	let href = href.trim();
	// only rooted, non-protocol-relative hrefs are internal links.
	if !href.starts_with('/') || href.starts_with("//") {
		return None;
	}
	// drop any query/fragment before matching the path.
	let path = href
		.split(['?', '#'])
		.next()
		.unwrap_or(href)
		.trim_start_matches('/')
		.trim_end_matches('/');
	if path.is_empty() {
		return Some(Vec::new());
	}
	path.split('/')
		.map(SmolStr::from)
		.collect::<Vec<_>>()
		.xmap(Some)
}

/// Whether the [`RuleSet`] carries any selector matching the class `name`,
/// scanning every rule (incl the `:root` default) for a [`Class`](Selector::Class)
/// branch naming it.
fn rule_set_has_class(rule_set: &RuleSet, name: &str) -> bool {
	rule_set_classes(rule_set).any(|class| class == name)
}

/// Every class name a selector in the [`RuleSet`] references (incl the `:root`
/// default), read by the unknown-class check ([`rule_set_has_class`]). Names
/// repeat across rules.
fn rule_set_classes(rule_set: &RuleSet) -> impl Iterator<Item = &str> {
	rule_set
		.iter()
		.flat_map(|rule| selector_classes(rule.selector()))
}

/// Every [`Class`](Selector::Class) name within a [`Selector`], recursing through
/// the `AnyOf`/`AllOf`/`Not`/`Descendant`/`Child` combinators.
fn selector_classes(selector: &Selector) -> Vec<&str> {
	match selector {
		Selector::Class(class) => vec![class.as_str()],
		Selector::AnyOf(parts) | Selector::AllOf(parts) => parts
			.iter()
			.flat_map(|part| selector_classes(part))
			.collect(),
		Selector::Not(inner) => selector_classes(inner),
		Selector::Descendant {
			ancestor: left,
			descendant: right,
		}
		| Selector::Child {
			parent: left,
			child: right,
		} => selector_classes(left)
			.into_iter()
			.chain(selector_classes(right))
			.collect(),
		_ => Vec::new(),
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A world with the substrate + a `RuleSet` carrying a single `.page` rule,
	/// and a route tree exposing `/` and `/about`.
	fn diagnostics_world() -> World { (ScenePlugin, RecordPlugin).into_world() }

	/// A `RuleSet` with one `.page` class rule, the "known class" fixture.
	fn rule_set() -> RuleSet {
		RuleSet::default().with_rule(Rule::class("page"))
	}

	/// A route tree exposing `/` (home) and `/about`, the "known route" fixture.
	fn route_tree() -> RouteTree {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn((Router, children![
				render_action::fixed_func_route("", || rsx! { <p>"home"</p> }),
				render_action::fixed_func_route(
					"about",
					|| rsx! { <p>"about"</p> }
				),
			]))
			.flush();
		world.entity(root).get::<RouteTree>().unwrap().clone()
	}

	/// Build `bundle` into a fresh render root and run the pass with the given
	/// `config`, returning the diagnostics.
	fn run(bundle: impl Bundle, config: &RenderDiagnostics) -> Vec<Diagnostic> {
		let mut world = diagnostics_world();
		let tree = route_tree();
		let rules = rule_set();
		let root = world.spawn(bundle).flush();
		render_diagnostics(&mut world, root, &tree, &rules, config)
	}

	/// The diagnostics of a given [`DiagnosticKind`].
	fn of_kind(
		diagnostics: &[Diagnostic],
		kind: DiagnosticKind,
	) -> Vec<&Diagnostic> {
		diagnostics.iter().filter(|d| d.kind == kind).collect()
	}

	#[beet_core::test]
	fn unknown_tag_errors() {
		// an unregistered uppercase tag fails the BSX build (tags resolve at build
		// time, so this is a runtime parse, not a compile-time `rsx!`), riding
		// `TemplateError` onto the parse target — exactly the no-code failure mode.
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let bytes = MediaBytes::new_bsx("<Nonexistent/>");
		let root = world.spawn_empty().id();
		world
			.entity_mut(root)
			.xtap(|entity| {
				// the build failure rides `TemplateError`, never a panic/return.
				ParseContext::new(entity, &bytes).parse().ok();
			})
			.flush();
		let tree = route_tree();
		let rules = rule_set();
		let diagnostics = render_diagnostics(
			&mut world,
			root,
			&tree,
			&rules,
			&RenderDiagnostics::default(),
		);
		let tag = of_kind(&diagnostics, DiagnosticKind::Unregistered);
		tag.is_empty().xpect_false();
		tag.iter().all(|d| d.is_error()).xpect_true();
	}

	#[beet_core::test]
	fn broken_href_errors() {
		let diagnostics = run(
			rsx! { <a href="/nope">"x"</a> },
			&RenderDiagnostics::default(),
		);
		let href = of_kind(&diagnostics, DiagnosticKind::BrokenHref);
		href.len().xpect_eq(1);
		href[0].is_error().xpect_true();
	}

	#[beet_core::test]
	fn valid_href_passes() {
		// `/about` is a real route, so no broken-href diagnostic.
		run(
			rsx! { <a href="/about">"about"</a> },
			&RenderDiagnostics::default(),
		)
		.xmap(|d| of_kind(&d, DiagnosticKind::BrokenHref).len())
		.xpect_eq(0);
		// the root `/` resolves too.
		run(
			rsx! { <a href="/">"home"</a> },
			&RenderDiagnostics::default(),
		)
		.xmap(|d| of_kind(&d, DiagnosticKind::BrokenHref).len())
		.xpect_eq(0);
	}

	#[beet_core::test]
	fn external_href_skipped() {
		// an external scheme, a fragment and a mailto are never route-checked.
		for href in ["https://example.com/nope", "#anchor", "mailto:a@b.c"] {
			run(rsx! { <a href=href>"x"</a> }, &RenderDiagnostics::default())
				.xmap(|d| of_kind(&d, DiagnosticKind::BrokenHref).len())
				.xpect_eq(0);
		}
	}

	#[beet_core::test]
	fn unknown_class_warns() {
		let diagnostics = run(
			rsx! { <div class="not-a-real-class"/> },
			&RenderDiagnostics::default(),
		);
		let class = of_kind(&diagnostics, DiagnosticKind::UnknownClass);
		class.len().xpect_eq(1);
		// unknown-class defaults to a warning, not an error.
		(class[0].severity == DiagnosticSeverity::Warn).xpect_true();
	}

	#[beet_core::test]
	fn known_class_passes() {
		run(rsx! { <div class="page"/> }, &RenderDiagnostics::default())
			.xmap(|d| of_kind(&d, DiagnosticKind::UnknownClass).len())
			.xpect_eq(0);
	}

	#[beet_core::test]
	fn syntax_highlight_classes_skipped() {
		// the code-fence language hint (`<code class="rust">`) and the `hl-<capture>`
		// token spans are framework-emitted by the syntax highlighter and may have no
		// style rule; they must NOT warn, else every code-heavy page floods the
		// console (and the tui).
		let diagnostics = run(
			rsx! {
				<pre><code class="rust">
					<span class="hl-function.macro">"vec!"</span>
				</code></pre>
			},
			&RenderDiagnostics::default(),
		);
		of_kind(&diagnostics, DiagnosticKind::UnknownClass)
			.len()
			.xpect_eq(0);
	}

	/// An inline `<svg>` is a picture: its renderer's classes never warn.
	#[beet_core::test]
	fn svg_content_skipped() {
		let diagnostics = run(
			rsx! {
				<figure>
					<svg class="root"><g class="edgePath"><path class="arrow"/></g></svg>
					<p class="stray"/>
				</figure>
			},
			&RenderDiagnostics::default(),
		);
		of_kind(&diagnostics, DiagnosticKind::UnknownClass)
			.len()
			.xpect_eq(1);
	}

	#[beet_core::test]
	fn clean_tree_silent() {
		let diagnostics = run(
			rsx! { <div class="page"><a href="/about">"ok"</a></div> },
			&RenderDiagnostics::default(),
		);
		diagnostics.is_empty().xpect_true();
	}

	#[beet_core::test]
	fn unknown_class_override_to_error() {
		let config = RenderDiagnostics {
			unknown_class: DiagnosticSeverity::Error,
			..default()
		};
		let class = run(rsx! { <div class="zzz"/> }, &config).xmap(|d| {
			of_kind(&d, DiagnosticKind::UnknownClass)
				.into_iter()
				.cloned()
				.collect::<Vec<_>>()
		});
		class.len().xpect_eq(1);
		class[0].is_error().xpect_true();
	}

	#[beet_core::test]
	fn unknown_class_off_suppresses() {
		let config = RenderDiagnostics {
			unknown_class: DiagnosticSeverity::Off,
			..default()
		};
		run(rsx! { <div class="zzz"/> }, &config)
			.xmap(|d| of_kind(&d, DiagnosticKind::UnknownClass).len())
			.xpect_eq(0);
	}

	#[beet_core::test]
	fn template_error_surfaces_as_error() {
		// a `TemplateError` placed directly on a built root surfaces loudly.
		let mut world = diagnostics_world();
		let tree = route_tree();
		let rules = rule_set();
		let root = world
			.spawn((Element::new("div"), TemplateError::new(bevyhow!("boom"))))
			.flush();
		let diagnostics = render_diagnostics(
			&mut world,
			root,
			&tree,
			&rules,
			&RenderDiagnostics::default(),
		);
		let tag = of_kind(&diagnostics, DiagnosticKind::Unregistered);
		tag.len().xpect_eq(1);
		tag[0].is_error().xpect_true();
		tag[0].message.as_str().xpect_contains("boom");
	}
}
