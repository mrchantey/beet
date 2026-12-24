//! What a document's `<Route>`s offer whoever instances it, hoisted onto its
//! scene record as its [`RouteMounts`].
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The paths a document's routes write are part of what it offers, so its
/// scene record holds them.
impl SceneMeta for Route {
	fn apply(cx: &mut SceneMetaContext) -> Result { hoist_mounts(cx) }
}

/// A url space of its own, so what is beneath it is no part of what its
/// document mounts.
impl SceneMeta for Router {
	fn apply(cx: &mut SceneMetaContext) -> Result { hoist_mounts(cx) }
}

/// Hoist the [`RouteMounts`] of the whole body, once however many routes and
/// routers it holds: the prefix of a document it renders is every route above
/// it. What a `<template>` holds mounts where the template's copies do, so it
/// is left out.
fn hoist_mounts(cx: &mut SceneMetaContext) -> Result {
	if cx.world.entity(cx.meta).contains::<RouteMounts>() {
		return Ok(());
	}
	let mut mounts = RouteMounts::default();
	for key in cx
		.body
		.entities
		.keys()
		.filter(|key| !cx.held.contains(*key))
	{
		if cx.body_get::<Route>(key)?.is_some()
			&& let Some(path) = path_within(cx, key)?
		{
			mounts.paths.insert(path);
		}
		if let Some(instance) = cx.body_get::<Instance>(key)?
			&& let Some(prefix) = content_within(cx, key)?
		{
			mounts.documents.push(DocumentMount {
				document: instance.document.resolve(cx.document)?,
				prefix,
			});
		}
	}
	*cx.meta_mut::<RouteMounts>() = mounts;
	Ok(())
}

/// The path of the entity at `key` within its document, every route at and
/// above it joined, `None` where a [`Router`] above it makes it another url
/// space's.
fn path_within(
	cx: &SceneMetaContext,
	key: &EntityKey,
) -> Result<Option<SmolStr>> {
	let own = cx
		.body_get::<Route>(key)?
		.map(|route| route.path)
		.unwrap_or_default();
	let above = match parent_of(cx, key) {
		Some(parent) => content_within(cx, &parent)?,
		None => Some(default()),
	};
	above.map(|above| RouteMounts::join(&above, &own)).xok()
}

/// The path what is beneath the entity at `key` mounts at, `None` where the
/// entity is a [`Router`] or beneath one.
fn content_within(
	cx: &SceneMetaContext,
	key: &EntityKey,
) -> Result<Option<SmolStr>> {
	match cx.body_get::<Router>(key)? {
		Some(_) => None.xok(),
		None => path_within(cx, key),
	}
}

/// The key of the parent the entity at `key` is written under.
fn parent_of(cx: &SceneMetaContext, key: &EntityKey) -> Option<EntityKey> {
	cx.body.entities.get(key).and_then(|entity| {
		entity
			.key_of::<ChildOf>()
			.and_then(|name| entity.get(name).ok())
			.and_then(EntityKey::of_reference)
	})
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	/// The surface of the package of `files` in a store of its own, compiled
	/// by a binary with a router.
	async fn surface(files: &[(&str, &str)]) -> PackageSurface {
		let world = (AsyncPlugin, RouterPlugin).into_world();
		let source = BlobStore::temp();
		for (path, text) in files {
			source
				.insert(&FwdPath::new(*path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let pds = PackageLoader::local_pds(&source);
		let compiled =
			PackageCompiler::new(DocParsers::of(&world), pds.clone())
				.compile(&source, &fwd_path!("main.bsx"))
				.await
				.unwrap();
		let repo = pds.package_space("widgets").unwrap();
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

	/// What a dependent sees change as the exported `Admin.bsx` and the
	/// private documents beside it go from `before` to `after`.
	async fn changes(
		before: &[(&str, &str)],
		after: &[(&str, &str)],
	) -> Vec<String> {
		let entry = (
			"main.bsx",
			r#"<Package name="widgets"><Export path="Admin.bsx"/></Package>"#,
		);
		let before = surface(&[&[entry], before].concat()).await;
		let after = surface(&[&[entry], after].concat()).await;
		SurfaceDiff::between(&before, &after)
			.await
			.0
			.iter()
			.map(ToString::to_string)
			.collect()
	}

	const ADMIN: &str = "Admin.bsx";

	#[beet_core::test]
	async fn a_mounted_route_is_surface() {
		let gone =
			|path| format!("break: `Admin.bsx` no longer mounts `/{path}`");
		let mounted = |path| format!("addition: `Admin.bsx` mounts `/{path}`");
		let logs = r#"<Route path="logs"/>"#;
		let renders =
			r#"<Route path="mail"><Instance document="./Logs.bsx"/></Route>"#;
		for (before, after, expected) in [
			(
				vec![(ADMIN, r#"<Route path="deploy"/><Route path="logs"/>"#)],
				vec![(ADMIN, r#"<Route path="logs"/>"#)],
				vec![gone("deploy")],
			),
			(
				vec![(ADMIN, r#"<Route path="deploy"/>"#)],
				vec![(ADMIN, r#"<Route path="ship"/>"#)],
				vec![gone("deploy"), mounted("ship")],
			),
			(
				vec![(ADMIN, "<p/>")],
				vec![(ADMIN, r#"<Route path="deploy/:stage"/>"#)],
				vec![mounted("deploy/:stage")],
			),
			// one beneath another
			(
				vec![(ADMIN, r#"<Route path="deploy"/>"#)],
				vec![(
					ADMIN,
					r#"<Route path="deploy"><p><Route path="status"/></p></Route>"#,
				)],
				vec![mounted("deploy/status")],
			),
			// one a private document mounts, beneath the route rendering it
			(
				vec![(ADMIN, renders), ("Logs.bsx", logs)],
				vec![(ADMIN, renders), ("Logs.bsx", "<p/>")],
				vec![gone("mail/logs")],
			),
			// the same routes from another file, or written in place
			(
				vec![(ADMIN, renders), ("Logs.bsx", logs)],
				vec![
					(
						ADMIN,
						r#"<Route path="mail"><Instance document="./ui/Tail.bsx"/></Route>"#,
					),
					("ui/Tail.bsx", logs),
				],
				vec![],
			),
			(
				vec![(ADMIN, renders), ("Logs.bsx", logs)],
				vec![(
					ADMIN,
					r#"<Route path="mail"><Route path="logs"/></Route>"#,
				)],
				vec![],
			),
			// through a document mounting none of its own
			(
				vec![(ADMIN, "<p/>")],
				vec![
					(ADMIN, r#"<Instance document="./Shell.bsx"/>"#),
					(
						"Shell.bsx",
						r#"<main><Instance document="./Logs.bsx"/></main>"#,
					),
					("Logs.bsx", logs),
				],
				vec![mounted("logs")],
			),
			// a nested router is a url space of its own, and what a template
			// holds mounts nothing until it is copied
			(
				vec![(ADMIN, "<p/>")],
				vec![
					(
						ADMIN,
						r#"<main><Router><Route path="deploy"/><Instance document="./Logs.bsx"/></Router><template><Route path="row"/></template></main>"#,
					),
					("Logs.bsx", logs),
				],
				vec![],
			),
			(
				vec![(ADMIN, "<p/>")],
				vec![
					(
						ADMIN,
						r#"<Router><Instance document="./Logs.bsx"/></Router>"#,
					),
					("Logs.bsx", logs),
				],
				vec![],
			),
		] {
			changes(&before, &after).await.xpect_eq(expected);
		}
	}
}
