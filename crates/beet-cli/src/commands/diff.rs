use crate::commands::CompileRun;
use crate::commands::PackageParams;
use crate::commands::PackagePath;
use beet::prelude::*;

/// What changed between two versions of a package: each file, scene and
/// load set added, removed or changed by path with its cid on each side,
/// then each other component of the package record by def id. `--before`
/// and `--after` each name a release in the package's space, by version or
/// record cid, or the store uri of another copy of its sources, compiled
/// afresh; `--after` is the package's sources as they stand when absent.
/// `--bodies` adds each changed scene's entities and components
/// ([`SceneDiff`]), each at the `path:line` its source writes it, read by
/// parsing both sources again.
///
/// Where `--before` is a release, the version releasing `--after` over it
/// takes ([`NextRelease`]) and each change to what a dependent relies on.
///
/// `--view` loads both from their records and paints every public page of
/// each as plain charcell at `--cols` with each island's fallback, so it
/// renders the same on every machine, answering per route, changed routes
/// first: the text as a unified diff and each row painted otherwise
/// ([`CharcellDelta`]), so a theme change shows as colors moved with no
/// text moved. What differs on every build (a `?build=` stamp, an
/// integrity digest) is masked. `--png` (the `webdriver` feature) adds
/// each changed route captured in a headless browser, both packages' http
/// servers booted on an ephemeral port in turn, written before, after and
/// their delta to `--out`.
///
/// `--resolved` compares the package's sources with themselves as its
/// branch's patches leave them, in place of `--before` and `--after`: the
/// sources compiled with no patches against the compile laying the patches
/// the author keeps in the entry folder's `.beet/pds/`, each scene and
/// route a patch changes, then every patch with what it made of its scene,
/// the orphaned and shadowed among them ([`KeptPatches`]). The layers above
/// the branch's (the user's home, the user's space, the session) are each viewer's, never
/// the package's, so no diff of the package lays them.
///
/// The answer is a page ([`DataPage`]), markdown piped so a pull request
/// takes it as it stands, and with `--accept=application/json` the
/// [`PackageDiff`]. A difference exits non-zero, under `--view` a changed
/// route.
///
/// ```sh
/// beet diff examples/beetmania --before=0.1.0
/// beet diff examples/beetmania --resolved --view
/// beet diff site --before=fs:../main --bodies
/// beet diff examples/beetmania --before=0.1.0 --view
/// beet diff examples/beetmania --before=0.1.0 --png --out=/tmp/beetmania-diff
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn Diff(
	package: Params<PackagePath>,
	/// The package as it was: a release by version or record cid, or the
	/// store uri of another copy of its sources, ie `fs:../main`; required
	/// unless `--resolved`.
	#[param]
	before: Option<String>,
	/// The package as it is, as `--before`; its sources as they stand when
	/// absent.
	#[param]
	after: Option<String>,
	/// The branch compiled, `main` when absent.
	#[param]
	branch: Option<BranchName>,
	/// The sources against themselves with the branch's patches laid, in
	/// place of `--before` and `--after`.
	#[param]
	resolved: bool,
	/// Each changed scene's entities and components, at their lines.
	#[param]
	bodies: bool,
	/// Every public page of both painted and compared per route.
	#[param]
	view: bool,
	/// The width `--view` paints at, in columns, 80 when absent.
	#[param]
	cols: Option<u32>,
	/// `--view`, and each changed route captured in a browser as pngs.
	#[param]
	png: bool,
	/// The directory `--png` writes into, default `<package>-diff` in the
	/// working directory.
	#[param]
	out: Option<SmolPath>,
	cx: ActionContext<RequestParts>,
) -> Result<DataPage<PackageDiff>> {
	let source = cx.world().with(PackageStore::get).await?;
	let current =
		DiffSide::compile(&cx, source, &package, &branch, "sources").await?;
	let (before, after) = match (resolved, before, after) {
		(true, None, None) => {
			let patched = DiffSide::patched(&cx, &package, &branch).await?;
			(current, patched)
		}
		(true, ..) => {
			return Err(HttpError::bad_request(
				"`--resolved` compares the sources with their patches, in \
				 place of `--before` and `--after`",
			)
			.into());
		}
		(false, None, _) => {
			return Err(HttpError::bad_request(
				"`--before` names what the package was: a release, or the \
				 store uri of another copy of its sources (or `--resolved`)",
			)
			.into());
		}
		(false, Some(before), after) => {
			let before =
				DiffSide::resolve(&cx, &current, &package, &branch, &before)
					.await?;
			let after = match after {
				Some(after) => {
					DiffSide::resolve(&cx, &current, &package, &branch, &after)
						.await?
				}
				None => current,
			};
			(before, after)
		}
	};
	let parsers = cx
		.world()
		.with(|world: &mut World| DocParsers::of(world))
		.await;
	let mut diff = PackageDiff::new(&parsers, &before, &after, bodies).await?;
	if resolved {
		diff.patches = after.patches()?;
	}
	let view = view || png;
	if view {
		let render = PageRender::new(vec![MediaType::Charcell])
			.with_cols(Some(cols.unwrap_or(80)))
			.with_island_fallbacks(true);
		diff.views = RouteView::compare(
			&before.views(&cx, &render).await?,
			&after.views(&cx, &render).await?,
		);
	}
	if png {
		let out = match out {
			Some(out) => AbsPath::new(out)?,
			None => AbsPath::new(format!(
				"{}-diff",
				crate::commands::package_name(package.as_smol_path())?
			))?,
		};
		diff.images =
			PackageDiff::write_pngs(&cx, &before, &after, &diff.views, &out)
				.await?;
	}
	let differs = match view {
		true => diff.views.iter().any(RouteView::changed),
		false => !diff.differences.is_empty(),
	};
	let status = match differs {
		true => StatusCode::UNPROCESSABLE_CONTENT,
		false => StatusCode::OK,
	};
	DataPage::new(&cx.caller, diff.scene(), diff)
		.await?
		.with_answer_status(status)
		.xok()
}

/// The answer of [`Diff`]: what was compared, and each difference.
#[derive(Debug, Clone, Serialize)]
pub struct PackageDiff {
	/// What the package was, ie `release 0.1.0`.
	pub before: String,
	/// What it is.
	pub after: String,
	/// Each difference, files, scenes, load sets then components.
	pub differences: Vec<DiffEntry>,
	/// Where `before` is a release with no prerelease, the release `after`
	/// would be over it.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub release: Option<NextRelease>,
	/// Under `--view`, every route either paints, changed routes first.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub views: Vec<RouteView>,
	/// Under `--png`, each image written.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub images: Vec<String>,
	/// Under `--resolved`, each patch the branch keeps as its target, op and
	/// status, ie `main.bsx#0/org.beet.ui#theme {"set":{..}} applied`.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub patches: Vec<String>,
}

/// One route of a [`PackageDiff`] under `--view`.
#[derive(Debug, Clone, Serialize)]
pub struct RouteView {
	/// The route, ie `/recipes/borscht`.
	pub route: SmolStr,
	/// Its plain charcell as a unified diff, empty where no glyph moved.
	pub text: String,
	/// Each run of rows painted otherwise, ie
	/// `rows 1-2: 14 cells restyled, fg #9C1F4A -> fg #1F4A9C`.
	pub restyled: Vec<String>,
}

/// One difference of a [`PackageDiff`].
#[derive(Debug, Clone, Serialize)]
pub struct DiffEntry {
	/// `file`, `scene`, `load set` or `component`.
	pub kind: SmolStr,
	/// The path in the package, or a component's def id.
	pub path: SmolStr,
	/// Its cid before, absent where it was absent.
	pub before: Option<SmolStr>,
	/// Its cid after.
	pub after: Option<SmolStr>,
	/// A changed scene's changes under `--bodies`, each with where its
	/// source writes it.
	pub changes: Vec<String>,
}

impl PackageDiff {
	async fn new(
		parsers: &DocParsers,
		before: &DiffSide,
		after: &DiffSide,
		bodies: bool,
	) -> Result<Self> {
		let mut differences = Vec::new();
		for difference in PackageContent::of(&before.record, &before.files)?
			.differences(&PackageContent::of(&after.record, &after.files)?)
		{
			let cid =
				|cid: Option<Cid>| cid.map(|cid| SmolStr::new(cid.to_string()));
			let entry = |kind: &str, path: &FwdPath, from, to| DiffEntry {
				kind: kind.into(),
				path: path.to_string().into(),
				before: cid(from),
				after: cid(to),
				changes: Vec::new(),
			};
			let entry = match difference {
				ContentDifference::File {
					path,
					before,
					after,
				} => entry("file", &path, before, after),
				ContentDifference::Scene {
					path,
					before: from,
					after: to,
				} => {
					let mut scene = entry("scene", &path, from, to);
					if bodies {
						scene.changes =
							Self::scene_changes(parsers, before, after, &path)
								.await?;
					}
					scene
				}
				ContentDifference::LoadSet {
					path,
					before,
					after,
				} => entry("load set", &path, before, after),
				ContentDifference::Component(def) => DiffEntry {
					kind: "component".into(),
					path: def.as_str().into(),
					before: None,
					after: None,
					changes: Vec::new(),
				},
			};
			differences.push(entry);
		}
		Self {
			before: before.label.clone(),
			after: after.label.clone(),
			differences,
			release: after.release_over(before).await?,
			views: Vec::new(),
			images: Vec::new(),
			patches: Vec::new(),
		}
		.xok()
	}

	/// The changes of the scene at `path`, each at the line its source,
	/// parsed again, writes it: the second side's for what it holds, the
	/// first's for what it dropped.
	async fn scene_changes(
		parsers: &DocParsers,
		before: &DiffSide,
		after: &DiffSide,
		path: &FwdPath,
	) -> Result<Vec<String>> {
		let (old, new) = (
			before.document(parsers, path).await?,
			after.document(parsers, path).await?,
		);
		let body = |document: &Option<(SceneBody, Option<DocumentSource>)>| {
			document
				.as_ref()
				.map(|(body, _)| body.clone())
				.unwrap_or_else(|| SceneBody::root(default()))
		};
		let position =
			|document: &Option<(SceneBody, Option<DocumentSource>)>,
			 entity: &EntityKey| {
				document
					.as_ref()
					.and_then(|(_, source)| source.as_ref())
					.and_then(|source| source.position(entity))
			};
		SceneDiff::new(&body(&old), &body(&new))
			.changes()
			.iter()
			.map(|change| {
				let place = match change {
					SceneChange::Removed { entity, .. }
					| SceneChange::ComponentRemoved {
						entity: Some(entity),
						..
					} => position(&old, entity),
					SceneChange::Inserted { entity, .. }
					| SceneChange::Moved { entity, .. }
					| SceneChange::ComponentAdded {
						entity: Some(entity),
						..
					}
					| SceneChange::ComponentChanged {
						entity: Some(entity),
						..
					} => position(&new, entity),
					_ => None,
				};
				match place {
					Some(place) => format!("{place}: {change}"),
					None => format!("{path}: {change}"),
				}
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// Each changed route of `views` captured on both sides, written to
	/// `out` as `<route>.before.png`, `.after.png` and `.delta.png`, the
	/// home page `index`, answering each path written.
	#[cfg(feature = "webdriver")]
	async fn write_pngs(
		cx: &ActionContext<RequestParts>,
		before: &DiffSide,
		after: &DiffSide,
		views: &[RouteView],
		out: &AbsPath,
	) -> Result<Vec<String>> {
		let routes = views
			.iter()
			.filter(|view| view.changed())
			.map(|view| FwdPath::new(view.route.trim_start_matches('/')))
			.collect::<Result<Vec<_>, _>>()?;
		if routes.is_empty() {
			return Ok(Vec::new());
		}
		let (first, second) = (
			before.shots(cx, &routes).await?,
			after.shots(cx, &routes).await?,
		);
		let mut written = Vec::new();
		for ((route, first), second) in routes.iter().zip(first).zip(second) {
			let name = match route.as_str() {
				"" => "index",
				route => route,
			};
			let delta =
				crate::commands::diff_png::PageShots::delta(&first, &second)?;
			for (side, bytes) in
				[("before", first), ("after", second), ("delta", delta)]
			{
				let file = out.join(format!("{name}.{side}.png"));
				fs_ext::write_async(&file, bytes).await?;
				written.push(file.to_string());
			}
		}
		written.xok()
	}

	/// Without the `webdriver` feature nothing captures a page.
	#[cfg(not(feature = "webdriver"))]
	async fn write_pngs(
		_cx: &ActionContext<RequestParts>,
		_before: &DiffSide,
		_after: &DiffSide,
		_views: &[RouteView],
		_out: &AbsPath,
	) -> Result<Vec<String>> {
		bevybail!(
			"`--png` captures pages in a browser: enable the `webdriver` feature"
		)
	}

	/// The page: what was compared, then a list per difference, a scene's
	/// changes nested beneath it.
	fn scene(&self) -> impl Bundle {
		let summary = match self.differences.len() {
			0 => format!("{} is {}", self.after, self.before),
			count => format!(
				"{} differs from {}: {count} difference(s)",
				self.after, self.before
			),
		};
		let items = self
			.differences
			.iter()
			.map(|entry| {
				let cid = |cid: &Option<SmolStr>| {
					cid.clone().unwrap_or_else(|| "absent".into())
				};
				let line = match entry.kind.as_str() {
					"component" => format!("component {} changed", entry.path),
					kind => format!(
						"{kind} {}: {} -> {}",
						entry.path,
						cid(&entry.before),
						cid(&entry.after)
					),
				};
				let changes = entry
					.changes
					.iter()
					.map(|change| rsx! { <li>{change.clone()}</li> })
					.collect::<Vec<_>>();
				match changes.is_empty() {
					true => rsx! { <li>{line}</li> }.any_bundle(),
					false => {
						rsx! { <li>{line}<ul>{changes}</ul></li> }.any_bundle()
					}
				}
			})
			.collect::<Vec<_>>();
		rsx! {
			<>
				<p>{summary}</p>
				<ul>{items}</ul>
				{self.release.as_ref().map(crate::commands::next_release)}
				{self.patches_scene()}
				{self.views_scene()}
				{self.images_scene()}
			</>
		}
	}

	/// Under `--view`, how many routes changed, then a list per route, each
	/// changed one with its text diff and restyled rows.
	fn views_scene(&self) -> Option<impl Bundle> {
		if self.views.is_empty() {
			return None;
		}
		let changed = self.views.iter().filter(|view| view.changed()).count();
		let summary =
			format!("{changed} of {} route(s) changed", self.views.len());
		let items = self
			.views
			.iter()
			.map(|view| match view.changed() {
				false => {
					rsx! { <li>{format!("{} unchanged", view.route)}</li> }
						.any_bundle()
				}
				true => {
					let restyled = view
						.restyled
						.iter()
						.map(|row| rsx! { <li>{row.clone()}</li> })
						.collect::<Vec<_>>();
					let text = (!view.text.is_empty())
						.then(|| rsx! { <pre>{view.text.clone()}</pre> });
					rsx! {
						<li><p>{view.route.clone()}</p>{text}<ul>{restyled}</ul></li>
					}
					.any_bundle()
				}
			})
			.collect::<Vec<_>>();
		rsx! {
			<>
				<p>{summary}</p>
				<ul>{items}</ul>
			</>
		}
		.xsome()
	}
}

impl PackageDiff {
	/// Under `--resolved`, every patch the branch keeps and its status.
	fn patches_scene(&self) -> Option<impl Bundle> {
		if self.patches.is_empty() {
			return None;
		}
		let items = self
			.patches
			.iter()
			.map(|patch| rsx! { <li>{patch.clone()}</li> })
			.collect::<Vec<_>>();
		rsx! {
			<>
				<p>{format!("the branch keeps {} patch(es)", self.patches.len())}</p>
				<ul>{items}</ul>
			</>
		}
		.xsome()
	}

	/// Under `--png`, each image written.
	fn images_scene(&self) -> Option<impl Bundle> {
		if self.images.is_empty() {
			return None;
		}
		let items = self
			.images
			.iter()
			.map(|image| rsx! { <li>{image.clone()}</li> })
			.collect::<Vec<_>>();
		rsx! {
			<>
				<p>{format!("wrote {} image(s)", self.images.len())}</p>
				<ul>{items}</ul>
			</>
		}
		.xsome()
	}
}

impl RouteView {
	/// What differs on every build of one package, masked so a rebuild
	/// paints the same: a `?build=` stamp and a subresource integrity digest.
	const MASKED: &[&str] = &["?build=", "sha256-", "sha384-", "sha512-"];

	/// Whether a glyph or a style moved.
	fn changed(&self) -> bool {
		!self.text.is_empty() || !self.restyled.is_empty()
	}

	/// Every route either side paints compared, changed routes first, a
	/// route one side lacks compared with a blank page.
	fn compare(
		before: &BTreeMap<FwdPath, CharcellView>,
		after: &BTreeMap<FwdPath, CharcellView>,
	) -> Vec<Self> {
		let blank = CharcellView::default();
		let mut views = before
			.keys()
			.chain(after.keys())
			.collect::<BTreeSet<_>>()
			.into_iter()
			.map(|route| {
				let delta = before
					.get(route)
					.unwrap_or(&blank)
					.diff(after.get(route).unwrap_or(&blank));
				Self {
					route: route.with_leading_slash().into(),
					text: delta.text,
					restyled: delta
						.restyled
						.iter()
						.map(ToString::to_string)
						.collect(),
				}
			})
			.collect::<Vec<_>>();
		// stable, so each half keeps its route order
		views.sort_by_key(|view| !view.changed());
		views
	}

	/// `text` with each [`MASKED`](Self::MASKED) value replaced by `…`.
	fn mask(text: &str) -> String {
		let (mut out, mut rest) = (String::new(), text);
		while let Some((index, marker)) = Self::MASKED
			.iter()
			.filter_map(|marker| {
				rest.find(marker).map(|index| (index, *marker))
			})
			.min()
		{
			out.push_str(&rest[..index + marker.len()]);
			out.push('…');
			rest = rest[index + marker.len()..].trim_start_matches(
				|char: char| {
					char.is_ascii_alphanumeric() || "+/=_-".contains(char)
				},
			);
		}
		out.push_str(rest);
		out
	}
}

/// One side of a [`Diff`]: a package record and the space its records and
/// blobs are read from.
struct DiffSide {
	/// How the answer names it.
	label: String,
	/// The package record or release.
	record: EntityBodyRecord,
	/// Every file its tree holds.
	files: FileIndex,
	/// The space holding its scenes and blobs.
	space: Pds,
	/// The package's name.
	name: PackageName,
	/// The branch or release `record` is.
	variant: PackageVariant,
}

impl DiffSide {
	/// The side `record` in `space` is, its tree read.
	async fn new(
		label: String,
		record: RecordEntry,
		space: Pds,
		name: PackageName,
		variant: PackageVariant,
	) -> Result<Self> {
		let record = EntityBodyRecord::try_from(record.value)?;
		Self {
			label,
			files: FolderStore::new(space.clone()).files_of(&record).await?,
			record,
			space,
			name,
			variant,
		}
		.xok()
	}

	/// The package at `path` of `source`, compiled afresh.
	async fn compile(
		cx: &ActionContext<RequestParts>,
		source: BlobStore,
		path: &FwdPath,
		branch: &Option<BranchName>,
		label: &str,
	) -> Result<Self> {
		let run =
			CompileRun::in_memory(cx, source, path, branch.clone()).await?;
		let compiled = run.compile().await?;
		let record = run.package_record(&compiled).await?;
		Self::new(
			label.into(),
			record,
			run.pds.package_space(compiled.package.name.as_str())?,
			compiled.package.name,
			PackageVariant::Branch(compiled.branch),
		)
		.await
	}

	/// The package at `path` of the package store, compiled into its entry
	/// folder's `.beet/pds/` as a launch compiles it, laying the patches
	/// its author keeps there.
	async fn patched(
		cx: &ActionContext<RequestParts>,
		path: &FwdPath,
		branch: &Option<BranchName>,
	) -> Result<Self> {
		let run = CompileRun::new(cx, path, branch.clone(), false).await?;
		let compiled = run.compile().await?;
		let record = run.package_record(&compiled).await?;
		Self::new(
			"sources with the branch's patches".into(),
			record,
			run.pds.package_space(compiled.package.name.as_str())?,
			compiled.package.name,
			PackageVariant::Branch(compiled.branch),
		)
		.await
	}

	/// The release this side would be over `before`, `None` where that is no
	/// release a version follows from.
	async fn release_over(&self, before: &Self) -> Result<Option<NextRelease>> {
		let PackageVariant::Version(newest) = &before.variant else {
			return None.xok();
		};
		if newest.is_prerelease() {
			return None.xok();
		}
		let basis = ReleaseBasis::between(
			newest.clone(),
			(&before.space, &before.record, &before.files),
			(&self.space, &self.record, &self.files),
		)
		.await?;
		let declared = self.record.get::<Package>()?.version;
		NextRelease {
			package: self.name.clone(),
			version: basis.version(&declared),
			basis,
		}
		.xsome()
		.xok()
	}

	/// Each patch this side's record keeps, as its target, op and status.
	fn patches(&self) -> Result<Vec<String>> {
		self.record
			.try_get::<KeptPatches>()?
			.unwrap_or_default()
			.0
			.iter()
			.map(|kept| {
				let patch = kept.read()?;
				format!(
					"{} {} {}",
					patch.target(),
					patch.op_value().to_json_string(),
					kept.status
				)
				.xok()
			})
			.collect()
	}

	/// The side `name` names: a store uri's sources compiled afresh, else a
	/// release of the package `current` compiled.
	async fn resolve(
		cx: &ActionContext<RequestParts>,
		current: &DiffSide,
		path: &FwdPath,
		branch: &Option<BranchName>,
		name: &str,
	) -> Result<Self> {
		if Cid::parse(name).is_err()
			&& let Ok(uri) = StoreUri::parse(name)
			&& name.contains(':')
		{
			let source = BlobStoreProvider::from_uri(&uri)?.into_blob_store();
			return Self::compile(cx, source, path, branch, name).await;
		}
		let package =
			current.record.try_get::<Package>()?.ok_or_else(|| {
				bevyhow!("the compiled package record names no package")
			})?;
		let source = cx.world().with(PackageStore::get).await?;
		let entry = PackageCompiler::entry_in(
			&cx.world()
				.with(|world: &mut World| DocParsers::of(world))
				.await,
			&source,
			path,
		)
		.await?;
		let (root, _) = PackageCompiler::package_root(&source, &entry);
		let space = PackageLoader::local_pds(&root)
			.package_space(package.name.as_str())?;
		let record =
			CompileRun::release_of(&space, &package.name, name).await?;
		let version = EntityBodyRecord::try_from(record.value.clone())?
			.try_get::<Package>()?
			.ok_or_else(|| bevyhow!("release `{name}` names no package"))?
			.version;
		Self::new(
			format!("release {name}"),
			record,
			space,
			package.name,
			PackageVariant::Version(version),
		)
		.await
	}

	/// The scene at `path` as this side shows it, resolved, and where the
	/// file is one this side holds its source parsed again for its
	/// positions; `None` where the side has no such scene.
	async fn document(
		&self,
		parsers: &DocParsers,
		path: &FwdPath,
	) -> Result<Option<(SceneBody, Option<DocumentSource>)>> {
		let Some(file) = self.files.get(path) else {
			return Ok(None);
		};
		let Some(scene) = file.scene.clone().map(SceneRef::resolved) else {
			return Ok(None);
		};
		let body = MediaType::Postcard
			.deserialize::<SceneBody>(&self.blob(&scene.record.body).await?)?;
		let source = MediaBytes::new(
			MediaType::from_path(path.as_str()),
			self.blob(&file.blob.cid).await?,
		);
		Some((body, parsers.read(&source, Some(path)).ok())).xok()
	}

	/// Every public page of this side painted as `render` asks, by route:
	/// its package loaded from its records into the caller's world, painted,
	/// then released.
	async fn views(
		&self,
		cx: &ActionContext<RequestParts>,
		render: &PageRender,
	) -> Result<BTreeMap<FwdPath, CharcellView>> {
		let world = cx.world();
		let root = self.load(&world).await?;
		let views = Self::paint(&world, root, render).await;
		Self::release(&world, root).await;
		views
	}

	/// Each of `routes` captured as a png ([`PageShots`]), its package
	/// loaded from its records into the caller's world, then released.
	///
	/// [`PageShots`]: crate::commands::diff_png::PageShots
	#[cfg(feature = "webdriver")]
	async fn shots(
		&self,
		cx: &ActionContext<RequestParts>,
		routes: &[FwdPath],
	) -> Result<Vec<beet::exports::bytes::Bytes>> {
		let world = cx.world();
		let root = self.load(&world).await?;
		let shots =
			crate::commands::diff_png::PageShots::capture(&world, root, routes)
				.await;
		Self::release(&world, root).await;
		shots
	}

	/// This side's package loaded from its records onto `world` inert,
	/// answering its root.
	async fn load(&self, world: &AsyncWorld) -> Result<Entity> {
		let resolved = ResolvedEntry::records(PdsStore::new(
			self.space.clone(),
			self.name.clone(),
			self.variant.clone(),
		));
		PackageParams::load_resolved(world, &resolved).await
	}

	/// Despawn the package loaded at `root`.
	async fn release(world: &AsyncWorld, root: Entity) {
		world
			.with(move |world: &mut World| {
				world.despawn(root);
			})
			.await;
	}

	/// Each public page of the package loaded at `root`, painted.
	async fn paint(
		world: &AsyncWorld,
		root: Entity,
		render: &PageRender,
	) -> Result<BTreeMap<FwdPath, CharcellView>> {
		let is_prod = BootstrapConfig::get().is_prod();
		let (router, paths) = world
			.with(move |world: &mut World| -> Result<_> {
				let router = world
					.run_system_cached_with::<_, Result<Entity>, _, _>(
						find_router,
						root,
					)??;
				let paths =
					RouteTree::of(world, root)?.public_pages(world, is_prod);
				(router, paths).xok()
			})
			.await?;
		let router = world.entity(router);
		let mut views = BTreeMap::new();
		for path in paths {
			let view =
				render.view(&router, &path).await?.map_text(RouteView::mask);
			views.insert(path, view);
		}
		views.xok()
	}

	/// The blob `cid` names in this side's space.
	async fn blob(&self, cid: &Cid) -> Result<Vec<u8>> {
		self.space
			.get_blob(cid)
			.await?
			.map(|bytes| bytes.to_vec())
			.ok_or_else(|| {
				bevyhow!("{} holds no blob {cid}", self.space.describe())
			})
	}
}

#[cfg(test)]
mod test {
	use crate::commands::compile::test::*;
	use beet::prelude::*;

	/// `diff` against a release and against another copy of the sources:
	/// nothing for the same package, then the changed page's file, scene
	/// and load set, and with `--bodies` its heading at the line it is
	/// written.
	#[beet::test]
	async fn diffs_a_package() {
		let (mut world, host, site) = site_world();
		let path = |path: &str| site.path().join(path);
		edit(
			&site,
			"main.bsx",
			"",
			r#"<Package name="clean" version="0.1.0"/>"#,
		);
		let copy = TempDir::new().unwrap();
		fs_ext::copy_recursive(site.path(), copy.path()).unwrap();
		run(&mut world, host, "release .").await;
		let unchanged = call(&mut world, host, "diff . --before=0.1.0").await;
		unchanged.status().xpect_eq(StatusCode::OK);
		unchanged
			.text()
			.await
			.unwrap()
			.xpect_contains("sources is release 0.1.0")
			.xpect_contains("released now: clean@0.1.0, unchanged from 0.1.0");

		fs_ext::write(
			path("routes/about.md"),
			"+++\ntitle = \"About\"\n+++\n\n# Abouts",
		)
		.unwrap();
		for before in ["0.1.0".to_string(), format!("fs:{}", copy.path())] {
			let response = call(
				&mut world,
				host,
				&format!("diff . --before={before} --bodies"),
			)
			.await;
			response
				.status()
				.xpect_eq(StatusCode::UNPROCESSABLE_CONTENT);
			response
				.text()
				.await
				.unwrap()
				.xpect_contains("file routes/about.md: ")
				.xpect_contains("scene routes/about.md: ")
				.xpect_contains("load set routes/about.md: ")
				.xpect_contains("routes/about.md:5:");
		}
	}

	/// The clean site, `setup` made then released as `0.1.0`, then
	/// `change` made, and `diff --view` against the release: its status and
	/// text.
	async fn view_diff(
		setup: impl FnOnce(&TempDir),
		change: impl FnOnce(&TempDir),
	) -> (StatusCode, String) {
		let (mut world, host, site) = site_world();
		edit(&site, "main.bsx", "", PACKAGE);
		setup(&site);
		run(&mut world, host, "release .").await;
		change(&site);
		let response =
			call(&mut world, host, "diff . --before=0.1.0 --view").await;
		(response.status(), response.text().await.unwrap())
	}

	const PACKAGE: &str = r#"<Package name="clean" version="0.1.0"/>"#;

	/// A heading edited changes only its route's view, and in text alone.
	#[beet::test]
	async fn views_only_the_route_edited() {
		let (status, text) = view_diff(
			|_| {},
			|site| edit(site, "routes/about.md", "# About", "# Abouts"),
		)
		.await;
		status.xpect_eq(StatusCode::UNPROCESSABLE_CONTENT);
		text.xpect_contains("1 of 2 route(s) changed")
			.xpect_contains("/ unchanged")
			.xpect_contains("@@ ")
			.xnot()
			.xpect_contains("restyled");
	}

	/// A theme color restyles every page and moves no text.
	#[beet::test]
	async fn views_a_theme_as_restyled_rows() {
		let layout = r#"{Layout(Document("templates/Layout.bsx"))}"#;
		let theme = |color: &str| {
			format!(
				r#"{{(Theme{{color:"{color}"}}, Layout(Document("templates/Layout.bsx")))}}"#
			)
		};
		let (status, text) = view_diff(
			|site| edit(site, "main.bsx", layout, &theme("#9c1f4a")),
			|site| edit(site, "main.bsx", &theme("#9c1f4a"), &theme("#1f4a9c")),
		)
		.await;
		status.xpect_eq(StatusCode::UNPROCESSABLE_CONTENT);
		text.xpect_contains("2 of 2 route(s) changed")
			.xpect_contains("cells restyled")
			.xnot()
			.xpect_contains("@@ ");
	}

	/// A runtime rebuilt changes its file and no page.
	#[beet::test]
	async fn views_a_rebuilt_runtime_as_unchanged() {
		let wasm = "runtime/web/browser/main.wasm";
		let (status, text) = view_diff(
			|site| {
				edit(
					site,
					"main.bsx",
					PACKAGE,
					r#"<Package name="clean" version="0.1.0"><Runtime name="web" platform="browser"/></Package>
<PackageIgnore paths=["runtime/"]/>"#,
				);
				edit(site, wasm, "", "module");
				edit(site, "runtime/web/browser/main.js", "", "export default 1");
			},
			|site| edit(site, wasm, "module", "module rebuilt"),
		)
		.await;
		status.xpect_eq(StatusCode::OK);
		text.xpect_contains(&format!("file {wasm}: "))
			.xpect_contains("0 of 2 route(s) changed");
	}

	/// `--png` writes before, after and delta images of the one route
	/// changed and of no other.
	#[beet::test(timeout_ms = 120_000)]
	#[ignore = "smoketest"]
	async fn writes_pngs_of_changed_routes() {
		let (before, after) = (beetmania_copy(), beetmania_copy());
		edit(
			&after,
			"routes/recipes/borscht.md",
			"# Borscht",
			"# Beet Borscht",
		);
		let out = TempDir::new().unwrap();
		let (mut world, host) = package_world(after.path());
		call(
			&mut world,
			host,
			&format!(
				"diff . --before=fs:{} --png --out={}",
				before.path(),
				out.path()
			),
		)
		.await
		.text()
		.await
		.unwrap()
		.xpect_contains("wrote 3 image(s)");
		for side in ["before", "after", "delta"] {
			let png = fs_ext::read(
				out.path().join(format!("recipes/borscht.{side}.png")),
			)
			.unwrap();
			raster_ext::png_size(&png).is_some().xpect_true();
		}
		fs_ext::exists(out.path().join("index.before.png"))
			.unwrap()
			.xpect_false();
	}

	/// `file` of `site` with its first `from` replaced by `to`, an empty
	/// `from` prepending `to`, a file absent read as empty.
	fn edit(site: &TempDir, file: &str, from: &str, to: &str) {
		let path = site.path().join(file);
		let text = fs_ext::read_to_string(&path).unwrap_or_default();
		text.contains(from).xpect_true();
		let text = match from.is_empty() {
			true => format!("{to}{text}"),
			false => text.replacen(from, to, 1),
		};
		fs_ext::write(&path, text).unwrap();
	}

	/// Beetmania with one recipe's heading and the theme color changed
	/// names exactly those two scenes, each change at the line it is
	/// written.
	#[beet::test]
	async fn diffs_beetmania() {
		let (before, after) = (beetmania_copy(), beetmania_copy());
		edit(
			&after,
			"routes/recipes/borscht.md",
			"# Borscht",
			"# Beet Borscht",
		);
		edit(
			&after,
			"main.bsx",
			r##"Theme{color:"#9c1f4a"}"##,
			r##"Theme{color:"#1f4a9c"}"##,
		);
		// where the example writes its theme today, so an edit above it
		// leaves the snapshot alone
		let theme = fs_ext::read_to_string(after.path().join("main.bsx"))
			.unwrap()
			.lines()
			.position(|line| line.contains("Theme{color:"))
			.unwrap() + 1;
		let (mut world, host) = package_world(after.path());
		let response = call(
			&mut world,
			host,
			&format!("diff . --before=fs:{} --bodies", before.path()),
		)
		.await;
		response
			.status()
			.xpect_eq(StatusCode::UNPROCESSABLE_CONTENT);
		response
			.text()
			.await
			.unwrap()
			.replace(&before.path().to_string(), "<before>")
			.replace(&format!("main.bsx:{theme}:"), "main.bsx:<theme>:")
			.lines()
			.map(mask_cids)
			.collect::<Vec<_>>()
			.join("\n")
			.xpect_snapshot();
	}

	/// The beetmania example's sources, without its compiled form or built
	/// runtimes, in a temp dir.
	fn beetmania_copy() -> TempDir {
		let source = AbsPath::new_workspace_rel("examples/beetmania").unwrap();
		let dir = TempDir::new().unwrap();
		for entry in ReadDir::all(&source).unwrap() {
			let name = path_ext::file_name(&entry)
				.unwrap()
				.to_string_lossy()
				.to_string();
			match (entry.is_dir(), name.as_str()) {
				(_, ".beet" | "runtime") => {}
				(true, _) => {
					fs_ext::copy_recursive(&entry, dir.path().join(&name))
						.unwrap();
				}
				(false, _) => {
					fs_ext::copy(&entry, dir.path().join(&name)).unwrap();
				}
			}
		}
		dir
	}

	/// `line` with each cid as `<cid>`, so a snapshot holds across builds.
	fn mask_cids(line: &str) -> String {
		line.split(' ')
			.map(|word| match word.starts_with("baf") {
				true => "<cid>",
				false => word,
			})
			.collect::<Vec<_>>()
			.join(" ")
	}
}
