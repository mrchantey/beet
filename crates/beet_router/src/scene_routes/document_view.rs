//! [`DocumentView`], any document in the store a request names, rendered as
//! it accepts.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use std::sync::Arc;

/// `view <path>`: any document in the nearest ancestor [`BlobStore`], a file
/// beet can parse, parsed as its media type per request and rendered as the
/// request accepts, so a markdown page, a Word file or a slide deck answers as
/// markdown, text or HTML. A viewer of whatever the store holds, where a
/// package's own pages are compiled and served by [`ScenePage`].
///
/// ```bsx
/// <Route path="view" {DocumentView}/>
/// ```
///
/// ```sh
/// beet view docs/plan.docx --accept=text/markdown
/// ```
#[action(exchange)]
#[derive(Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn DocumentView(
	/// The file's path in the store, ie `docs/plan.docx`.
	#[param(path, rest)]
	file: FwdPath,
	cx: ActionContext<Request>,
) -> Result<PageRequest> {
	DocumentView::page(&cx.caller, &cx.input, file).await
}

impl DocumentView {
	/// The document at `file` in the store above `caller` parsed into a
	/// fresh render root for `request`, its root declarations seeded: the one
	/// parse every view of a store document goes through. A document of the
	/// package linked above loads its set first, so its instances build with it.
	pub(crate) async fn page(
		caller: &AsyncEntity,
		request: &Request,
		file: FwdPath,
	) -> Result<PageRequest> {
		let route = caller.id();
		let parts = request.parts().clone();
		let extensions = request.extensions.clone();
		let (blob, package, linked) = caller
			.with_state::<(
				AncestorQuery<&BlobStore>,
				PackageFilesQuery,
				LinkedPackageQuery,
			), _>(|entity, (stores, packages, linked)| {
				Ok::<_, BevyError>((
					stores.get(entity)?.blob(file),
					packages.get(entity).ok(),
					linked.get(entity).ok(),
				))
			})
			.await??;
		let bytes = blob.get_media().await?;
		let path = package
			.map(|package| package.path_of(&blob))
			.unwrap_or_else(|| blob.path().clone());
		let template = caller
			.world()
			.with({
				let path = path.clone();
				move |world: &mut World| -> Result<DynamicTemplate> {
					let source =
						DocParsers::of(world).read(&bytes, Some(&path))?;
					DynamicTemplate::read(world, Arc::new(source))
				}
			})
			.await?;
		if let Some(linked) =
			linked.filter(|linked| linked.package().is_document(&path))
		{
			linked.load(&caller.world(), &path).await?;
		}
		// parsed into a fresh entity per request, as a `ScenePage` activates
		caller
			.world()
			.with(move |world: &mut World| -> Result<PageRequest> {
				// a scope of its route, so the page reads its store, package
				// and theme
				let content = world.spawn(ScopeOf(route)).id();
				let cx =
					RequestContext::of_route(world, parts, content, route)?
						.with_extensions(extensions);
				RequestContextStack::scoped(
					world,
					cx,
					|world| -> Result<PageRequest> {
						let mut entity = world.entity_mut(content);
						template.build_document(&mut entity)?;
						PageRoot::insert(&mut entity, vec![content]);
						Ok(PageRequest(content))
					},
				)
			})
			.await
	}
}

// every view needs a parser for the file it reads
#[cfg(all(test, feature = "markdown"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	/// A file a request names is parsed by its media type and rendered as the
	/// request accepts.
	#[beet_core::test]
	async fn views_a_store_file_as_accepted() {
		let store = BlobStore::temp();
		store
			.insert(
				&fwd_path!("docs/plan.html"),
				"<h1>Plan</h1><table><tr><th>a</th><th>b</th></tr><tr><td>c</td><td>d</td></tr></table>"
					.to_owned(),
			)
			.await
			.unwrap();
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn((store, Router, children![route::new("view", DocumentView)]))
			.flush();
		let mut view = async |accept: MediaType| {
			world
				.entity_mut(root)
				.exchange(
					Request::get("view/docs/plan.html")
						.with_header::<header::Accept>(vec![accept]),
				)
				.await
				.unwrap_str()
				.await
		};
		view(MediaType::Markdown)
			.await
			.xpect_eq("# Plan\n\n| a | b |\n|---|---|\n| c | d |\n");
		view(MediaType::Html).await.xpect_contains("<td>d</td>");
	}

	/// Stands in for a component a downstream crate declares frontmatter.
	#[derive(
		Debug,
		Default,
		Clone,
		PartialEq,
		Component,
		Reflect,
		LexiconDef,
		serde::Serialize,
		serde::Deserialize,
	)]
	#[reflect(Component, Default, LexiconDef, Frontmatter)]
	struct Course {
		unit: Option<SmolStr>,
		weeks: u32,
	}

	/// A component declared outside beet_ui round-trips through a view asked
	/// for frontmatter: its section declares it on the root, and the view
	/// writes it back as its table beside the page's own keys.
	#[beet_core::test]
	async fn views_a_declared_component_as_its_section() {
		let store = BlobStore::temp();
		store
			.insert(
				&fwd_path!("docs/plan.md"),
				"+++\ntitle = \"Plan\"\n\n[Course]\nunit = \"BSBOPS404\"\nweeks = 12\n+++\n\n# Plan\n"
					.to_owned(),
			)
			.await
			.unwrap();
		let mut app = App::new();
		app.add_plugins((AsyncPlugin, RouterPlugin))
			.register_type::<Course>();
		let world = app.world_mut();
		let root = world
			.spawn((store, Router, children![route::new("view", DocumentView)]))
			.flush();
		world
			.entity_mut(root)
			.exchange(
				Request::get("view/docs/plan.md")
					.with_param("frontmatter", "toml")
					.with_header::<header::Accept>(vec![MediaType::Markdown]),
			)
			.await
			.unwrap_str()
			.await
			.xpect_eq(
				"+++\ntitle = \"Plan\"\n\n[Course]\nunit = \"BSBOPS404\"\nweeks = 12\n+++\n\n# Plan\n",
			);
	}
}
