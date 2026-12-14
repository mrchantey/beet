//! `<InlineSvg/>`: an svg file of the package placed in the page as elements.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;

/// The svg file `src` names, a file of the package read at build and placed
/// inline, so the page's css
/// reaches its paint where an `<img>` is opaque to it: a fill of
/// `var(--org-beet-ui-themeTones-primary-40,#006C4F)` follows the tone the page declares, and
/// shows its fallback wherever none is declared.
///
/// ```html
/// <InlineSvg src="assets/logo/page/logo-light.svg" class="site-logo"/>
/// ```
///
/// The tag's attributes are the `<svg>`'s, the file's root attributes
/// filling those it does not set, and the file's own ids (and the `url(#..)`
/// and `href="#.."` naming them) take a prefix of this expansion's, a digest
/// of its place in the tree, so two copies on one page never collide and a
/// tab adopting the served page computes the same ids. A `<style>` the file holds styles the
/// whole page, as any inline style does.
///
/// On a terminal the `<svg>` shows as a raster of the markup it places,
/// through the kitty path every inline `<svg>` takes, each tone's `var(..)`
/// resolved from the tones its scope resolves
/// ([`ThemeTones::resolve_variables`]), so one file means one thing on both
/// surfaces.
///
/// The svg is often derived, a drawing in variable fills a
/// `ScriptDerivation` writes, and a reference into the directory a
/// derivation writes into compiles before `<Derive/>` first writes it
/// ([`DerivedDir`]). No `src`, a missing file, or one holding no `<svg>`,
/// fails the build.
#[template]
pub fn InlineSvg(
	/// The svg, a file of the package.
	src: Option<DocPath>,
) -> impl Bundle {
	rsx! { <svg {InlineSvgSource { src }}/> }
}

/// Where an [`InlineSvg`] reads its file, read once as the build lands it.
#[derive(Debug, Clone, Component)]
#[component(on_add = InlineSvgSource::on_add)]
struct InlineSvgSource {
	src: Option<DocPath>,
}

impl InlineSvgSource {
	/// Read the file off a task, holding the build root this was built under
	/// until it lands.
	fn on_add(mut world: DeferredWorld, cx: HookContext) {
		let entity = cx.entity;
		let root = world
			.get_resource::<TemplateBuildRoot>()
			.map(|root| **root)
			.unwrap_or(entity);
		world
			.commands()
			.queue(move |world: &mut World| Self::read(world, entity, root));
	}

	/// Park on `root` and read the file `entity` names, landing it or the
	/// error that fails the build.
	fn read(world: &mut World, entity: Entity, root: Entity) {
		let Some(src) =
			world.get::<Self>(entity).map(|source| source.src.clone())
		else {
			return;
		};
		let Some(src) = src else {
			world.entity_mut(entity).insert(TemplateError::new(bevyhow!(
				"`<InlineSvg>` names no `src`"
			)));
			return;
		};
		let guard = TemplatePending::park_on(
			world,
			root,
			PendingKind::Passive,
			format!("<InlineSvg src=\"{src}\">"),
		);
		world.entity_mut(entity).run_async_local(
			async move |entity: AsyncEntity| {
				let read = src.clone();
				let file = async {
					let blob = entity
						.with_state::<PackageFilesQuery, Result<Blob>>(
							move |entity, packages| {
								packages.resolve(entity, &read)
							},
						)
						.await??
						.complete()
						.await?;
					let text = String::from_utf8(blob.get().await?.to_vec())?;
					Ok::<_, BevyError>((blob.path().clone(), text))
				}
				.await
				.map_err(|err| bevyhow!("`<InlineSvg src=\"{src}\">`: {err}"));
				let id = entity.id();
				entity
					.world()
					.with(move |world: &mut World| {
						if let Err(err) = file.and_then(|(path, text)| {
							Self::land(world, id, &path, text)
						}) && let Ok(mut entity) = world.get_entity_mut(id)
						{
							entity.insert(TemplateError::new(err));
						}
						guard.resolve(world);
					})
					.await;
			},
		);
	}

	/// Place `text`, the file `src` names, under `entity`'s `<svg>`.
	fn land(
		world: &mut World,
		entity: Entity,
		src: &FwdPath,
		text: String,
	) -> Result {
		if !text.contains("<svg") {
			bevybail!("`{src}` is not an svg: it holds no `<svg>` element");
		}
		let stem = src
			.as_smol_path()
			.file_stem()
			.map(|stem| stem.to_string())
			.unwrap_or_else(|| "svg".into());
		let markup = prefix_ids(
			&text,
			&format!("{stem}-{:08x}", Self::position(world, entity) as u32),
		);
		TemplateLoader::new(world)
			.with_entity(entity)
			.load(&MediaBytes::new_html(&markup))?;
		Self::hoist(world, entity)
			.map_err(|err| bevyhow!("`{src}` is not an svg: {err}"))?;
		Ok(())
	}

	/// Where `entity` sits in its tree, each step's index among its siblings
	/// up to the root, digested: the same in every world building the same
	/// tree, where the entity's own index differs between a server and the tab
	/// adopting its page, so the prefixed ids adopt untouched.
	fn position(world: &mut World, entity: Entity) -> u64 {
		world.with_state::<(Query<&ChildOf>, Query<&Children>), _>(
			|(parents, children)| {
				let mut path = Vec::new();
				let mut current = entity;
				while let Ok(child_of) = parents.get(current) {
					let parent = child_of.parent();
					let index = children
						.get(parent)
						.ok()
						.and_then(|siblings| {
							siblings
								.iter()
								.position(|sibling| sibling == current)
						})
						.unwrap_or_default();
					path.push(index.to_string());
					current = parent;
				}
				digest_ext::stable_u64(path.join(".").as_bytes())
			},
		)
	}

	/// Replace what the file loaded under `entity` with its `<svg>` root's
	/// children, moving each root attribute `entity` does not set onto it.
	fn hoist(world: &mut World, entity: Entity) -> Result {
		let loaded = world
			.get::<Children>(entity)
			.map(|children| children.to_vec())
			.unwrap_or_default();
		let file_root = loaded
			.iter()
			.copied()
			.find(|child| {
				world
					.get::<Element>(*child)
					.is_some_and(|el| el.tag() == "svg")
			})
			.ok_or_else(|| bevyhow!("it has no `<svg>` root"))?;
		let set = world.with_state::<ElementQuery, _>(|elements| {
			elements
				.get(entity)
				.map(|element| {
					element
						.attributes
						.iter()
						.map(|attr| attr.attribute.clone())
						.collect::<Vec<_>>()
				})
				.unwrap_or_default()
		});
		let file_attributes = world
			.get::<Attributes>(file_root)
			.map(|attributes| attributes.to_vec())
			.unwrap_or_default();
		for attribute in file_attributes {
			let unset = world
				.get::<Attribute>(attribute)
				.is_some_and(|key| !set.contains(key));
			if unset {
				world.entity_mut(attribute).insert(AttributeOf::new(entity));
			}
		}
		let children = world
			.get::<Children>(file_root)
			.map(|children| children.to_vec())
			.unwrap_or_default();
		for child in children {
			world.entity_mut(child).insert(ChildOf(entity));
		}
		// the file root, and the prolog and whitespace around it
		for node in loaded {
			world.despawn(node);
		}
		Ok(())
	}
}

/// `svg` with each of its own ids, and the `url(#..)` and `href="#.."`
/// naming one, prefixed `prefix-`.
fn prefix_ids(svg: &str, prefix: &str) -> String {
	let ids = svg
		.match_indices(" id=\"")
		.filter_map(|(index, open)| {
			let start = index + open.len();
			svg[start..].find('"').map(|len| &svg[start..start + len])
		})
		.collect::<HashSet<_>>();
	ids.into_iter().fold(svg.to_string(), |svg, id| {
		svg.replace(&format!(" id=\"{id}\""), &format!(" id=\"{prefix}-{id}\""))
			.replace(&format!("url(#{id})"), &format!("url(#{prefix}-{id})"))
			.replace(
				&format!("href=\"#{id}\""),
				&format!("href=\"#{prefix}-{id}\""),
			)
	})
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::prelude::Button;
	use crate::style::CssBuilder;
	use crate::style::StyleQuery;

	const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 2 2" width="9">
	<defs><linearGradient id="fade"/></defs>
	<path id="dot" d="M0 0" style="fill:var(--org-beet-ui-themeTones-primary-40,#006C4F)" stroke="url(#fade)"/>
</svg>
"##;

	/// A store holding `files`.
	async fn store(files: &[(&str, &str)]) -> BlobStore {
		let store = BlobStore::temp();
		for (path, text) in files {
			store
				.insert(&FwdPath::new(*path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		store
	}

	/// The BSX `markup` built as a root holding `files`, settled, and the
	/// root.
	async fn build(files: &[(&str, &str)], markup: &str) -> (World, Entity) {
		build_after(files, markup, 0).await
	}

	/// [`build`] in a world that spawned `spawned` entities first, so its
	/// entities take other indices than another world's.
	async fn build_after(
		files: &[(&str, &str)],
		markup: &str,
		spawned: usize,
	) -> (World, Entity) {
		let mut world = crate::world_ext::ui_app()
			.add_plugins((
				crate::style::material::MaterialStylePlugin::default(),
				crate::style::StylePlugin,
			))
			.install_types::<(AsyncPlugin, InlineSvg, Button)>()
			.world_mut()
			.xmap(core::mem::take);
		for _ in 0..spawned {
			world.spawn_empty();
		}
		let store = store(files).await;
		let body = BsxParser::body(&world, markup).unwrap();
		let root = world.spawn_template(body).unwrap().insert(store).id();
		AsyncRunner::settle_async_tasks(&mut world).await;
		(world, root)
	}

	/// A graphics terminal shows the `<svg>` as a raster of its markup, each
	/// tone variable resolved from its scope.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	async fn a_terminal_rasterizes_it() {
		use crate::render::charcell::test_host::TestHost;
		let mut host = TestHost::new();
		host.app.install_types::<(AsyncPlugin, InlineSvg, Button)>();
		host.app
			.world_mut()
			.entity_mut(host.host)
			.insert(KittyGraphicsSupport { enabled: true });
		let body = BsxParser::body(
			host.app.world(),
			r#"<InlineSvg src="art/dot.svg" width="12"/>"#,
		)
		.unwrap();
		let store = store(&[("art/dot.svg", SVG)]).await;
		host.spawn_content((store, ThemeTones::default()));
		let host_id = host.host;
		host.app
			.world_mut()
			.spawn_template(body)
			.unwrap()
			.insert(ChildOf(host_id));
		// an svg rasterises at 2x
		host.rasterizes_at(24).await.xpect_true();
		let tone = ThemeTones::default()
			.tone(ThemePalette::Primary, 40)
			.to_srgba()
			.to_hex();
		let world = host.app.world_mut();
		world
			.query::<&crate::render::charcell::SvgRaster>()
			.single(world)
			.unwrap()
			.0
			.clone()
			.xpect_contains(format!("fill:{tone}"))
			// the tag's size, as the web shows it
			.xpect_contains(r#"width="12""#);
	}

	/// A surface whose user set a key rasterizes the `<svg>` in its
	/// user's tone, the tone variable resolved as that user wears it.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	async fn a_terminal_rasterizes_in_its_users_tones() {
		use crate::render::charcell::test_host::TestHost;
		let mut host = TestHost::new();
		host.app.add_plugins(material::MaterialStylePlugin);
		host.app.install_types::<(AsyncPlugin, InlineSvg, Button)>();
		host.app
			.world_mut()
			.entity_mut(host.host)
			.insert(KittyGraphicsSupport { enabled: true });
		let red = Color::srgb_u8(0xff, 0, 0);
		let keys = ThemeKeys {
			primary: Some(red),
			..default()
		}
		.fields(&host.app.world().resource::<AppTypeRegistry>().read())
		.unwrap();
		let body = BsxParser::body(
			host.app.world(),
			r#"<InlineSvg src="art/dot.svg" width="12"/>"#,
		)
		.unwrap();
		let store = store(&[("art/dot.svg", SVG)]).await;
		host.spawn_content((
			store,
			Theme::default(),
			UserTheme::new(Value::Map(keys)),
		));
		let host_id = host.host;
		host.app
			.world_mut()
			.spawn_template(body)
			.unwrap()
			.insert(ChildOf(host_id));
		host.rasterizes_at(24).await.xpect_true();
		let tone = ThemeTones::new(&Theme {
			primary: Some(red),
			..default()
		})
		.tone(ThemePalette::Primary, 40)
		.to_srgba()
		.to_hex();
		let world = host.app.world_mut();
		world
			.query::<&crate::render::charcell::SvgRaster>()
			.single(world)
			.unwrap()
			.0
			.clone()
			.xpect_contains(format!("fill:{tone}"));
	}

	/// The error the build of an `<InlineSvg>` failed with.
	fn build_error(world: &mut World) -> String {
		world
			.query::<&TemplateError>()
			.single(world)
			.unwrap()
			.error
			.to_string()
	}

	/// The file's markup is the `<svg>`'s, the tag's attributes winning
	/// and the file's ids, and what names them, prefixed per expansion.
	#[beet_core::test]
	async fn places_the_file_inline() {
		let (mut world, root) = build(
			&[("art/dot.svg", SVG)],
			r#"<div>
				<InlineSvg src="art/dot.svg" class="logo" width="4"/>
				<InlineSvg src="art/dot.svg"/>
			</div>"#,
		)
		.await;
		let html = crate::widgets::test_ext::render_world(&mut world, root);
		html.xref()
			.xpect_contains("class=\"logo\"")
			.xpect_contains("width=\"4\"")
			.xpect_contains("viewBox=\"0 0 2 2\"")
			.xpect_contains(
				"style=\"fill:var(--org-beet-ui-themeTones-primary-40,#006C4F)\"",
			);
		// the tag's width, and the file's for the copy setting none
		html.matches("width=\"9\"").count().xpect_eq(1);
		// two copies, two prefixes, each naming its own gradient
		let ids = html
			.match_indices(" id=\"dot-")
			.map(|(index, _)| {
				html[index..].split('"').nth(1).unwrap().to_string()
			})
			.collect::<Vec<_>>();
		ids.len().xpect_eq(4);
		ids.iter().collect::<HashSet<_>>().len().xpect_eq(4);
		for id in ids.iter().filter(|id| id.ends_with("-fade")) {
			html.xref().xpect_contains(format!("url(#{id})"));
		}
	}

	/// The page's sheet declares each tone the drawing names, one no rule
	/// reads included, so the drawing follows the tones the page resolves.
	#[beet_core::test]
	async fn the_sheet_declares_its_tones() {
		let tone = "--org-beet-ui-themeTones-primary-43:";
		let sheet = |world: &mut World, root: Entity| {
			world
				.with_state::<StyleQuery, _>(|query| {
					query.build_css(root, &CssBuilder::default())
				})
				.unwrap()
		};
		let (mut world, root) = build(&[], "<div/>").await;
		sheet(&mut world, root).xnot().xpect_contains(tone);
		let (mut world, root) = build(
			&[("art/dot.svg", &SVG.replace("primary-40", "primary-43"))],
			r#"<div><InlineSvg src="art/dot.svg"/></div>"#,
		)
		.await;
		sheet(&mut world, root).xpect_contains(tone);
	}

	/// The ids are the same in every world building the same tree, so a tab
	/// adopts the served page's untouched whatever indices its entities take.
	#[beet_core::test]
	async fn ids_agree_across_worlds() {
		let markup = r#"<div>
				<InlineSvg src="art/dot.svg"/>
				<InlineSvg src="art/dot.svg"/>
			</div>"#;
		let files = [("art/dot.svg", SVG)];
		let (mut served, root) = build(&files, markup).await;
		let (mut adopting, adopted) = build_after(&files, markup, 37).await;
		crate::widgets::test_ext::render_world(&mut adopting, adopted)
			.xpect_eq(crate::widgets::test_ext::render_world(
				&mut served,
				root,
			));
	}

	/// Content slotted into a template lands as content built in place.
	#[beet_core::test]
	async fn lands_in_a_slot() {
		let (mut world, root) = build(
			&[("art/dot.svg", SVG)],
			r#"<Button><InlineSvg src="art/dot.svg"/></Button>"#,
		)
		.await;
		crate::widgets::test_ext::render_world(&mut world, root)
			.xpect_contains("viewBox=\"0 0 2 2\"");
	}

	#[beet_core::test]
	async fn refuses_a_missing_file() {
		let (mut world, _) =
			build(&[], r#"<InlineSvg src="art/gone.svg"/>"#).await;
		build_error(&mut world).xpect_contains("art/gone.svg");
	}

	#[beet_core::test]
	async fn refuses_a_file_that_is_no_svg() {
		let (mut world, _) = build(
			&[("art/note.svg", "<p>hi</p>")],
			r#"<InlineSvg src="art/note.svg"/>"#,
		)
		.await;
		build_error(&mut world).xpect_contains("is not an svg");
	}
}
