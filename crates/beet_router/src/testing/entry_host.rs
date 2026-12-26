//! [`EntryHost`]: an entry booted in this process onto a surface it paints,
//! what the terminal's and the pixels' hosts share.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// An entry built into a router root and opened on a surface of this process,
/// the world in reach for a case that inspects it. What a person sees and
/// touches is its surface's own, [`TuiHost`]'s cells or [`PixelHost`]'s pixels;
/// the rest, navigating and what the world alone answers, is here.
///
/// [`TuiHost`]: super::TuiHost
/// [`PixelHost`]: super::PixelHost
pub struct EntryHost {
	/// The `App` the entry runs in.
	pub app: App,
	/// The surface's page host, carrying its navigator.
	pub host: Entity,
	/// The store the entry was built from, so a case reads back what an edit
	/// persisted.
	pub store: BlobStore,
	/// The entry within the store.
	entry: FwdPath,
	/// The router the navigator serves pages from.
	router: Entity,
}

impl EntryHost {
	/// How many frames a wait steps before it fails.
	pub(super) const MAX_FRAMES: usize = 200;

	/// Load the entry at `entry` within `store` as the launch does, its package
	/// compiled and its entry activated onto a root carrying the store, on a
	/// binary painting surfaces with `painter` under the feature `feature`, then
	/// settle the async reads. Its surface is [`open`](Self::open)ed next.
	///
	/// The entry is built to be driven, not to boot: its `<CallOnReady>`
	/// would start the real `TuiServer` inside the test process, giving a
	/// `FixedPage` tree a second surface that scoped input would be routed
	/// to, so the load is held [`Inert`]. Only the load: once its `Ready`
	/// sweep has passed, the root is released, so a click runs a
	/// `bx:event:<event>` script as a person's would.
	pub(super) async fn load(
		store: BlobStore,
		entry: &str,
		feature: &'static str,
		painter: impl Plugin,
	) -> Self {
		let entry = FwdPath::new(entry).unwrap();
		let mut app = App::new();
		app.add_plugins((
			RouterPlugin,
			painter,
			NavigatorPlugin,
			PageHostPlugin,
		))
		.insert_resource(pkg_config!());
		// the primary registration a binary spawns, here one painting the
		// surface, so an entry's `<RequireCfg>` checks against it
		app.world_mut().spawn(
			crate_registration!()
				.with_feature(feature)
				.with_skip_prefix(),
		);
		let resolved = ResolvedEntry::source(store.clone(), entry.clone());
		let root = app
			.world_mut()
			.run_async_local_then(async move |world| {
				entry_build::load_entry(
					&world,
					&resolved,
					BlobCache::new(BlobStore::temp()),
					Inert,
				)
				.await
			})
			.await
			.unwrap();
		// the store reads answering the documents are tasks, so the tree
		// exists frames before they do; settling here is the boot
		AsyncRunner::settle_async_tasks(app.world_mut()).await;
		app.world_mut().entity_mut(root).remove::<Inert>();
		let router = app
			.world_mut()
			.run_system_cached_with::<_, Result<Entity>, _, _>(
				find_router,
				root,
			)
			.unwrap()
			.unwrap();
		Self {
			app,
			host: Entity::PLACEHOLDER,
			store,
			entry,
			router,
		}
	}

	/// Open the entry's home on `surface`, a [`PageHost::bundle`] and what
	/// drives it, as the session a served surface is.
	pub(super) fn open(&mut self, surface: impl Bundle) {
		self.host = self
			.app
			.world_mut()
			.spawn((
				surface,
				// the session's own layer, as a served surface carries it
				SessionTheme::layer(),
				Navigator::in_world(self.router, "/"),
			))
			.id();
		self.app.update();
	}

	/// The entry within the store.
	pub(super) fn entry(&self) -> &FwdPath { &self.entry }

	/// The path of every page the navigated router serves, sorted, read off
	/// its route tree, so a case sweeps a site's pages whatever names its
	/// posts take.
	pub fn page_paths(&self) -> Vec<String> {
		RouteTree::of(self.app.world(), self.router)
			.unwrap()
			.flatten_nodes()
			.into_iter()
			.filter(|node| node.is_page_route)
			.map(|node| {
				format!("/{}", node.path.to_string().trim_start_matches('/'))
			})
			.collect::<Vec<_>>()
			.xmap(|mut paths| {
				paths.sort();
				paths
			})
	}

	/// Advance `frames` frames, for a settle with no distinctive needle.
	pub fn settle(&mut self, frames: usize) {
		for _ in 0..frames {
			self.app.update();
		}
	}

	/// Run frames and tasks until the async work a gesture started has
	/// landed: a navigation, a write, a reload.
	pub async fn settle_tasks(&mut self) {
		for _ in 0..8 {
			self.app.update();
			AsyncRunner::settle_async_tasks(self.app.world_mut()).await;
		}
	}

	/// The `<a>` whose text reads `text`.
	fn link(&mut self, text: &str) -> Option<Entity> {
		self.app
			.world_mut()
			.run_system_once_with(
				|text: In<String>,
				 values: Query<(Entity, &Value)>,
				 parents: Query<&ChildOf>,
				 elements: Query<&Element>| {
					values
						.iter()
						.filter(|(_, value)| {
							value.as_str().ok() == Some(text.as_str())
						})
						.find_map(|(entity, _)| {
							parents.iter_ancestors(entity).find(|ancestor| {
								elements
									.get(*ancestor)
									.is_ok_and(|element| element.tag() == "a")
							})
						})
				},
				text.to_string(),
			)
			.unwrap()
	}

	/// The navigator's url as the address the page is at.
	pub(super) fn current_url(&self) -> Url {
		self.app
			.world()
			.get::<Navigator>(self.host)
			.unwrap()
			.current_url()
			.clone()
	}

	/// Run `step` on the surface's navigator, then settle.
	async fn navigate(
		&mut self,
		step: impl 'static + AsyncFnOnce(AsyncEntity) -> Result,
	) {
		let navigator = self.host;
		self.app
			.world_mut()
			.run_async_local_then(async move |world| {
				step(world.entity(navigator)).await
			})
			.await
			.unwrap();
		self.settle_tasks().await;
	}

	/// See [`SurfaceHost::goto`](super::SurfaceHost::goto).
	pub(super) async fn goto(&mut self, path: &str) {
		let url = Url::from(path);
		self.navigate(async move |navigator| {
			Navigator::navigate_to(navigator, url).await
		})
		.await;
	}

	/// See [`SurfaceHost::back`](super::SurfaceHost::back).
	pub(super) async fn back(&mut self) {
		self.navigate(async move |navigator| Navigator::back(navigator).await)
			.await;
	}

	/// See [`SurfaceHost::location`](super::SurfaceHost::location).
	pub(super) fn location(&mut self) -> String {
		// a frame first, so a poll of it sees the world move
		self.app.update();
		self.current_url().path_and_query()
	}

	/// See [`SurfaceHost::activate`](super::SurfaceHost::activate).
	pub(super) fn activate(&mut self, text: &str) {
		let shown = self
			.app
			.world_mut()
			.query::<(Entity, &Value)>()
			.iter(self.app.world())
			.find(|(_, value)| value.as_str().ok() == Some(text))
			.map(|(entity, _)| entity)
			.unwrap_or_else(|| panic!("nothing shows {text:?}"));
		let pointer = self.host;
		self.app
			.world_mut()
			.entity_mut(shown)
			.trigger(PointerUp::new(pointer));
		self.settle(8);
	}

	/// See [`SurfaceHost::click_link`](super::SurfaceHost::click_link),
	/// answering whether the page came to hold the link.
	pub(super) async fn click_link(&mut self, text: &str) -> bool {
		let mut link = None;
		for _ in 0..EntryHost::MAX_FRAMES {
			link = self.link(text);
			if link.is_some() {
				break;
			}
			AsyncRunner::step(&mut self.app).await;
		}
		let Some(link) = link else {
			return false;
		};
		let pointer = self.host;
		self.app
			.world_mut()
			.entity_mut(link)
			.trigger(PointerUp::new(pointer));
		self.settle_tasks().await;
		true
	}

	/// See [`SurfaceHost::count_tag`](super::SurfaceHost::count_tag).
	pub(super) fn count_tag(&mut self, tag: &str) -> usize {
		self.app
			.world_mut()
			.query::<&Element>()
			.iter(self.app.world())
			.filter(|element| element.tag() == tag)
			.count()
	}

	/// See [`SurfaceHost::picture`](super::SurfaceHost::picture).
	pub(super) fn picture(&mut self, alt: &str) -> String {
		self.app.update();
		self.app
			.world_mut()
			.run_system_once_with(
				|In(alt): In<String>, elements: ElementQuery| {
					elements.iter().find_map(|element| {
						let shows = |key: &str| {
							element
								.attribute(key)
								.and_then(|attribute| {
									attribute.value.as_str().ok()
								})
								.map(str::to_string)
						};
						(element.tag() == "img"
							&& shows("alt").as_deref() == Some(alt.as_str()))
						.then(|| shows("src"))
						.flatten()
					})
				},
				alt.to_string(),
			)
			.unwrap()
			.unwrap_or_else(|| panic!("the page holds no image {alt:?}"))
	}

	/// See [`SurfaceHost::wait_for_tags`](super::SurfaceHost::wait_for_tags).
	pub(super) async fn wait_for_tags(&mut self, tag: &str, count: usize) {
		for _ in 0..EntryHost::MAX_FRAMES {
			AsyncRunner::step(&mut self.app).await;
			if self.count_tag(tag) == count {
				return;
			}
		}
		panic!(
			"the page never held {count} `{tag}`, but {}",
			self.count_tag(tag)
		);
	}

	/// See [`SurfaceHost::focused`](super::SurfaceHost::focused).
	pub(super) fn focused(&mut self) -> Entity {
		// each persistent page keeps its own focus, so the one on the page
		// this surface shows
		self.app
			.world_mut()
			.run_system_once_with(
				|surface: In<Entity>,
				 focused: Query<Entity, With<Focus>>,
				 surfaces: SurfaceQuery| {
					focused.iter().find(|entity| {
						surfaces.surface_of(*entity) == Some(*surface)
					})
				},
				self.host,
			)
			.unwrap()
			.expect("nothing focused on the page shown")
	}
}
