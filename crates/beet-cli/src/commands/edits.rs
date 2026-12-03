//! `edits/list` and `edits/discard`: the edits kept in front of a package's
//! sources.
use crate::commands::CompileRun;
use beet::prelude::*;

/// Lists the edits kept in front of a package's sources ([`Edits`]): each
/// document whose scene an editor wrote, which every compile keeps until it
/// is discarded, and whether its source has changed under it since. The
/// package is compiled first, as a launch compiles it, into the entry
/// directory's `.beet/pds/`:
///
/// ```sh
/// beet edits/list examples/ui/scene_editor.bsx
/// ```
#[action(route = "edits/list/*entry")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn EditsList(cx: ActionContext<RequestParts>) -> Result<String> {
	let entry = FwdPath::new(crate::commands::entry_arg(&cx.input)?)?;
	let linked = PackageEdits::open(&cx, &entry).await?;
	let edits = linked.edits()?;
	if edits.0.is_empty() {
		return format!(
			"`{}` keeps no edits\n",
			linked.package().package().name
		)
		.xok();
	}
	let mut out = String::new();
	for (path, edit) in &edits.0 {
		let edited = &linked.package().scenes().0[path];
		match edit.source_moved()? {
			true => out.push_str(&edit.moved(path, edited)?),
			false => out.push_str(&format!(
				"`{path}` is the edit {}, its source unchanged",
				edited.body_cid()?
			)),
		}
		out.push('\n');
	}
	out.xok()
}

/// Discards the edit kept in front of a document, restoring the scene its
/// source compiles to ([`LinkedPackage::discard_edit`]). The document is a
/// path in the package store, its package the nearest above it, and a
/// runtime following the package reloads the document's uses:
///
/// ```sh
/// beet edits/discard examples/ui/scene_editor/scene.bsx
/// ```
#[action(route = "edits/discard/*document")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn EditsDiscard(cx: ActionContext<RequestParts>) -> Result<String> {
	let document = FwdPath::new(crate::commands::path_arg(
		&cx.input, "document", "document",
	)?)?;
	let pds = CompileRun::pds(&cx, false).await?;
	let (source, compiler) = CompileRun::compiler(&cx, &pds, None).await?;
	let entry = compiler.entry_above(&source, &document).await?;
	let linked = PackageEdits::open(&cx, &entry).await?;
	let path = entry
		.parent()
		.and_then(|dir| document.strip_prefix(&dir))
		.unwrap_or(document);
	if !linked.edits()?.0.contains_key(&path) {
		return Err(HttpError::bad_request(format!(
			"`{path}` holds no edit to discard, `beet edits/list` lists them"
		))
		.into());
	}
	let restored = linked.discard_edit(&path).await?;
	format!(
		"discarded the edit to `{path}`, its source's scene {restored} restored\n"
	)
	.xok()
}

/// The package the edit verbs read and write.
struct PackageEdits;

impl PackageEdits {
	/// The package entered at `entry` in the package store, compiled as a
	/// launch compiles it, into its own directory's `.beet/pds/` where a
	/// runtime writes its edits, which the compile keeps, then linked.
	async fn open(
		cx: &ActionContext<RequestParts>,
		entry: &FwdPath,
	) -> Result<LinkedPackage> {
		let pds = CompileRun::pds(cx, false).await?;
		let (source, compiler) = CompileRun::compiler(cx, &pds, None).await?;
		let entry = compiler.entry_of(&source, entry).await?;
		let (dir, file) = match entry.parent() {
			Some(dir) if !dir.is_empty() => (
				source.with_subdir(dir.clone()),
				entry.strip_prefix(&dir).unwrap_or(entry.clone()),
			),
			_ => (source, entry),
		};
		LinkedPackage::compile(
			&cx.world(),
			&dir,
			&file,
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
	/// card edited: list it, list its source moving under it, discard it.
	#[beet::test]
	async fn lists_and_discards_an_edit() {
		let mut world = crate::commands::render_world();
		let source = BlobStore::temp();
		for (path, text) in [
			("card/Card.bsx", "<i>one</i>"),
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
			.body(&MediaBytes::new_bsx("<i>two</i>"))
			.unwrap();
		let edited = linked
			.write_scene(
				DocParsers::of(&world).types(),
				&fwd_path!("Card.bsx"),
				&body,
			)
			.await
			.unwrap();
		run(&mut world, host, "edits/list card")
			.await
			.xpect_contains(&format!("`Card.bsx` is the edit {edited}"))
			.xpect_contains("its source unchanged");

		source
			.insert(&fwd_path!("card/Card.bsx"), "<i>three</i>".to_string())
			.await
			.unwrap();
		run(&mut world, host, "edits/list card")
			.await
			.xpect_contains("`Card.bsx` changed under the edit");
		run(&mut world, host, "edits/discard card/Card.bsx")
			.await
			.xpect_contains("discarded the edit to `Card.bsx`");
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
