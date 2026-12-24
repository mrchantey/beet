//! [`SurfaceDiff`]: each way one [`PackageSurface`] differs from another,
//! and what it means to a dependent.
use super::package_surface::DocumentSurface;
use crate::prelude::*;
use alloc::collections::BTreeSet;
use beet_core::prelude::*;
use beet_net::prelude::*;
use core::cmp::Reverse;

/// Every change from one [`PackageSurface`] to a later one, the most
/// breaking first, each with its [`ReleaseLevel`]. The level of the whole is
/// its highest, so a release takes the version [`Version::next`] gives it.
///
/// A change is a [`Break`](ReleaseLevel::Break) where a dependent working
/// against the first could be refused by the second, and an
/// [`Addition`](ReleaseLevel::Addition) where a dependent can now write what
/// the first refused. A clash only a dependent's own names could make, ie a
/// new export meeting a file of theirs through a prelude, is an addition, as
/// a glob import's is to Cargo.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct SurfaceDiff(pub Vec<SurfaceChange>);

/// One change of a [`SurfaceDiff`], as a person reads it, ie ``break:
/// `widgets/Card.bsx` prop `title` removed``.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SurfaceChange {
	/// What it means to a dependent.
	pub level: ReleaseLevel,
	/// What changed, the name a dependent writes or a runtime, ie
	/// `` `widgets/Card.bsx` ``.
	pub subject: SmolStr,
	/// How, ie ``prop `title` removed``.
	pub change: SmolStr,
}

impl core::fmt::Display for SurfaceChange {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}: {} {}", self.level, self.subject, self.change)
	}
}

impl SurfaceDiff {
	/// Each change from `before` to `after`.
	pub async fn between(
		before: &PackageSurface,
		after: &PackageSurface,
	) -> Self {
		let mut comparison = SurfaceComparison {
			before,
			after,
			changes: Vec::new(),
		};
		comparison.names().await;
		comparison.runtimes();
		let mut changes = comparison.changes;
		changes.sort_by_key(|change| Reverse(change.level));
		Self(changes)
	}

	/// The change to a release from one whose surface does not read, `why`
	/// saying so: a break, since nothing shows the two compatible.
	pub fn unreadable(why: impl core::fmt::Display) -> Self {
		Self(vec![SurfaceChange {
			level: ReleaseLevel::Break,
			subject: "the release before it".into(),
			change: format!(
				"does not read, so nothing shows it compatible: {why}"
			)
			.into(),
		}])
	}

	/// The highest level of any change, a [`Fix`](ReleaseLevel::Fix) where
	/// the surface is the same.
	pub fn level(&self) -> ReleaseLevel {
		self.0
			.iter()
			.map(|change| change.level)
			.max()
			.unwrap_or_default()
	}

	/// Whether the two surfaces are the same.
	pub fn is_empty(&self) -> bool { self.0.is_empty() }
}

/// One line per change.
impl core::fmt::Display for SurfaceDiff {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		for change in &self.0 {
			writeln!(f, "{change}")?;
		}
		Ok(())
	}
}

/// A comparison under way.
struct SurfaceComparison<'a> {
	before: &'a PackageSurface,
	after: &'a PackageSurface,
	changes: Vec<SurfaceChange>,
}

impl<'a> SurfaceComparison<'a> {
	fn push(
		&mut self,
		level: ReleaseLevel,
		subject: &str,
		change: impl Into<SmolStr>,
	) {
		self.changes.push(SurfaceChange {
			level,
			subject: subject.into(),
			change: change.into(),
		});
	}

	fn breaks(&mut self, subject: &str, change: impl Into<SmolStr>) {
		self.push(ReleaseLevel::Break, subject, change);
	}

	fn adds(&mut self, subject: &str, change: impl Into<SmolStr>) {
		self.push(ReleaseLevel::Addition, subject, change);
	}

	/// Each exported name, and what it answers to.
	async fn names(&mut self) {
		let (before, after) = (self.before, self.after);
		for (name, path) in before.names.iter() {
			let subject = format!("`{name}`");
			let Some(now) = after.names.get(name) else {
				self.breaks(&subject, "is no longer exported");
				continue;
			};
			self.completions(name);
			match (
				before.documents.get(path),
				after.documents.get(now),
				before.files.get(path),
				after.files.get(now),
			) {
				(Some(before), Some(after), ..) => {
					self.document(&subject, before, after).await
				}
				(Some(_), None, ..) => self.breaks(
					&subject,
					"is a plain file and was a document, so nothing instances \
					 it",
				),
				(None, Some(_), ..) => self.breaks(
					&subject,
					"is a document and was a plain file, so nothing reads its \
					 bytes",
				),
				(None, None, Some(before), Some(after)) if before != after => {
					self.breaks(
						&subject,
						format!("changed from {before} to {after}"),
					)
				}
				_ => {}
			}
		}
		for name in after
			.names
			.names()
			.filter(|name| !before.names.contains(name))
		{
			self.adds(&format!("`{name}`"), "is exported");
		}
	}

	/// Each way `name` could be written with its extension left off that now
	/// names two files, or another.
	fn completions(&mut self, name: &FwdPath) {
		let (before, after) = (self.before, self.after);
		let text = name.as_str();
		let file = text.rfind('/').map_or(0, |slash| slash + 1);
		for (dot, _) in text.match_indices('.').filter(|(dot, _)| *dot > file) {
			let Ok(stem) = FwdPath::new(&text[..dot]) else {
				continue;
			};
			let only = |names: &ExportedNames| matches!(names.completions(&stem).as_slice(), [found] if found == name);
			if only(&before.names) && !only(&after.names) {
				let others = after
					.names
					.completions(&stem)
					.into_iter()
					.filter(|other| other != name)
					.map(|other| format!("`{other}`"))
					.collect::<Vec<_>>()
					.join(", ");
				self.breaks(
					&format!("`{stem}`"),
					format!("named `{name}` alone and may now mean {others}"),
				);
			}
		}
	}

	async fn document(
		&mut self,
		subject: &str,
		before: &DocumentSurface,
		after: &DocumentSurface,
	) {
		self.props(subject, before, after).await;
		self.dependencies(subject, before, after);
		self.members(
			subject,
			before.slots.0.iter().map(SmolStr::as_str),
			after.slots.0.iter().map(SmolStr::as_str),
			|slot| {
				(
					ReleaseLevel::Break,
					format!("no longer offers the slot `{slot}`"),
				)
			},
			|slot| {
				(ReleaseLevel::Addition, format!("offers the slot `{slot}`"))
			},
		);
		self.members(
			subject,
			before.routes.iter().map(SmolStr::as_str),
			after.routes.iter().map(SmolStr::as_str),
			|path| (ReleaseLevel::Break, format!("no longer mounts `/{path}`")),
			|path| (ReleaseLevel::Addition, format!("mounts `/{path}`")),
		);
		self.params(subject, &before.inputs, &after.inputs);
		self.members(
			subject,
			before.requires.iter().map(String::as_str),
			after.requires.iter().map(String::as_str),
			|condition| {
				(
					ReleaseLevel::Addition,
					format!("no longer requires `{condition}`"),
				)
			},
			|condition| {
				(ReleaseLevel::Break, format!("requires `{condition}`"))
			},
		);
	}

	/// Each member of `before` alone as `gone` words it, then each of `after`
	/// alone as `gained` does.
	fn members<'b>(
		&mut self,
		subject: &str,
		before: impl Iterator<Item = &'b str>,
		after: impl Iterator<Item = &'b str>,
		gone: impl Fn(&str) -> (ReleaseLevel, String),
		gained: impl Fn(&str) -> (ReleaseLevel, String),
	) {
		let before = before.collect::<BTreeSet<_>>();
		let after = after.collect::<BTreeSet<_>>();
		for (level, change) in before
			.difference(&after)
			.map(|member| gone(member))
			.chain(after.difference(&before).map(|member| gained(member)))
		{
			self.push(level, subject, change);
		}
	}

	/// What an instance may pass, and whether it may pass nothing.
	async fn props(
		&mut self,
		subject: &str,
		before: &DocumentSurface,
		after: &DocumentSurface,
	) {
		let before_resolver =
			SchemaResolver::default().with_schemas(&self.before.schemas);
		let resolver =
			SchemaResolver::default().with_schemas(&self.after.schemas);
		let takes_none = |level| (level, "takes no props".to_string());
		let (level, change) = match (&before.props, &after.props) {
			(None, None) => return,
			(Some(_), None) => takes_none(ReleaseLevel::Break),
			(None, Some(after)) => {
				match after.complete_in(resolver, None).await {
					Ok(_) => {
						(ReleaseLevel::Addition, "takes props".to_string())
					}
					Err(_) => (
						ReleaseLevel::Break,
						"requires props and took none".to_string(),
					),
				}
			}
			(Some(before), Some(after)) => {
				let changes = after.schema.changes_from_in(
					resolver,
					&before.schema,
					before_resolver,
				);
				let same = changes.is_empty();
				let narrowed = changes.iter().any(SchemaChange::is_narrowed);
				for change in changes {
					self.schema_change(subject, "prop", "the props", change);
				}
				// a root's default is no part of its schema, so it is a change
				// of its own where no field's says as much
				let omits =
					before.complete_in(before_resolver, None).await.is_ok();
				let omitted = after.complete_in(resolver, None).await.is_ok();
				match (omits, omitted) {
					(true, false) if !narrowed => (
						ReleaseLevel::Break,
						"requires props and took a default".to_string(),
					),
					(false, true) if same => (
						ReleaseLevel::Addition,
						"takes a default for its props".to_string(),
					),
					_ => return,
				}
			}
		};
		self.push(level, subject, change);
	}

	/// `change` to a schema's field, each a `what`, or to the whole of it.
	fn schema_change(
		&mut self,
		subject: &str,
		what: &str,
		whole: &str,
		change: SchemaChange,
	) {
		let level = match change.effect {
			SchemaEffect::Narrowed => ReleaseLevel::Break,
			SchemaEffect::Widened => ReleaseLevel::Addition,
		};
		let line = match change.field.is_empty() {
			true => format!("{whole} {}", change.change),
			false => format!("{what} `{}` {}", change.field, change.change),
		};
		self.push(level, subject, line);
	}

	/// Each dependency's document the props or params name, whose shape
	/// neither release holds: compatible while its pin stays in the caret
	/// range of the one before.
	fn dependencies(
		&mut self,
		subject: &str,
		before: &DocumentSurface,
		after: &DocumentSurface,
	) {
		let replaced = after
			.dependencies
			.keys()
			.any(|name| !before.dependencies.contains_key(name));
		for (name, version) in &before.dependencies {
			match after.dependencies.get(name) {
				Some(now) if version.is_compatible(now) => {}
				Some(now) => self.breaks(
					subject,
					format!(
						"takes the props of `{name}` {now} and took {version}'s"
					),
				),
				// one gone with nothing in its place is its field's change
				None if replaced => self.breaks(
					subject,
					format!("no longer takes the props of `{name}`"),
				),
				None => {}
			}
		}
	}

	/// What the document reads of the url of the page showing it.
	fn params(
		&mut self,
		subject: &str,
		before: &DocumentInputs,
		after: &DocumentInputs,
	) {
		let schema = |inputs: &DocumentInputs| {
			ValueSchema::Struct(StructSchema {
				fields: inputs.fields.clone(),
				..default()
			})
		};
		let reads =
			|key: &SmolStr| before.fields.iter().any(|field| field.key == *key);
		let pinned = after
			.pins
			.iter()
			.filter(|pin| {
				pin.path.first().is_some_and(&reads)
					&& !before.pins.iter().any(|other| other.path == pin.path)
			})
			.map(|pin| pin.path.join("."))
			.collect::<Vec<_>>();
		for change in schema(after)
			.changes_from_in(
				SchemaResolver::default().with_schemas(&self.after.schemas),
				&schema(before),
				SchemaResolver::default().with_schemas(&self.before.schemas),
			)
			.into_iter()
			// a pinned param is said once, below
			.filter(|change| !pinned.iter().any(|pin| *pin == change.field))
		{
			self.schema_change(subject, "param", "the params", change);
		}
		for pin in &pinned {
			self.breaks(subject, format!("param `{pin}` is pinned"));
		}
		for key in after
			.owned
			.iter()
			.filter(|key| reads(key) && !before.owned.contains(key))
		{
			self.breaks(
				subject,
				format!("param `{key}` is owned by a `RecordParams`"),
			);
		}
	}

	/// Each runtime by its name and platform, and each crate it is built of.
	fn runtimes(&mut self) {
		let subject = |runtime: &Runtime| {
			format!("the runtime `{}` for `{}`", runtime.name, runtime.platform)
		};
		let find = |surface: &'a PackageSurface, runtime: &Runtime| {
			surface.runtimes.iter().find(|other| {
				other.name == runtime.name && other.platform == runtime.platform
			})
		};
		for runtime in &self.before.runtimes {
			let subject = subject(runtime);
			let Some(now) = find(self.after, runtime) else {
				self.breaks(&subject, "is no longer shipped");
				continue;
			};
			for (name, built) in &runtime.crates {
				let Some(now) = now.crates.get(name) else {
					self.breaks(&subject, format!("holds no crate `{name}`"));
					continue;
				};
				if !built.version.is_compatible(&now.version) {
					self.breaks(
						&subject,
						format!(
							"holds `{name}` {} and held {}",
							now.version, built.version
						),
					);
				}
				self.members(
					&subject,
					built.features.iter().map(SmolStr::as_str),
					now.features.iter().map(SmolStr::as_str),
					|feature| {
						(
							ReleaseLevel::Break,
							format!("drops the feature `{name}/{feature}`"),
						)
					},
					|feature| {
						(
							ReleaseLevel::Addition,
							format!("gains the feature `{name}/{feature}`"),
						)
					},
				);
			}
			for name in now
				.crates
				.keys()
				.filter(|name| !runtime.crates.contains_key(*name))
			{
				self.adds(&subject, format!("holds the crate `{name}`"));
			}
		}
		for runtime in &self.after.runtimes {
			if find(self.before, runtime).is_none() {
				self.adds(&subject(runtime), "is shipped");
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::super::package_compiler::test::source;
	use super::super::package_compiler::test::space;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// Every type a document here holds, a request's inputs among them.
	fn parsers() -> DocParsers {
		let world = (
			AsyncPlugin,
			RecordPlugin,
			SceneStorePlugin,
			|app: &mut App| {
				app.register_type::<RequireCfg>()
					.register_type::<RequestProps>()
					.register_type::<RequestInstances>()
					.register_type::<RequestInputs>()
					.register_type::<RecordParams>()
					.register_type::<RecordParamsSites>();
			},
		)
			.into_world();
		DocParsers::of(&world).clone()
	}

	/// The compiling binary at `version`, its feature `web` enabling `scene`
	/// where it still does.
	fn registration(version: &str, web: &[&'static str]) -> CrateRegistration {
		CrateRegistration::new("app", Version::parse(version).unwrap())
			.with_graph(&[("scene", &[]), ("web", web)])
			.with_skip_prefix()
	}

	/// The surface of the `widgets` package of `files`, each path relative to
	/// it, its runtimes expanded by `binary`.
	async fn surface(
		parsers: &DocParsers,
		binary: CrateRegistration,
		files: &[(&str, &str)],
	) -> PackageSurface {
		let source = source(files).await;
		let compiled = PackageCompiler::new(
			parsers.clone(),
			PackageLoader::local_pds(&source),
		)
		.with_registration(Some(binary))
		.compile(&source, &fwd_path!("widgets/main.bsx"))
		.await
		.unwrap();
		let repo = space(&source, "widgets");
		let body = repo
			.get::<PackageRecord>(compiled.package_record.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.value
			.into_body();
		let files = FolderStore::new(repo.clone())
			.files_of(&body)
			.await
			.unwrap();
		PackageSurface::read(&repo, &body, &files)
			.await
			.unwrap()
			.unwrap()
	}

	/// What changing `before`'s files to `after`'s does, a line each.
	async fn changes(
		parsers: &DocParsers,
		before: &[(&str, &str)],
		after: &[(&str, &str)],
	) -> Vec<String> {
		let binary = || registration("0.1.0", &["scene"]);
		let before = surface(parsers, binary(), before).await;
		let after = surface(parsers, binary(), after).await;
		lines(&SurfaceDiff::between(&before, &after).await)
	}

	fn lines(diff: &SurfaceDiff) -> Vec<String> {
		diff.0.iter().map(ToString::to_string).collect()
	}

	const ENTRY: &str = "widgets/main.bsx";
	const CARD: &str = "widgets/Card.bsx";

	/// The entry of `widgets` holding `children`.
	fn package(children: &str) -> String {
		format!(
			r#"<Package name="widgets" version="0.1.0">{children}</Package>"#
		)
	}

	/// A card exported, `before` rewritten as `after`, beside a document of
	/// another shape and one taking none.
	#[beet_core::test]
	async fn each_change_to_a_document() {
		let parsers = parsers();
		let entry = package(r#"<Export path="Card.bsx"/>"#);
		let part = r#"<StringField name="tone"/>"#;
		for (before, after, expected) in [
			// a field
			(
				r#"<StringField name="title"/><U8Field name="count"/>"#,
				r#"<StringField name="title"/>"#,
				vec!["break: `Card.bsx` prop `count` removed"],
			),
			(
				r#"<StringField name="title"/>"#,
				r#"<StringField name="heading"/>"#,
				vec![
					"break: `Card.bsx` prop `title` removed",
					"addition: `Card.bsx` prop `heading` added",
				],
			),
			(
				r#"<StringField name="title"/>"#,
				r#"<StringField name="title"/><U8Field name="count" required/>"#,
				vec!["break: `Card.bsx` prop `count` added as required"],
			),
			(
				r#"<StringField name="title"/>"#,
				r#"<StringField name="title"/><U8Field name="count"/>"#,
				vec!["addition: `Card.bsx` prop `count` added"],
			),
			(
				r#"<StringField name="title"/>"#,
				r#"<StringField name="title" required/>"#,
				vec!["break: `Card.bsx` prop `title` made required"],
			),
			(
				r#"<StringField name="title" required/>"#,
				r#"<StringField name="title"/>"#,
				vec!["addition: `Card.bsx` prop `title` made optional"],
			),
			// a type and its bounds
			(
				r#"<U8Field name="count"/>"#,
				r#"<U8Field name="count" max=9/>"#,
				vec![
					"break: `Card.bsx` prop `count` lowered its maximum value \
					 from 255 to 9",
				],
			),
			(
				r#"<U8Field name="count" max=9/>"#,
				r#"<U8Field name="count"/>"#,
				vec![
					"addition: `Card.bsx` prop `count` raised its maximum \
					 value from 9 to 255",
				],
			),
			(
				r#"<U8Field name="count"/>"#,
				r#"<StringField name="count"/>"#,
				vec![
					"break: `Card.bsx` prop `count` changed from an unsigned \
					 integer to a string",
				],
			),
			(
				r#"<StringField name="title" nullable/>"#,
				r#"<StringField name="title"/>"#,
				vec!["break: `Card.bsx` prop `title` is no longer nullable"],
			),
			(
				r#"<EnumField name="tone" variants=["plain", "loud"]/>"#,
				r#"<EnumField name="tone" variants=["plain", "soft"]/>"#,
				vec![
					"break: `Card.bsx` prop `tone` dropped the choice `loud`",
					"addition: `Card.bsx` prop `tone` gained the choice \
					 `soft`",
				],
			),
			(
				r#"<ListField name="tags"><StringField/></ListField>"#,
				r#"<ListField name="tags"><StringField nullable/></ListField>"#,
				vec!["addition: `Card.bsx` prop `tags[]` may be null"],
			),
			// a schema written in place or named by a document is one shape
			(
				r#"<DocumentField name="part" document="./Part.bsx"/>"#,
				r#"<GroupField name="part"><StringField name="tone"/></GroupField>"#,
				vec![],
			),
			(
				r#"<DocumentField name="part" document="./Part.bsx"/>"#,
				r#"<GroupField name="part"><StringField name="tone" required/></GroupField>"#,
				vec!["break: `Card.bsx` prop `part.tone` made required"],
			),
			// what only describes a field, or the body painting it
			(
				r#"<StringField name="title" default="one"/>"#,
				r#"<StringField name="title" default="two" label="Heading" description="the heading" write="blur"/><h2>{$prop:title}</h2>"#,
				vec![],
			),
			// props at all, a named field's or the root's
			(r#"<StringField name="title"/>"#, "<p/>", vec![
				"break: `Card.bsx` takes no props",
			]),
			("<p/>", r#"<StringField name="title"/>"#, vec![
				"addition: `Card.bsx` takes props",
			]),
			("<p/>", r#"<StringField name="title" required/>"#, vec![
				"break: `Card.bsx` requires props and took none",
			]),
			("<StringField/>", "<U8Field/>", vec![
				"break: `Card.bsx` the props changed from a string to an \
					 unsigned integer",
			]),
			(
				"<U8Field default=2 max=9/>",
				"<U8Field default=3 max=9/>",
				vec![],
			),
			// a slot, one of a template's own aside
			(
				r#"<slot/><slot name="footer"/>"#,
				r#"<slot/><slot name="aside"/>"#,
				vec![
					"break: `Card.bsx` no longer offers the slot `footer`",
					"addition: `Card.bsx` offers the slot `aside`",
				],
			),
			(
				r#"<p/><template><slot name="row"/></template>"#,
				"<p/>",
				vec![],
			),
			("<slot>one</slot>", "<slot>two</slot>", vec![]),
			// what a runtime must meet to load it
			(
				r#"<RequireCfg cfg="feature:web"/><p/>"#,
				r#"<RequireCfg cfg="feature:scene && feature:web"/><p/>"#,
				vec!["break: `Card.bsx` requires `feature:scene`"],
			),
			(
				r#"<RequireCfg cfg="feature:scene && feature:web"/><p/>"#,
				r#"<RequireCfg cfg="feature:web"/><p/>"#,
				vec!["addition: `Card.bsx` no longer requires `feature:scene`"],
			),
			(
				r#"<RequireCfg cfg="feature:web"/><p/>"#,
				r#"<RequireCfg cfg="feature:scene || feature:web"/><p/>"#,
				vec![
					"break: `Card.bsx` requires `(feature:scene || \
					 feature:web)`",
					"addition: `Card.bsx` no longer requires `feature:web`",
				],
			),
			// anything it paints
			("<p class=\"one\">one</p>", "<b>two</b>", vec![]),
		] {
			let files = |card| {
				[
					(ENTRY, entry.as_str()),
					(CARD, card),
					("widgets/Part.bsx", part),
				]
			};
			changes(&parsers, &files(before), &files(after))
				.await
				.xpect_eq(expected);
		}
	}

	#[beet_core::test]
	async fn each_change_to_a_name() {
		let parsers = parsers();
		let card = "<p>card</p>";
		let one = package(r#"<Export path="Card.bsx"/>"#);
		let all = package(r#"<Export name="." path="ui/"/>"#);
		let collected = format!(
			r#"{one}<Collection name="org.beet.widgets.note" owner="package" key="tid" read="members" create="members"><StringField name="text"/></Collection>"#
		);
		for (before, after, expected) in [
			(
				vec![(ENTRY, one.as_str()), (CARD, card)],
				vec![(ENTRY, package("").as_str()), (CARD, card)],
				vec!["break: `Card.bsx` is no longer exported"],
			),
			(
				vec![(ENTRY, one.as_str()), (CARD, card)],
				vec![
					(
						ENTRY,
						package(r#"<Export name="Tile.bsx" path="Card.bsx"/>"#)
							.as_str(),
					),
					(CARD, card),
				],
				vec![
					"break: `Card.bsx` is no longer exported",
					"addition: `Tile.bsx` is exported",
				],
			),
			// one name written two ways, its file moved
			(
				vec![(ENTRY, one.as_str()), (CARD, card)],
				vec![(ENTRY, all.as_str()), ("widgets/ui/Card.bsx", card)],
				vec![],
			),
			// `Card` was enough
			(
				vec![(ENTRY, all.as_str()), ("widgets/ui/Card.bsx", card)],
				vec![
					(ENTRY, all.as_str()),
					("widgets/ui/Card.bsx", card),
					("widgets/ui/Card.md", "# card"),
				],
				vec![
					"break: `Card` named `Card.bsx` alone and may now mean \
					 `Card.md`",
					"addition: `Card.md` is exported",
				],
			),
			(
				vec![(ENTRY, all.as_str()), ("widgets/ui/Card.bsx", card)],
				vec![
					(ENTRY, all.as_str()),
					("widgets/ui/Card.bsx", card),
					("widgets/ui/Tile.bsx", card),
				],
				vec!["addition: `Tile.bsx` is exported"],
			),
			// one name answering with another kind of file
			(
				vec![
					(
						ENTRY,
						package(r#"<Export name="card" path="Card.bsx"/>"#)
							.as_str(),
					),
					(CARD, card),
				],
				vec![
					(
						ENTRY,
						package(r#"<Export name="card" path="card.png"/>"#)
							.as_str(),
					),
					("widgets/card.png", "png"),
				],
				vec![
					"break: `card` is a plain file and was a document, so \
					 nothing instances it",
				],
			),
			(
				vec![
					(
						ENTRY,
						package(r#"<Export name="card" path="card.png"/>"#)
							.as_str(),
					),
					("widgets/card.png", "png"),
				],
				vec![
					(
						ENTRY,
						package(r#"<Export name="card" path="Card.bsx"/>"#)
							.as_str(),
					),
					(CARD, card),
				],
				vec![
					"break: `card` is a document and was a plain file, so \
					 nothing reads its bytes",
				],
			),
			(
				vec![
					(
						ENTRY,
						package(r#"<Export name="card" path="card.png"/>"#)
							.as_str(),
					),
					("widgets/card.png", "png"),
				],
				vec![
					(
						ENTRY,
						package(r#"<Export name="card" path="card.jpg"/>"#)
							.as_str(),
					),
					("widgets/card.jpg", "jpg"),
				],
				vec!["break: `card` changed from image/png to image/jpeg"],
			),
			// a collection, whose stored records its lexicon keeps instead
			(
				vec![(ENTRY, one.as_str()), (CARD, card)],
				vec![(ENTRY, collected.as_str()), (CARD, card)],
				vec![],
			),
			// bytes alone, and anything no dependent can name
			(
				vec![
					(
						ENTRY,
						package(r#"<Export name="card" path="card.png"/>"#)
							.as_str(),
					),
					("widgets/card.png", "one"),
					("widgets/Note.bsx", r#"<StringField name="title"/>"#),
				],
				vec![
					(
						ENTRY,
						package(r#"<Export name="card" path="card.png"/>"#)
							.as_str(),
					),
					("widgets/card.png", "two"),
					("widgets/Note.bsx", r#"<U8Field name="count" required/>"#),
				],
				vec![],
			),
		] {
			changes(&parsers, &before, &after).await.xpect_eq(expected);
		}
	}

	/// A page exported reads its url through a card that is not.
	#[beet_core::test]
	async fn each_change_to_a_param() {
		let parsers = parsers();
		let entry = package(r#"<Export path="page.bsx"/>"#);
		let page = r#"<Instance document="./Card" props={title:"Hi"} {RequestProps}/>"#;
		let title = r#"<StringField name="title"/>"#;
		for ((page, card), (page_after, card_after), expected) in [
			((page, title), ("<p/>", title), vec![
				"break: `page.bsx` param `title` removed",
			]),
			(
				(page, title),
				(
					page,
					r#"<StringField name="title"/><U8Field name="count"/>"#,
				),
				vec!["addition: `page.bsx` param `count` added"],
			),
			(
				(
					page,
					r#"<StringField name="title"/><U8Field name="count"/>"#,
				),
				(
					page,
					r#"<StringField name="title"/><U8Field name="count" max=9/>"#,
				),
				vec![
					"break: `page.bsx` param `count` lowered its maximum \
					 value from 255 to 9",
				],
			),
			(
				(page, title),
				(
					r#"<Instance document="./Card" props={title:"Hi"} {RequestProps{pin:["title"]}}/>"#,
					title,
				),
				vec!["break: `page.bsx` param `title` is pinned"],
			),
			(
				(page, title),
				(
					r#"<main {Record{value:{title:"Hi"}}} {RecordParams}><p/></main>"#,
					title,
				),
				vec![
					"break: `page.bsx` param `title` is owned by a \
					 `RecordParams`",
				],
			),
		] {
			let files = |page, card| {
				[
					(ENTRY, entry.as_str()),
					("widgets/page.bsx", page),
					(CARD, card),
				]
			};
			changes(
				&parsers,
				&files(page, card),
				&files(page_after, card_after),
			)
			.await
			.xpect_eq(expected);
		}
	}

	#[beet_core::test]
	async fn each_change_to_a_runtime() {
		let parsers = parsers();
		let web = package(
			r#"<Runtime name="ui" platform="browser" features=["web"]/>"#,
		);
		let scene = package(
			r#"<Runtime name="ui" platform="browser" features=["scene"]/>"#,
		);
		let none = package("");
		let full = || registration("0.1.0", &["scene"]);
		for ((before, built), (after, rebuilt), expected) in [
			((&web, full()), (&none, full()), vec![
				"break: the runtime `ui` for `browser` is no longer shipped",
			]),
			((&none, full()), (&web, full()), vec![
				"addition: the runtime `ui` for `browser` is shipped",
			]),
			((&web, full()), (&scene, full()), vec![
				"break: the runtime `ui` for `browser` drops the feature \
					 `app/web`",
			]),
			((&scene, full()), (&web, full()), vec![
				"addition: the runtime `ui` for `browser` gains the \
					 feature `app/web`",
			]),
			// what a feature enables counts, though the package never names it
			((&web, full()), (&web, registration("0.1.4", &[])), vec![
				"break: the runtime `ui` for `browser` drops the feature \
					 `app/scene`",
			]),
			(
				(&web, full()),
				(&web, registration("0.2.0", &["scene"])),
				vec![
					"break: the runtime `ui` for `browser` holds `app` 0.2.0 \
					 and held 0.1.0",
				],
			),
		] {
			let before = surface(&parsers, built, &[(ENTRY, before)]).await;
			let after = surface(&parsers, rebuilt, &[(ENTRY, after)]).await;
			lines(&SurfaceDiff::between(&before, &after).await)
				.xpect_eq(expected);
		}
	}

	/// A dependency's bump is not its dependent's, except where an exported
	/// document takes the props of one of its documents, whose shape neither
	/// release holds.
	#[beet_core::test]
	async fn each_move_of_a_dependency() {
		let parsers = parsers();
		let entry =
			package(r#"<Export path="Card.bsx"/><Dependency path="../base"/>"#);
		let base = |version: &str| {
			format!(
				r#"<Package name="base" version="{version}"><Export path="Part.bsx"/><Export path="Other.bsx"/></Package>"#
			)
		};
		let renders = r#"<Instance document="base/Part.bsx"/>"#;
		let takes = r#"<DocumentField name="part" document="base/Part.bsx"/>"#;
		let takes_other =
			r#"<DocumentField name="part" document="base/Other.bsx"/>"#;
		let through = r#"<DocumentField name="own" document="./Own.bsx"/>"#;
		for ((card, version), (card_after, version_after), expected) in [
			((renders, "0.1.0"), (renders, "0.2.0"), vec![]),
			((takes, "0.1.0"), (takes, "0.1.4"), vec![]),
			((takes, "0.1.0"), (takes, "0.2.0"), vec![
				"break: `Card.bsx` takes the props of `base/Part.bsx` \
					 0.2.0 and took 0.1.0's",
			]),
			((through, "0.1.0"), (through, "0.2.0"), vec![
				"break: `Card.bsx` takes the props of `base/Part.bsx` \
					 0.2.0 and took 0.1.0's",
			]),
			((takes, "0.1.0"), (takes_other, "0.1.0"), vec![
				"break: `Card.bsx` no longer takes the props of \
					 `base/Part.bsx`",
			]),
		] {
			let (before, after) = (base(version), base(version_after));
			let files = |card, base| {
				[
					(ENTRY, entry.as_str()),
					(CARD, card),
					("widgets/Own.bsx", takes),
					("base/main.bsx", base),
					("base/Part.bsx", r#"<StringField name="tone"/>"#),
					("base/Other.bsx", r#"<StringField name="tone"/>"#),
				]
			};
			changes(
				&parsers,
				&files(card, &before),
				&files(card_after, &after),
			)
			.await
			.xpect_eq(expected);
		}
	}
}
