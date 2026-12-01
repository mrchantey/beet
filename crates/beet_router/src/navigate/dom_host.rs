//! [`DomHost`]: the browser surface, the page bound to it painted into the
//! document body once the page settles.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// The browser surface: the page bound to it is what the document shows.
///
/// A [`PageHost`] with its [`PageSlot`] and no buffer of its own, since its
/// paint target is the document body rather than a cell grid. Spawned as the
/// [`DomServer`]'s child so it goes with it, carrying the in-world
/// [`Navigator`] that binds the page.
///
/// The first paint waits for the page to settle ([`Self::ready`]): the
/// served page stays visible and inert until the world matches it, then the
/// world adopts the body's children where they agree and replaces them where
/// they do not ([`DomRenderer::mount`]), reveals what a returning editor's
/// page hid ([`PreBoot::reveal`]) and the incremental pass keeps them
/// following it. Painted means bound: the host carries the [`DomNode`] of the
/// body it painted into, so a change under it reconciles against the body.
/// The paint's log line carries its [`Adoption`], the conformance measure a
/// browser suite reads: a page served by the same entry adopts with nothing
/// replaced.
///
/// The tab's history follows the navigator: an in-world navigation (the
/// scene editor opening on its route) pushes its url, and the back and
/// forward buttons navigate in-world, so a reload lands where the tab shows.
#[derive(Debug, Default, Clone, Component)]
#[require(PageHost)]
#[component(on_add = hook_ext::observe(follow_landing))]
pub struct DomHost;

impl DomHost {
	/// The host with its page slot, ready for a co-located [`Navigator`].
	pub fn bundle() -> impl Bundle { (DomHost, children![PageSlot]) }

	/// Whether `host` may paint its page now: its trees settled as a one-shot
	/// render settles them ([`DocRenderers::settle`]), since the paint adopts
	/// what the server rendered that way, and then nothing still arriving.
	pub fn ready(world: &mut World, host: Entity) -> bool {
		DocRenderers::settle(world);
		Self::settled(world, host)
	}

	/// Whether nothing under `host` is still arriving: no store reader marked
	/// [`Loading`] and no template dependency pending, crossing each
	/// [`Portal`] as the render walk does.
	pub fn settled(world: &mut World, host: Entity) -> bool {
		world.with_state::<(
			RenderTreeQuery,
			Query<(Has<Loading>, Option<&TemplatePending>)>,
		), _>(|(tree, arriving)| {
			!tree
				.iter_descendants_inclusive_depth_first(host)
				.any(|entity| {
					arriving.get(entity).is_ok_and(|(loading, pending)| {
						loading
							|| pending
								.is_some_and(|pending| !pending.is_empty())
					})
				})
		})
	}
}

/// Observer: the host's page landed, so the tab's console says which url the
/// world dispatched (the boot check reads this line, then the paint's), and a
/// url the tab does not show yet is pushed onto its history.
fn follow_landing(
	ev: On<Insert<RenderSurfaceOf>>,
	navigators: Query<&Navigator>,
) {
	let Ok(navigator) = navigators.get(ev.entity) else {
		return;
	};
	let url = navigator.current_url();
	info!("dom host landed {url}");
	#[cfg(target_arch = "wasm32")]
	{
		let path = TabHistory::path(url);
		if path != TabHistory::path(&Url::coerce(document_ext::location_path()))
		{
			history_ext::push(&path);
		}
	}
}

/// The tab's back and forward buttons, delivered to its [`DomHost`].
#[cfg(target_arch = "wasm32")]
#[derive(Component)]
pub(crate) struct TabHistory(
	beet_core::exports::SendWrapper<HtmlEventListener>,
);

#[cfg(target_arch = "wasm32")]
impl TabHistory {
	/// The address a tab shows for `url`, its path and query.
	fn path(url: &Url) -> String {
		match url.query_string() {
			query if query.is_empty() => url.path_string(),
			query => format!("{}?{query}", url.path_string()),
		}
	}
}

/// System: each [`DomHost`] listens for the tab's history moves.
#[cfg(target_arch = "wasm32")]
pub(crate) fn listen_tab_history(
	hosts: Populated<Entity, (With<DomHost>, Without<TabHistory>)>,
	mut commands: Commands,
) {
	for host in hosts.iter() {
		commands.entity(host).insert(TabHistory(
			beet_core::exports::SendWrapper::new(HtmlEventListener::new(
				"popstate",
			)),
		));
	}
}

/// System: a history move navigates its host in-world to the url the tab
/// now shows, which the landing then finds already shown.
#[cfg(target_arch = "wasm32")]
pub(crate) fn follow_tab_history(
	mut hosts: Query<(Entity, &mut TabHistory)>,
	mut commands: Commands,
) {
	for (host, mut history) in hosts.iter_mut() {
		let mut moved = false;
		while history.0.try_next_event().is_some() {
			moved = true;
		}
		if !moved {
			continue;
		}
		let url = Url::coerce(document_ext::location_path());
		commands.entity(host).queue_async(async move |entity| {
			Navigator::navigate_to(entity, url).await
		});
	}
}

/// System: paint each host whose bound page has settled, once, into the
/// document body.
#[cfg(target_arch = "wasm32")]
pub(crate) fn mount_dom_hosts(world: &mut World) {
	let hosts: Vec<Entity> = world
		.query_filtered::<Entity, (
			With<DomHost>,
			With<RenderSurfaceOf>,
			Without<DomNode>,
		)>()
		.iter(world)
		.collect();
	for host in hosts {
		if !DomHost::ready(world, host) {
			continue;
		}
		let adoption =
			DomRenderer::mount(world, host, document_ext::body().into());
		PreBoot::reveal();
		let url = world
			.get::<Navigator>(host)
			.map(|navigator| navigator.current_url().to_string())
			.unwrap_or_default();
		info!("dom host painted {url} ({adoption})");
	}
}

/// Observer: a server island's placeholder painted fresh (an in-world
/// navigation) ran no script, so its island is swapped in from here.
#[cfg(target_arch = "wasm32")]
pub(crate) fn swap_painted_islands(
	ev: On<ForeignChildrenPainted>,
	placeholders: Query<(&IslandPlaceholder, &DomNode)>,
) {
	let Ok((placeholder, node)) = placeholders.get(ev.entity) else {
		return;
	};
	let Some(wrapper) = node.element().cloned() else {
		return;
	};
	async_ext::spawn_local(placeholder.clone().swap(wrapper)).detach();
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;

	/// A host paints once nothing under its page is still arriving: a store
	/// reader marked loading, or a template dependency pending, holds the
	/// first paint, across the slot's transclusion.
	#[beet_core::test]
	fn settles_once_nothing_under_the_page_loads() {
		let mut world = World::new();
		let page = world
			.spawn(children![(Element::new("main"), Loading::Pending)])
			.id();
		let host = world
			.spawn((DomHost, children![(PageSlot, Portal::new(page))]))
			.id();
		DomHost::settled(&mut world, host).xpect_false();
		let reader = world.get::<Children>(page).unwrap()[0];
		world.entity_mut(reader).remove::<Loading>();
		DomHost::settled(&mut world, host).xpect_true();
		// a pending template dependency holds it too
		let mut pending = TemplatePending::default();
		pending.register(PendingKind::Structural, "<Instance>");
		world.entity_mut(page).insert(pending);
		DomHost::settled(&mut world, host).xpect_false();
	}

	/// The frame a host first settles, the page's document-generated content
	/// is all there: a list's rows build in sync passes after the form that
	/// holds them, and a first paint without them is a page missing what the
	/// server served.
	#[beet_core::test]
	fn settles_with_the_generated_rows() {
		let mut app = world_ext::ui_app();
		let rows = ValueSchema::List(ListSchema {
			item: Box::new(ValueSchema::Struct(StructSchema {
				name: None,
				description: None,
				allow_additional: false,
				fields: vec![NamedFieldSchema::new(
					"label",
					ValueSchema::String(default()),
				)],
			})),
			min_items: None,
			max_items: None,
			unique: false,
		});
		let document = TypedDocument::new(
			rows,
			value!([{ "label": "milk" }, { "label": "eggs" }]),
		);
		let page = app
			.world_mut()
			.spawn_template(
				rsx! { <main {document.bundle()}><DynamicView/></main> },
			)
			.unwrap()
			.id();
		let host = app
			.world_mut()
			.spawn((DomHost, children![(PageSlot, Portal::new(page))]))
			.id();
		for _ in 0..8 {
			app.update();
			if DomHost::ready(app.world_mut(), host) {
				break;
			}
		}
		app.world_mut()
			.query::<&Element>()
			.iter(app.world())
			.filter(|element| element.tag() == "tr")
			// the header and one per row
			.count()
			.xpect_eq(3);
	}
}
