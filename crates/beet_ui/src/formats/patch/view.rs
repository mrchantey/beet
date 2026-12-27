//! A [`Patch`] drawn as a page: its files in one scroll beside a tree of
//! them, and the editor links of the machine it was made on.
use crate::prelude::*;
use crate::style::material::*;
use crate::style::properties::*;
use crate::style::*;
use beet_core::prelude::*;

/// A patch article's files, a section a repository and a file.
pub const PATCH_FILES: ClassName = ClassName::new_static("patch-files");
/// A patch article's tree of files, each linking to its section.
pub const PATCH_TREE: ClassName = ClassName::new_static("patch-tree");
/// The lines a patch does not show, between its hunks.
pub const PATCH_FOLD: ClassName = ClassName::new_static("patch-fold");
/// A hunk's header, its ranges and section.
pub const PATCH_HUNK_HEADER: ClassName =
	ClassName::new_static("patch-hunk-header");
/// A file's lines added and removed.
pub const PATCH_COUNTS: ClassName = ClassName::new_static("patch-counts");
/// The class of the article a patch is drawn in.
pub const PATCH: ClassName = ClassName::new_static("patch");

/// The machine this runtime runs on, its host name, where an editor link a
/// [`Patch`] names opens: on any other the link shows its path alone.
#[derive(Debug, Clone, PartialEq, Eq, Resource)]
pub struct LocalMachine(pub Option<SmolStr>);

impl Default for LocalMachine {
	fn default() -> Self { Self(env_ext::host_name()) }
}

/// Marks a [`Patch`] article whose view is drawn.
#[derive(Debug, Default, Clone, Copy, Component)]
struct PatchDrawn;

/// Draw each [`Patch`] article not yet drawn: a section a repository, a
/// section a file with its hunks as `diff` fences draw them and the lines
/// between them folded, and the tree of its files beside them, each linking
/// to its section. A link elsewhere on the page into a file the patch holds,
/// ie a concept diff's symbol, then opens its hunk.
pub(crate) fn draw_patches(world: &mut World) {
	let patches = world
		.query_filtered::<(Entity, &Patch), Without<PatchDrawn>>()
		.iter(world)
		.map(|(entity, patch)| (entity, patch.clone()))
		.collect::<Vec<_>>();
	if patches.is_empty() {
		return;
	}
	let machine = world.get_resource_or_init::<LocalMachine>().0.clone();
	for (article, patch) in patches {
		world.entity_mut(article).insert(PatchDrawn);
		let mut draw = PatchDraw {
			world,
			machine: machine.as_deref(),
		};
		draw.article(article, &patch);
		PatchLinks::new(&patch).rewrite(world, article);
	}
}

/// Draws one [`Patch`] into the world.
struct PatchDraw<'a> {
	world: &'a mut World,
	/// This machine's name, where editor links open.
	machine: Option<&'a str>,
}

impl PatchDraw<'_> {
	/// Draw `patch` beneath `article`: its files, then its tree.
	fn article(&mut self, article: Entity, patch: &Patch) {
		self.class(article, PATCH);
		let files = self.element(article, "div", Some(PATCH_FILES));
		for repository in &patch.repositories {
			let section = self.element(files, "section", None);
			if let Some(name) = &repository.name {
				let heading = self.element(section, "h2", None);
				self.text(heading, name.as_str());
				if let Some(base) = &repository.base {
					let base = base.get(..9).unwrap_or(base);
					let note = self.element(heading, "small", None);
					self.text(note, format!(" at {base}"));
				}
			}
			for file in &repository.files {
				self.file(section, repository, file);
			}
		}
		let tree = self.element(article, "nav", Some(PATCH_TREE));
		self.attribute(tree, "aria-label", "Files");
		let list = self.element(tree, "ul", None);
		for repository in &patch.repositories {
			let parent = match &repository.name {
				Some(name) => {
					let item = self.element(list, "li", None);
					let details = self.element(item, "details", None);
					self.attribute(details, "open", true);
					let summary = self.element(details, "summary", None);
					self.text(summary, name.as_str());
					self.element(details, "ul", None)
				}
				None => list,
			};
			self.folder(parent, repository, &FileTree::of(&repository.files));
		}
	}

	/// Draw `file`'s section: its header, then each hunk with the lines
	/// between them folded.
	fn file(
		&mut self,
		parent: Entity,
		repository: &PatchRepository,
		file: &FilePatch,
	) {
		let section = self.element(parent, "section", None);
		self.attribute(section, "id", PatchLinks::file_id(repository, file));
		let heading = self.element(section, "h3", None);
		self.marker(heading, file);
		self.text(heading, " ");
		self.editor_link(heading, repository, &file.path, 1, &file.path);
		match &file.change {
			FileChange::Renamed { from } => {
				self.text(heading, format!(" from {from}"))
			}
			FileChange::Copied { from } => {
				self.text(heading, format!(" copied from {from}"))
			}
			_ => {}
		}
		self.text(heading, " ");
		self.counts(heading, file);
		if file.binary {
			let note = self.element(section, "p", Some(PATCH_FOLD));
			self.text(note, "Binary, not shown");
		}
		let mut shown_to = 1;
		for hunk in &file.hunks {
			self.fold(section, hunk.old_start.saturating_sub(shown_to));
			shown_to = hunk.old_start + hunk.old_len;
			let block = self.element(section, "div", None);
			self.attribute(
				block,
				"id",
				PatchLinks::hunk_id(repository, file, hunk),
			);
			let header = self.element(block, "p", Some(PATCH_HUNK_HEADER));
			self.editor_link(
				header,
				repository,
				&file.path,
				hunk.line(),
				&hunk.header(),
			);
			let pre = self.element(block, "pre", None);
			let code = self.element(pre, "code", None);
			self.attribute(code, "class", "language-diff");
			self.text(code, hunk.lines.as_str());
		}
	}

	/// Draw one folder of the tree beneath `parent`, a list item a folder
	/// and a file.
	fn folder(
		&mut self,
		parent: Entity,
		repository: &PatchRepository,
		folder: &FileTree,
	) {
		for (name, child) in &folder.folders {
			let item = self.element(parent, "li", None);
			let details = self.element(item, "details", None);
			self.attribute(details, "open", true);
			let summary = self.element(details, "summary", None);
			self.text(summary, name.as_str());
			let list = self.element(details, "ul", None);
			self.folder(list, repository, child);
		}
		for file in &folder.files {
			let item = self.element(parent, "li", None);
			self.marker(item, file);
			self.text(item, " ");
			let link = self.element(item, "a", None);
			self.attribute(
				link,
				"href",
				format!("#{}", PatchLinks::file_id(repository, file)),
			);
			self.attribute(link, "title", file.path.as_str());
			self.text(link, file.name());
			self.text(item, " ");
			self.counts(item, file);
		}
	}

	/// The lines a patch skips, where there are any.
	fn fold(&mut self, parent: Entity, lines: u32) {
		if lines == 0 {
			return;
		}
		let fold = self.element(parent, "p", Some(PATCH_FOLD));
		let noun = if lines == 1 { "line" } else { "lines" };
		self.text(fold, format!("⋯ {lines} unchanged {noun}"));
	}

	/// What happened to `file`, as a concept diff marks it: `+` added, `-`
	/// removed, `>` renamed or copied, `~` changed.
	fn marker(&mut self, parent: Entity, file: &FilePatch) {
		let (sign, title) = match &file.change {
			FileChange::Added => ("+", "added".to_string()),
			FileChange::Removed => ("-", "removed".to_string()),
			FileChange::Renamed { from } => {
				(">", format!("renamed from {from}"))
			}
			FileChange::Copied { from } => (">", format!("copied from {from}")),
			FileChange::Modified => ("~", "changed".to_string()),
		};
		let code = self.element(parent, "code", None);
		self.attribute(code, "title", title);
		self.text(code, sign);
	}

	/// `file`'s lines added and removed, each in the diff's own color.
	fn counts(&mut self, parent: Entity, file: &FilePatch) {
		let counts = self.element(parent, "span", Some(PATCH_COUNTS));
		if file.binary {
			self.text(counts, "binary");
			return;
		}
		let (added, removed) = file.counts();
		let added_span = self.element(counts, "span", None);
		self.attribute(added_span, "class", "hl-diff.plus");
		self.text(added_span, format!("+{added}"));
		self.text(counts, " ");
		let removed_span = self.element(counts, "span", None);
		self.attribute(removed_span, "class", "hl-diff.minus");
		self.text(removed_span, format!("-{removed}"));
	}

	/// A link opening `path` at `line` in the editor, where `repository` is
	/// checked out on this machine, else `label` alone.
	fn editor_link(
		&mut self,
		parent: Entity,
		repository: &PatchRepository,
		path: &str,
		line: u32,
		label: &str,
	) {
		let href = repository
			.root
			.as_ref()
			.filter(|_| {
				repository.machine.is_some()
					&& repository.machine.as_deref() == self.machine
			})
			.map(|root| {
				let file = format!("{}/{path}", root.trim_end_matches('/'));
				format!(
					"zed://file{}:{line}",
					percent_ext::encode(
						&file,
						&format!("{}/", percent_ext::PATH_SAFE)
					)
				)
			});
		let element = match href {
			Some(href) => {
				let link = self.element(parent, "a", None);
				self.attribute(link, "href", href);
				link
			}
			None => self.element(parent, "span", None),
		};
		self.text(element, label);
	}

	/// Spawn a `tag` element under `parent`, of `class` where given.
	fn element(
		&mut self,
		parent: Entity,
		tag: &str,
		class: Option<ClassName>,
	) -> Entity {
		let entity =
			self.world.spawn((Element::new(tag), ChildOf(parent))).id();
		if let Some(class) = class {
			self.class(entity, class);
		}
		entity
	}

	/// Add `class` to `entity`.
	fn class(&mut self, entity: Entity, class: ClassName) {
		self.world
			.entity_mut(entity)
			.entry::<Classes>()
			.and_modify(|mut classes| {
				classes.insert_class(class.clone());
			})
			.or_insert(Classes::new([class]));
	}

	/// Set `entity`'s attribute `key` to `value`.
	fn attribute(
		&mut self,
		entity: Entity,
		key: &str,
		value: impl Into<Value>,
	) {
		ElementWorldMut::new(self.world.entity_mut(entity))
			.set_attribute(key, value);
	}

	/// Spawn a text node under `parent`.
	fn text(&mut self, parent: Entity, text: impl Into<String>) {
		self.world.spawn((Value::str(text.into()), ChildOf(parent)));
	}
}

/// A repository's files as folders, each run of folders holding nothing but
/// one folder joined into one, as a project diff's file panel lists them.
#[derive(Default)]
struct FileTree<'a> {
	/// Its folders by name, in the order first written.
	folders: Vec<(String, FileTree<'a>)>,
	/// Its files, in the order written.
	files: Vec<&'a FilePatch>,
}

impl<'a> FileTree<'a> {
	/// The tree of `files`.
	fn of(files: &'a [FilePatch]) -> Self {
		let mut root = Self::default();
		for file in files {
			let mut folder = &mut root;
			let segments = file.path.split('/').collect::<Vec<_>>();
			for segment in &segments[..segments.len().saturating_sub(1)] {
				let index = match folder
					.folders
					.iter()
					.position(|(name, _)| name == segment)
				{
					Some(index) => index,
					None => {
						folder.folders.push((segment.to_string(), default()));
						folder.folders.len() - 1
					}
				};
				folder = &mut folder.folders[index].1;
			}
			folder.files.push(file);
		}
		root.joined()
	}

	/// This tree with each folder holding only one folder joined with it.
	fn joined(mut self) -> Self {
		self.folders = self
			.folders
			.into_iter()
			.map(|(mut name, mut child)| {
				while child.files.is_empty() && child.folders.len() == 1 {
					let (inner, grandchild) = child.folders.remove(0);
					name = format!("{name}/{inner}");
					child = grandchild;
				}
				(name, child.joined())
			})
			.collect();
		self
	}
}

/// Where a link into a file a [`Patch`] holds lands: an editor link to a
/// line of one of its files, `zed://file/<root>/<path>:<line>`, rewritten to
/// the hunk holding that line, else to the file's section.
pub(super) struct PatchLinks {
	/// Each file's path on disk with its section's id and its hunks.
	files: HashMap<String, (String, Vec<(Hunk, String)>)>,
}

impl PatchLinks {
	/// The targets of `patch`'s files whose repository names its root.
	fn new(patch: &Patch) -> Self {
		let files = patch
			.files()
			.filter_map(|(repository, file)| {
				let root = repository.root.as_ref()?;
				let hunks = file
					.hunks
					.iter()
					.map(|hunk| {
						(hunk.clone(), Self::hunk_id(repository, file, hunk))
					})
					.collect();
				(
					format!("{}/{}", root.trim_end_matches('/'), file.path),
					(Self::file_id(repository, file), hunks),
				)
					.xsome()
			})
			.collect();
		Self { files }
	}

	/// The id of `file`'s section, its path under its repository's name.
	pub(super) fn file_id(
		repository: &PatchRepository,
		file: &FilePatch,
	) -> String {
		match &repository.name {
			Some(name) => format!("{name}/{}", file.path),
			None => file.path.clone(),
		}
	}

	/// The id of `hunk`'s block, its file's and the line it opens at.
	pub(super) fn hunk_id(
		repository: &PatchRepository,
		file: &FilePatch,
		hunk: &Hunk,
	) -> String {
		format!("{}:{}", Self::file_id(repository, file), hunk.line())
	}

	/// The id `href` lands on, `None` for a link into no file of the patch.
	fn target(&self, href: &str) -> Option<&str> {
		let location = href.strip_prefix("zed://file")?;
		let location = percent_ext::decode(location, false);
		let (path, line) = match location.rsplit_once(':') {
			Some((path, line)) => (path, line.parse::<u32>().ok()),
			None => (location.as_str(), None),
		};
		let (section, hunks) = self.files.get(path)?;
		line.and_then(|line| {
			hunks
				.iter()
				.find(|(hunk, _)| hunk.holds(line))
				.map(|(_, id)| id.as_str())
		})
		.unwrap_or(section)
		.xsome()
	}

	/// Rewrite each editor link on `article`'s page, outside the article,
	/// into a file this patch holds to the hunk or section it lands on.
	fn rewrite(&self, world: &mut World, article: Entity) {
		if self.files.is_empty() {
			return;
		}
		let mut page = article;
		while let Some(parent) = world.get::<ChildOf>(page) {
			page = parent.parent();
		}
		let links = world
			.query::<(Entity, &Element)>()
			.iter(world)
			.filter(|(_, element)| element.tag() == "a")
			.map(|(entity, _)| entity)
			.collect::<Vec<_>>();
		for link in links {
			if Self::within(world, link, article)
				|| !Self::within(world, link, page)
			{
				continue;
			}
			let mut element = ElementWorldMut::new(world.entity_mut(link));
			let Some(target) = element
				.attribute("href")
				.and_then(|href| href.as_str().ok())
				.and_then(|href| self.target(href))
				.map(|id| format!("#{id}"))
			else {
				continue;
			};
			element.set_attribute("href", target);
		}
	}

	/// Whether `entity` is `ancestor` or beneath it.
	fn within(world: &World, entity: Entity, ancestor: Entity) -> bool {
		let mut next = Some(entity);
		while let Some(current) = next {
			if current == ancestor {
				return true;
			}
			next = world.get::<ChildOf>(current).map(ChildOf::parent);
		}
		false
	}
}

/// The rules laying out a drawn patch: its files beside its tree, which
/// stays in view as the page scrolls and marks the file being read, the tree
/// above the files on a narrow screen and in the terminal.
pub(crate) fn patch_rules() -> Vec<Rule> {
	let class = |class: ClassName| Selector::class(class);
	let within = |ancestor: ClassName, descendant: Selector| {
		Selector::descendant(Selector::class(ancestor), descendant)
	};
	vec![
		Rule::new()
			.with_selector(class(PATCH))
			.with_canonical(Display::Flex)
			.with_value(ColumnGapProp, Length::Rem(2.))
			.with_canonical(AlignItems::Start),
		Rule::new()
			.with_selector(class(PATCH_FILES))
			.with_value(FlexGrowProp, 1_f32)
			.with_value(MinWidth, Length::Px(0.)),
		Rule::new()
			.with_selector(class(PATCH_TREE))
			.with_value(Width, Length::Rem(18.))
			.with_value(FlexShrinkProp, 0_f32)
			.with_canonical(ScrollTargetGroup::Auto)
			.with_token(TypographyProps, typography::BodySmall)
			.expect("the typography schema matches"),
		// the tree stays beside the files as they scroll, on a screen alone
		Rule::new()
			.with_selector(class(PATCH_TREE))
			.with_media(MediaQuery::Screen)
			.with_canonical(Position::Sticky)
			.with_value(InsetTop, Length::Px(0.))
			.with_value(MaxHeight, Length::ViewportHeight(100.))
			.with_value(OverflowYProp, Overflow::Auto),
		// a file's long path wraps where a narrow screen needs it to
		Rule::new()
			.with_selector(within(PATCH_FILES, Selector::tag("h3")))
			.with_canonical(OverflowWrap::Anywhere),
		Rule::new()
			.with_selector(within(PATCH_TREE, Selector::tag("ul")))
			.with_canonical(ListStyle::None)
			.with_value(Padding, Spacing {
				left: Length::Rem(1.),
				..default()
			}),
		// the file being read
		Rule::new()
			.with_selector(within(
				PATCH_TREE,
				Selector::AllOf(vec![
					Selector::tag("a"),
					Selector::state(ElementState::InView),
				]),
			))
			.with_canonical(FontWeight::Bold),
		Rule::new()
			.with_selector(Selector::AnyOf(vec![
				class(PATCH_FOLD),
				class(PATCH_HUNK_HEADER),
				class(PATCH_COUNTS),
			]))
			.with_token(ForegroundColor, colors::OnSurfaceVariant)
			.expect("the color schema matches"),
		// the tree above the files, where there is no room beside them
		Rule::new()
			.with_selector(class(PATCH))
			.with_media(MediaQuery::MaxWidth(840))
			.with_canonical(Direction::Vertical),
		Rule::new()
			.with_selector(class(PATCH))
			.with_media(MediaQuery::Terminal)
			.with_canonical(Direction::Vertical),
		Rule::new()
			.with_selector(class(PATCH_TREE))
			.with_media(MediaQuery::MaxWidth(840))
			.with_value(FlexOrderProp, -1)
			.with_value(Width, Length::Percent(100.))
			.with_value(MaxHeight, Length::ViewportHeight(40.)),
		Rule::new()
			.with_selector(class(PATCH_TREE))
			.with_media(MediaQuery::Terminal)
			.with_value(FlexOrderProp, -1)
			.with_value(Width, Length::Percent(100.)),
	]
}

#[cfg(test)]
mod test {
	use super::*;
	use beet_scene::prelude::*;

	const PATCH_TEXT: &str = "\
Repository: beet
Root: /runners/r1/repos/beet
Machine: rainbow-cat

diff --git a/beet/crates/a/src/lib.rs b/beet/crates/a/src/lib.rs
--- a/beet/crates/a/src/lib.rs
+++ b/beet/crates/a/src/lib.rs
@@ -10,2 +10,3 @@ mod a;
 mod a;
+mod b;
 mod c;
@@ -40,2 +41,2 @@ fn main() {
-	old();
+	new();
 }
diff --git a/beet/crates/a/src/b.rs b/beet/crates/a/src/b.rs
new file mode 100644
--- /dev/null
+++ b/beet/crates/a/src/b.rs
@@ -0,0 +1 @@
+pub fn b() {}
";

	/// The page of `markdown` above the patch, drawn on `machine`.
	fn draw(machine: &str, markdown: &str) -> (App, Entity) {
		let mut app = App::new();
		app.add_plugins(StylePlugin)
			.insert_resource(LocalMachine(Some(machine.into())));
		let world = app.world_mut();
		let page = world.spawn(Element::new("main")).id();
		let prose = world.spawn(ChildOf(page)).id();
		ParseContext::new(
			&mut world.entity_mut(prose),
			&MediaBytes::new_markdown(markdown),
		)
		.parse()
		.unwrap();
		let article = world.spawn(ChildOf(page)).id();
		ParseContext::new(
			&mut world.entity_mut(article),
			&MediaBytes::new_str(MediaType::Diff, PATCH_TEXT),
		)
		.parse()
		.unwrap();
		world.run_schedule(PostParseTree);
		(app, page)
	}

	/// Each link's href under `root`, in order.
	fn hrefs(world: &mut World, root: Entity) -> Vec<String> {
		world.with_state::<ElementQuery, _>(|elements| {
			elements
				.iter_descendants_inclusive(root)
				.filter(|view| view.tag() == "a")
				.filter_map(|view| {
					view.attribute("href")
						.and_then(|attr| attr.value.as_str().ok())
						.map(String::from)
				})
				.collect()
		})
	}

	#[beet_core::test]
	fn draws_files_and_tree() {
		let (mut app, page) = draw("rainbow-cat", "");
		let world = app.world_mut();
		let hrefs = hrefs(world, page);
		// the files' editor links, then the tree's
		hrefs
			.contains(
				&"zed://file/runners/r1/repos/beet/crates/a/src/lib.rs:41"
					.to_string(),
			)
			.xpect_true();
		hrefs
			.iter()
			.filter(|href| href.starts_with('#'))
			.cloned()
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"#beet/crates/a/src/lib.rs".to_string(),
				"#beet/crates/a/src/b.rs".into(),
			]);
		let html = world.with_state::<ElementQuery, _>(|elements| {
			elements
				.iter_descendants_inclusive(page)
				.filter_map(|view| {
					view.attribute("id")
						.and_then(|attr| attr.value.as_str().ok())
						.map(String::from)
				})
				.collect::<Vec<_>>()
		});
		html.xpect_eq(vec![
			"beet/crates/a/src/lib.rs".to_string(),
			"beet/crates/a/src/lib.rs:10".into(),
			"beet/crates/a/src/lib.rs:41".into(),
			"beet/crates/a/src/b.rs".into(),
			"beet/crates/a/src/b.rs:1".into(),
		]);
	}

	/// On another machine a file's path shows alone.
	#[beet_core::test]
	fn links_the_editor_on_its_machine_alone() {
		let (mut app, page) = draw("silver-fox", "");
		hrefs(app.world_mut(), page)
			.iter()
			.any(|href| href.starts_with("zed://"))
			.xpect_false();
	}

	/// A link into a file the patch holds lands on the hunk holding its line,
	/// else on the file's section, wherever the page is served.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	fn links_a_symbol_to_its_hunk() {
		let (mut app, page) = draw(
			"silver-fox",
			"[`main`](zed://file/runners/r1/repos/beet/crates/a/src/lib.rs:42) \
			 [`a`](zed://file/runners/r1/repos/beet/crates/a/src/lib.rs:2) \
			 [`other`](zed://file/runners/r1/repos/beet/crates/z.rs:2)",
		);
		hrefs(app.world_mut(), page)[..3].to_vec().xpect_eq(vec![
			"#beet/crates/a/src/lib.rs:41".to_string(),
			"#beet/crates/a/src/lib.rs".into(),
			"zed://file/runners/r1/repos/beet/crates/z.rs:2".into(),
		]);
	}

	#[beet_core::test]
	fn joins_lone_folders() {
		let patch = Patch::parse(PATCH_TEXT).unwrap();
		let tree = FileTree::of(&patch.repositories[0].files);
		tree.folders.len().xpect_eq(1);
		tree.folders[0].0.as_str().xpect_eq("crates/a/src");
		tree.folders[0].1.files.len().xpect_eq(2);
	}
}
