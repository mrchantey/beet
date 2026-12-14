//! `edits/list`, `edits/set` and `edits/discard`: the patches a branch lays
//! over a package's sources.
use crate::commands::CompileRun;
use beet::prelude::*;

/// Lists the patches a package's branch lays over its sources
/// ([`LinkedPackage::patch_report`]): each edit an editor wrote, which every
/// compile lays over its document's scene until it is discarded, by its
/// target and change, whether it applied, is shadowed or is orphaned, and
/// the scene it was made against beside the one it resolves against, so a
/// source that changed under it says so. The package is compiled first, as a
/// launch compiles it, into the entry folder's `.beet/pds/`:
///
/// ```sh
/// beet edits/list examples/ui/scene_editor.bsx
/// ```
#[action(route = "edits/list/*package")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn EditsList(
	/// The branch whose patches are listed, `main` when absent.
	#[param]
	branch: Option<BranchName>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let entry = FwdPath::new(crate::commands::package_arg(&cx.input)?)?;
	let linked = PackageEdits::open(&cx, &entry, branch).await?;
	let reports = linked.patch_report().await?;
	if reports.is_empty() {
		return format!(
			"`{}` keeps no edits\n",
			linked.package().package().name
		)
		.xok();
	}
	reports
		.iter()
		.map(|report| format!("{report}\n"))
		.collect::<String>()
		.xok()
}

/// Sets fields at a scoped address, writing one patch on the branch as the
/// scene editor writes one ([`LinkedPackage::put_patch`]): `--value` is the
/// json set there, merged over what a patch already sets at that target, ie
/// `{"hue":300}` for a component's field or `"Hi"` for a text node's value.
/// The document is a path in the package store, its package the nearest
/// above it, so an agent edits a package as its editor would with no
/// browser; an address reaching nothing is refused, never kept orphaned,
/// and a runtime following the package shows the change:
///
/// ```sh
/// beet edits/set 'examples/beetmania/main.bsx#0/CliServer.0/Router.0/Route.2/Router.0/org.beet.ui#theme' --value='{"color":"#1f4a9c"}'
/// ```
#[action(route = "edits/set/*target")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn EditsSet(
	/// The json set at the target, ie `{"hue":300}` or `"Hi"`.
	#[param]
	value: String,
	/// The branch the patch is written on, `main` when absent.
	#[param]
	branch: Option<BranchName>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let value = Value::parse_json(&value).map_err(|err| {
		HttpError::bad_request(format!(
			"`--value` is json, a string quoted, ie `--value='\"Hi\"'`: {err}"
		))
	})?;
	let edit = PackageEdit::of(&cx, branch).await?;
	let Some(scope) = edit.scope else {
		return Err(HttpError::bad_request(format!(
			"`{}` names no place or component: a target is `<document>#<address>`",
			edit.target
		))
		.into());
	};
	let target = SceneAddress::parse(&edit.target, AddressRoot::Scene)
		.map_err(|err| HttpError::bad_request(err.to_string()))?;
	let kept = edit
		.linked
		.put_patch(&edit.parsers, PatchRecord::new(target, PatchOp::Set(value)))
		.await?;
	let patch = kept.read()?;
	format!(
		"set {} at `{}#{scope}`, {}\n",
		patch.op_value().to_json_string(),
		edit.document,
		kept.status
	)
	.xok()
}

/// Discards the patches at a target, restoring what the source compiles to
/// ([`LinkedPackage::discard_patches`]): a document's path discards every
/// patch of it, a patch's target as `edits/list` prints it the one patch
/// there. The document is a path in the package store, its package the
/// nearest above it, and a runtime following the package reloads the
/// document's instances:
///
/// ```sh
/// beet edits/discard examples/ui/scene_editor/scene.bsx
/// ```
#[action(route = "edits/discard/*target")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn EditsDiscard(
	/// The branch whose patches are discarded, `main` when absent.
	#[param]
	branch: Option<BranchName>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let edit = PackageEdit::of(&cx, branch).await?;
	let target = &edit.target;
	let held = edit
		.linked
		.package()
		.patches()
		.of(&edit.document)
		.iter()
		.any(|stored| {
			edit.scope.is_none()
				|| &stored.patch().target().to_string() == target
		});
	if !held {
		return Err(HttpError::bad_request(format!(
			"`{target}` holds no edit to discard, `beet edits/list` lists them"
		))
		.into());
	}
	let count = edit.linked.discard_patches(&edit.parsers, target).await?;
	format!("discarded {count} {} at `{target}`\n", match count {
		1 => "patch",
		_ => "patches",
	})
	.xok()
}

/// The package the edit verbs read and write.
struct PackageEdits;

impl PackageEdits {
	/// The package entered at `entry` in the package store, its `branch`
	/// compiled as a launch compiles it, into its own folder's
	/// `.beet/pds/` where a runtime writes its patches, which the compile
	/// lays over its scenes, then linked.
	async fn open(
		cx: &ActionContext<RequestParts>,
		entry: &FwdPath,
		branch: Option<BranchName>,
	) -> Result<LinkedPackage> {
		let run = CompileRun::new(cx, entry, branch, false).await?;
		LinkedPackage::compile(
			&cx.world(),
			&run.root,
			&run.entry,
			BlobCache::new(BlobStore::temp()),
		)
		.await
	}
}

/// The target an edit verb names, `*target`: a document's path in the
/// package store, then `#` and a scoped address within it where one is
/// given, and the package the document is of.
struct PackageEdit {
	/// The package, linked as [`PackageEdits::open`] links it.
	linked: LinkedPackage,
	/// The document, relative to its package.
	document: FwdPath,
	/// The address within it, after `#`.
	scope: Option<SmolStr>,
	/// The target relative to its package, ie `main.bsx#0/org.beet.ui#theme`.
	target: String,
	parsers: DocParsers,
}

impl PackageEdit {
	/// The target the request names, its package the nearest above its
	/// document, `branch` of it linked.
	async fn of(
		cx: &ActionContext<RequestParts>,
		branch: Option<BranchName>,
	) -> Result<Self> {
		let target = crate::commands::path_arg(&cx.input, "target", "target")?;
		let (document, scope) = match target.split_once('#') {
			Some((document, scope)) => (document, Some(SmolStr::new(scope))),
			None => (target.as_str(), None),
		};
		let document = FwdPath::new(document)?;
		let (source, parsers) = cx
			.world()
			.with(|world: &mut World| -> Result<_> {
				(PackageStore::get(world)?, DocParsers::of(world)).xok()
			})
			.await?;
		let entry = PackageCompiler::new(
			parsers.clone(),
			PackageLoader::local_pds(&source),
		)
		.entry_above(&source, &document)
		.await?;
		let linked = PackageEdits::open(cx, &entry, branch).await?;
		let document = entry
			.parent()
			.and_then(|folder| document.strip_prefix(&folder))
			.unwrap_or(document);
		let target = match &scope {
			Some(scope) => format!("{document}#{scope}"),
			None => document.to_string(),
		};
		Self {
			linked,
			document,
			scope,
			target,
			parsers,
		}
		.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Run `args` on `host`.
	async fn call(
		world: &mut World,
		host: Entity,
		args: &str,
	) -> Result<Response> {
		world
			.entity_mut(host)
			.call::<Request, Response>(
				Request::from_cli_args(CliArgs::parse(args))
					.with_header::<header::Accept>(vec![MediaType::Text]),
			)
			.await
	}

	/// Run `args` on `host`, answering the text.
	async fn run(world: &mut World, host: Entity, args: &str) -> String {
		call(world, host, args).await.unwrap().unwrap_str().await
	}

	/// The edit verbs over a package store holding the package `card/`, its
	/// card edited: list its patches, list its source moving under them,
	/// discard one by target, then the rest by document.
	#[beet::test]
	async fn lists_and_discards_an_edit() {
		let mut world = crate::commands::render_world();
		let source = BlobStore::temp();
		for (path, text) in [
			("card/Card.bsx", "<i>one</i><b>x</b>"),
			(
				"card/main.bsx",
				r#"<main><Instance document="./Card"/></main>"#,
			),
		] {
			source
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		world.spawn((source.clone(), PackageStore));
		let host = world
			.spawn((Router, children![EditsList, EditsDiscard]))
			.id();
		run(&mut world, host, "edits/list card")
			.await
			.xpect_contains("keeps no edits");

		// an edit, as the scene editor writes one
		let card = source.with_subfolder(fwd_path!("card"));
		let linked = world
			.run_async_local_then(async move |world| {
				LinkedPackage::compile(
					&world,
					&card,
					&fwd_path!("main.bsx"),
					BlobCache::new(BlobStore::temp()),
				)
				.await
			})
			.await
			.unwrap();
		let body = DocParsers::of(&world)
			.body(&MediaBytes::new_bsx("<i>two</i><b>y</b>"))
			.unwrap();
		linked
			.write_patches(
				&DocParsers::of(&world),
				&fwd_path!("Card.bsx"),
				&body,
			)
			.await
			.unwrap();
		let listed = run(&mut world, host, "edits/list card").await;
		listed.lines().count().xpect_eq(2);
		listed
			.clone()
			.xpect_contains(r#"{"set":"two"} applied"#)
			.xpect_contains(r#"{"set":"y"} applied"#)
			.xnot()
			.xpect_contains("the source changed under it");

		source
			.insert(
				&fwd_path!("card/Card.bsx"),
				"<i>three</i><b>x</b>".to_string(),
			)
			.await
			.unwrap();
		run(&mut world, host, "edits/list card")
			.await
			.xpect_contains("the source changed under it");
		// one patch by its target, as the list prints it
		let target = listed
			.lines()
			.find(|line| line.contains(r#"{"set":"y"}"#))
			.and_then(|line| line.split_once(' '))
			.map(|(target, _)| target.to_string())
			.unwrap();
		run(&mut world, host, &format!("edits/discard card/{target}"))
			.await
			.xpect_contains("discarded 1 patch at `Card.bsx#");
		run(&mut world, host, "edits/list card")
			.await
			.lines()
			.count()
			.xpect_eq(1);
		run(&mut world, host, "edits/discard card/Card.bsx")
			.await
			.xpect_contains("discarded 1 patch at `Card.bsx`");
		run(&mut world, host, "edits/list card")
			.await
			.xpect_contains("keeps no edits");
		let refused = call(&mut world, host, "edits/discard card/Card.bsx")
			.await
			.unwrap();
		refused.status().xpect_eq(StatusCode::BAD_REQUEST);
		refused
			.text()
			.await
			.unwrap()
			.xpect_contains("holds no edit");
	}

	/// A theme edited from the CLI as the scene editor edits one, then
	/// reviewed as text: the projection's resolved scene and its patch, the
	/// resolved diff restyling the page, a patch the source then orphans
	/// listed by both, `check` counting the patches a copy of the sources
	/// lacks, and a discard restoring the source's theme.
	#[beet::test]
	async fn sets_reviews_and_discards_a_theme() {
		use crate::commands::compile::test::*;
		let site = crate::commands::clean_site();
		let path = |path: &str| site.path().join(path);
		let themed = fs_ext::read_to_string(path("main.bsx"))
			.unwrap()
			.replace(
				"<Router {Layout(",
				r##"<Router {(Theme{color:"#9c1f4a"}, Layout("##,
			)
			.replace(
				r#""templates/Layout.bsx"))}>"#,
				r#""templates/Layout.bsx")))}>"#,
			);
		let main = format!(r#"<Package name="clean"/>{themed}"#);
		fs_ext::write(path("main.bsx"), &main).unwrap();
		let (mut world, host) = package_world(site.path());
		let call_tokens = async |world: &mut World, tokens: &[&str]| {
			world
				.entity_mut(host)
				.call::<Request, Response>(
					Request::from_cli_args(CliArgs::parse_tokens(
						tokens.iter().map(|token| SmolStr::from(*token)),
					))
					.with_header::<header::Accept>(vec![MediaType::Text]),
				)
				.await
				.unwrap()
		};
		let theme = "main.bsx#0/Router.0/org.beet.ui#theme";
		call_tokens(&mut world, &[
			"edits/set",
			theme,
			r##"--value={"color":"#1f4a9c"}"##,
		])
		.await
		.unwrap_str()
		.await
		.xpect_contains("applied");
		// an address reaching nothing is refused
		call_tokens(&mut world, &[
			"edits/set",
			"main.bsx#0/gone.0/org.beet.ui#theme",
			r##"--value={"color":"#1f4a9c"}"##,
		])
		.await
		.status()
		.is_success()
		.xpect_false();

		// the projection as the package record now stands
		let read = async |file: &str| {
			let projection = BlobStore::from_uri(
				&StoreUri::parse(&format!(
					"projection:at:space/did:web:localhost/org.beet.space.package/clean?pds=fs:{}",
					path(".beet/pds")
				))
				.unwrap(),
			)
			.unwrap();
			String::from_utf8(
				projection
					.get(&FwdPath::new(file).unwrap())
					.await
					.unwrap()
					.to_vec(),
			)
			.unwrap()
		};
		read("resolved/main.bsx.json")
			.await
			.xpect_not_eq(read("scenes/main.bsx.json").await);
		// a second patch, at the config's key as the projection reads it
		let def = DefId::of::<RuntimeConfig>();
		let scene =
			Value::parse_json(&read("scenes/main.bsx.json").await).unwrap();
		let key = scene
			.field("body")
			.unwrap()
			.field("entities")
			.unwrap()
			.as_map()
			.unwrap()
			.iter()
			.find(|(_, components)| {
				components.as_map().is_ok_and(|components| {
					components.contains_key(def.as_str())
				})
			})
			.map(|(key, _)| key.to_string())
			.unwrap();
		let config = format!("main.bsx#{key}/{def}");
		call_tokens(&mut world, &[
			"edits/set",
			&config,
			r#"--value={"title":"Patched"}"#,
		])
		.await
		.unwrap_str()
		.await
		.xpect_contains("applied");
		read(&format!("patches/{theme}.json"))
			.await
			.xpect_contains(r#""status": "applied""#)
			.xpect_contains(r#""madeAgainst""#);

		// the resolved diff restyles every page and moves no text
		let diff =
			call_tokens(&mut world, &["diff", ".", "--resolved", "--view"])
				.await;
		diff.status().is_success().xpect_false();
		diff.text()
			.await
			.unwrap()
			.xpect_contains("the branch keeps 2 patch(es)")
			.xpect_contains(&format!("{theme} "))
			.xpect_contains("cells restyled");

		// the source drops what one patch sets: orphaned, listed by both
		fs_ext::write(
			path("main.bsx"),
			main.replace(r#"<RuntimeConfig title="Clean Site"/>"#, ""),
		)
		.unwrap();
		call_tokens(&mut world, &["diff", ".", "--resolved"])
			.await
			.text()
			.await
			.unwrap()
			.xpect_contains(&format!("{config} "))
			.xpect_contains("orphaned");
		read(&format!("patches/{config}.json"))
			.await
			.xpect_contains(r#""status": "orphaned"#);

		// check counts them, and a copy of the sources keeps none
		call_tokens(&mut world, &["check", &site.path().to_string()])
			.await
			.text()
			.await
			.unwrap()
			.xpect_contains("the branch keeps 2 patches");
		let copy = TempDir::new().unwrap();
		for file in [
			"main.bsx",
			"templates/Layout.bsx",
			"routes/index.md",
			"routes/about.md",
		] {
			fs_ext::write(
				copy.path().join(file),
				fs_ext::read_to_string(path(file)).unwrap(),
			)
			.unwrap();
		}
		let (mut copied, copy_host) = package_world(copy.path());
		call(&mut copied, copy_host, &format!("check {}", copy.path()))
			.await
			.text()
			.await
			.unwrap()
			.xnot()
			.xpect_contains("the branch keeps");

		// a discard restores the source's theme
		run(&mut world, host, &format!("edits/discard {theme}"))
			.await
			.xpect_contains("discarded 1 patch");
		read("resolved/main.bsx.json")
			.await
			.xpect_eq(read("scenes/main.bsx.json").await);
	}
}
