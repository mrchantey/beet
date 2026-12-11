//! `edits/list` and `edits/discard`: the patches a branch lays over a
//! package's sources.
use crate::commands::CompileRun;
use beet::prelude::*;

/// Lists the patches a package's branch lays over its sources
/// ([`LinkedPackage::patch_report`]): each edit an editor wrote, which every
/// compile lays over its document's scene until it is discarded, by its
/// target and change, whether it applied, is shadowed or is orphaned, and
/// the scene it was made against beside the one it resolves against, so a
/// source that changed under it says so. The package is compiled first, as a
/// launch compiles it, into the entry directory's `.beet/pds/`:
///
/// ```sh
/// beet edits/list examples/ui/scene_editor.bsx
/// ```
#[action(route = "edits/list/*package")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn EditsList(cx: ActionContext<RequestParts>) -> Result<String> {
	let entry = FwdPath::new(crate::commands::package_arg(&cx.input)?)?;
	let linked = PackageEdits::open(&cx, &entry).await?;
	let types = cx
		.world()
		.with(|world: &mut World| world.resource::<AppTypeRegistry>().clone())
		.await;
	let reports = linked.patch_report(&types).await?;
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
pub async fn EditsDiscard(cx: ActionContext<RequestParts>) -> Result<String> {
	let target = crate::commands::path_arg(&cx.input, "target", "target")?;
	let (document, scope) = match target.split_once('#') {
		Some((document, scope)) => (document, Some(scope)),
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
	let linked = PackageEdits::open(&cx, &entry).await?;
	let path = entry
		.parent()
		.and_then(|dir| document.strip_prefix(&dir))
		.unwrap_or(document);
	// the target relative to the package
	let target = match scope {
		Some(scope) => format!("{path}#{scope}"),
		None => path.to_string(),
	};
	let held = linked.package().patches().of(&path).iter().any(|stored| {
		scope.is_none() || stored.patch().target().to_string() == target
	});
	if !held {
		return Err(HttpError::bad_request(format!(
			"`{target}` holds no edit to discard, `beet edits/list` lists them"
		))
		.into());
	}
	let count = linked.discard_patches(&parsers, &target).await?;
	format!("discarded {count} {} at `{target}`\n", match count {
		1 => "patch",
		_ => "patches",
	})
	.xok()
}

/// The package the edit verbs read and write.
struct PackageEdits;

impl PackageEdits {
	/// The package entered at `entry` in the package store, compiled as a
	/// launch compiles it, into its own directory's `.beet/pds/` where a
	/// runtime writes its patches, which the compile lays over its scenes,
	/// then linked.
	async fn open(
		cx: &ActionContext<RequestParts>,
		entry: &FwdPath,
	) -> Result<LinkedPackage> {
		let run = CompileRun::new(cx, entry, None, false).await?;
		LinkedPackage::compile(
			&cx.world(),
			&run.root,
			&run.entry,
			BlobCache::new(BlobStore::temp()),
		)
		.await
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
		let card = source.with_subdir(fwd_path!("card"));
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
}
