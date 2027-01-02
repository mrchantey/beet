//! [`EntryHost`]: an entry booted in this process onto a surface it paints, a
//! terminal's cells or a window's pixels.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;
use bevy::input::keyboard::Key;
use bevy::math::IVec2;
use bevy::time::TimePlugin;
use bevy::time::TimeUpdateStrategy;

/// An entry built into a router root and opened on a surface `S` this process
/// paints, a page host with an in-world navigator, the world in reach for a
/// case that inspects it. What a person sees and touches is the surface's own
/// ([`PaintedSurface`]), the rest is here.
pub struct EntryHost<S> {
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
	/// The viewport, see [`PaintedSurface::bundle`].
	size: UVec2,
	/// What the entry's own runtime adds, see [`Self::boot_with`].
	plugin: fn(&mut App),
	surface: PhantomData<S>,
}

/// What tells the surfaces an [`EntryHost`] paints apart: how one is made, what
/// is read off it, and how a person's hand reaches it. A point is in the
/// surface's own units.
pub trait PaintedSurface: 'static + Sized {
	/// Which surface this is.
	const KIND: SurfaceKind;
	/// The feature of a binary painting it, which an entry's `<RequireCfg>`
	/// checks.
	const FEATURE: &'static str;

	/// What paints the surface and reads its input.
	fn plugin() -> impl Plugin;
	/// The surface and what drives it, a [`PageHost::bundle`] at a viewport of
	/// `size`, a terminal's in cells and a window's in css px.
	fn bundle(size: UVec2) -> impl Bundle;
	/// What was painted, for a failure to print.
	fn frame(host: &EntryHost<Self>) -> String;
	/// The painted text a [`needle`](Self::needle) is found in.
	fn text(host: &EntryHost<Self>) -> String;
	/// `text` as [`Self::text`] holds it.
	fn needle(text: &str) -> String { text.to_string() }
	/// Where the first character of each occurrence of `text` was painted.
	fn points_of(host: &EntryHost<Self>, text: &str) -> Vec<IVec2>;
	/// A point in the first form control holding `value`.
	fn control_holding(
		host: &mut EntryHost<Self>,
		value: &str,
	) -> Option<IVec2>;
	/// The middle of the first form control below the text at `label`, at or
	/// right of its start.
	fn control_below(host: &mut EntryHost<Self>, label: IVec2)
	-> Option<IVec2>;
	/// The color of the text at `point`.
	fn color_at(host: &EntryHost<Self>, point: IVec2) -> Option<Color>;
	/// Press and release the pointer at `point`, a frame each.
	fn click(host: &mut EntryHost<Self>, point: IVec2);
	/// Send `text` as a keyboard types it.
	fn type_text(host: &mut EntryHost<Self>, text: &str);
	/// Send the press and release of the named `key`.
	fn press(host: &mut EntryHost<Self>, key: &Key);
	/// Send the press and release of `key` with each of `held` down.
	fn chord(host: &mut EntryHost<Self>, held: &[Key], key: &Key);
}

impl<S: PaintedSurface> EntryHost<S> {
	/// How long the world is told each frame took, ie a transition is over
	/// after as many on any machine.
	const FRAME: Duration = Duration::from_millis(16);
	/// How many frames a wait steps before it fails.
	const MAX_FRAMES: usize = 200;
	/// How long text may take to show, whatever frames pass: what paints it
	/// may wait on a program or a socket with a time of its own.
	const TEXT_DEADLINE: Duration = Duration::from_secs(20);

	/// Boot the entry at `entry` within `store` at a `size` viewport: load it as
	/// the launch does, its package compiled and its entry activated onto a root
	/// carrying the store as the runtime's own ([`PackageStore`]), so it reaches
	/// the tables its package declares, settle the async reads, and open its
	/// home on the surface, as the session a served one is.
	///
	/// The entry is built to be driven, not to boot: its `<CallOnReady>`
	/// would start the real `TuiServer` inside the test process, giving a
	/// `FixedPage` tree a second surface that scoped input would be routed
	/// to, so the load is held [`Inert`]. Only the load: once its `Ready`
	/// sweep has passed, the root is released, so a click runs a
	/// `bx:event:<event>` script as a person's would.
	pub async fn boot(store: BlobStore, entry: &str, size: UVec2) -> Self {
		Self::boot_with(store, entry, size, |_| {}).await
	}

	/// [`Self::boot`] of a downstream's entry, `plugin` adding what its runtime
	/// has beyond beet's own before anything loads, on a
	/// [reload](SurfaceHost::reload) too.
	pub async fn boot_with(
		store: BlobStore,
		entry: &str,
		size: UVec2,
		plugin: fn(&mut App),
	) -> Self {
		let entry = FwdPath::new(entry).unwrap();
		let mut app = App::new();
		app.add_plugins((
			RouterPlugin,
			S::plugin(),
			NavigatorPlugin,
			PageHostPlugin,
			TimePlugin,
		))
		.insert_resource(TimeUpdateStrategy::ManualDuration(Self::FRAME))
		.insert_resource(pkg_config!())
		// a suite reads no lexicon over the network, only those it gives
		.insert_resource(PublishedLexicons::offline())
		.add_plugins(plugin);
		// the primary registration a binary spawns, here one painting the
		// surface, so an entry's `<RequireCfg>` checks against it
		app.world_mut().spawn(
			crate_registration!()
				.with_feature(S::FEATURE)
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
					(Inert, PackageStore),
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
		let host = Self::open_surface(app.world_mut(), router, size);
		app.update();
		Self {
			app,
			host,
			store,
			entry,
			router,
			size,
			plugin,
			surface: PhantomData,
		}
	}

	/// Another surface of whoever is at the first, on the home page: a second
	/// terminal or window of one runtime. What the host does and reads is of
	/// the surface [`host`](Self::host) names, so a case works this one by
	/// naming it.
	pub async fn open_another(&mut self) -> Entity {
		let surface =
			Self::open_surface(self.app.world_mut(), self.router, self.size);
		self.settle_tasks().await;
		surface
	}

	/// A surface at a viewport of `size` on the home page of `router`.
	fn open_surface(world: &mut World, router: Entity, size: UVec2) -> Entity {
		world
			.spawn((
				S::bundle(size),
				// whoever is at the process's own surface runs it
				SurfaceCaller(Caller::Package),
				// the session's own, as a served surface carries it
				SessionTheme::surface(default()),
				Navigator::in_world(router, "/"),
			))
			.id()
	}

	/// What was painted, for a failure to print.
	pub fn frame(&self) -> String { S::frame(self) }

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
	fn current_url(&self) -> Url {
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

	/// Where the `nth` (0-based) occurrence of `text` was painted, stepping
	/// frames until it is, since what a gesture aims at may bind a frame after
	/// the layout it sits in. Several generated controls share a label (every
	/// collection has an `add`), so a click names which one.
	fn point_of(&mut self, text: &str, nth: usize) -> IVec2 {
		for _ in 0..Self::MAX_FRAMES {
			if let Some(point) = S::points_of(self, text).get(nth) {
				return *point;
			}
			self.app.update();
		}
		panic!(
			"text {text:?} is painted fewer than {} times in frame:\n{}",
			nth + 1,
			self.frame()
		);
	}

	/// Click the last occurrence of `text`.
	fn click_last(&mut self, text: &str) {
		// none falls through to `point_of`, whose panic names the missing text
		// and prints the frame
		let count = S::points_of(self, text).len();
		let point = self.point_of(text, count.saturating_sub(1));
		S::click(self, point);
	}

	/// Advance frames until the text of one passes `done`, else fail naming
	/// `waiting` and the frame. Tasks progress between frames, since on wasm
	/// they share the thread and a page still loading would never paint.
	async fn step_until_text(
		&mut self,
		waiting: &str,
		mut done: impl FnMut(&str) -> bool,
	) {
		let clock = OwnClock::start();
		while clock.elapsed() < Self::TEXT_DEADLINE {
			AsyncRunner::step(&mut self.app).await;
			if done(&S::text(self)) {
				return;
			}
		}
		panic!("{waiting}, frame:\n{}", self.frame());
	}

	/// How many `tag` elements the world holds.
	fn tag_count(&mut self, tag: &str) -> usize {
		self.app
			.world_mut()
			.query::<&Element>()
			.iter(self.app.world())
			.filter(|element| element.tag() == tag)
			.count()
	}
}

/// The text `root` shows, its parts as they are read.
fn text_of(
	root: Entity,
	tree: &RenderTreeQuery,
	values: &Query<(Entity, &Value), Without<Element>>,
) -> String {
	tree.iter_descendants_inclusive_depth_first(root)
		.filter_map(|entity| values.get(entity).ok())
		.map(|(_, value)| value.to_string())
		.collect()
}

impl<S: PaintedSurface> SurfaceHost for EntryHost<S> {
	type Focus = Entity;
	const KIND: SurfaceKind = S::KIND;

	async fn goto(&mut self, path: &str) {
		let url = Url::from(path);
		self.navigate(async move |navigator| {
			Navigator::navigate_to(navigator, url).await
		})
		.await;
	}

	async fn reload(&mut self) {
		let location = self.current_url().path_and_query();
		*self = Self::boot_with(
			self.store.clone(),
			self.entry.as_str(),
			self.size,
			self.plugin,
		)
		.await;
		if location != "/" {
			self.goto(&location).await;
		}
	}

	async fn back(&mut self) {
		self.navigate(async move |navigator| Navigator::back(navigator).await)
			.await;
	}

	async fn location(&mut self) -> String {
		// a frame first, so a poll of it sees the world move
		self.app.update();
		self.current_url().path_and_query()
	}

	async fn click_text(&mut self, text: &str) {
		let point = self.point_of(text, 0);
		S::click(self, point);
		self.settle(4);
	}

	async fn activate(&mut self, text: &str) {
		// the value reading `text`, else the control, whose text may be parted
		// by a binding
		let shown = self
			.app
			.world_mut()
			.run_system_once_with(
				|In(text): In<String>,
				 values: Query<(Entity, &Value), Without<Element>>,
				 focusables: Query<Entity, With<Focusable>>,
				 tree: RenderTreeQuery| {
					values
						.iter()
						.find(|(_, value)| value.as_str().ok() == Some(&*text))
						.map(|(entity, _)| entity)
						.or_else(|| {
							focusables.iter().find(|entity| {
								text_of(*entity, &tree, &values).contains(&text)
							})
						})
				},
				text.to_string(),
			)
			.unwrap()
			.unwrap_or_else(|| panic!("nothing shows {text:?}"));
		let pointer = self.host;
		let world = self.app.world_mut();
		// a press focuses what it lands on, which no script does
		let focused = world.query_filtered_once::<Entity, With<Focus>>();
		world.entity_mut(shown).trigger(PointerDown::new(pointer));
		world.flush();
		for entity in focused {
			world.entity_mut(entity).insert(Focus);
		}
		world.flush();
		world.entity_mut(shown).trigger(PointerUp::new(pointer));
		self.settle(8);
	}

	async fn click_link(&mut self, text: &str) {
		let mut link = None;
		for _ in 0..Self::MAX_FRAMES {
			link = self.link(text);
			if link.is_some() {
				break;
			}
			AsyncRunner::step(&mut self.app).await;
		}
		let Some(link) = link else {
			panic!("no link reads {text:?} in frame:\n{}", self.frame());
		};
		let pointer = self.host;
		self.app
			.world_mut()
			.entity_mut(link)
			.trigger(PointerUp::new(pointer));
		self.settle_tasks().await;
	}

	async fn click_control(&mut self, value: &str) {
		for _ in 0..Self::MAX_FRAMES {
			if let Some(point) = S::control_holding(self, value) {
				S::click(self, point);
				self.settle(4);
				return;
			}
			AsyncRunner::step(&mut self.app).await;
		}
		panic!("no control holds {value:?} in frame:\n{}", self.frame());
	}

	async fn click_control_of(&mut self, label: &str, nth: usize) {
		let start = self.point_of(label, nth);
		let point = S::control_below(self, start).unwrap_or_else(|| {
			panic!(
				"no control below occurrence {nth} of {label:?} at {start} in \
				 frame:\n{}",
				self.frame()
			)
		});
		S::click(self, point);
		self.settle(4);
	}

	async fn choose(&mut self, current: &str, option: &str) {
		self.click_last(&format!("{current} \u{25be}"));
		self.settle(8);
		self.click_last(option);
		self.settle(8);
	}

	async fn choose_of(&mut self, label: &str, option: &str) {
		self.click_control_of(label, 0).await;
		self.type_text(option).await;
		self.press(Key::Enter).await;
	}

	async fn set_color(&mut self, current: &str, next: &str) {
		// the hex text field beside the swatch, its caret at the end
		self.click_control(current).await;
		for _ in current.chars() {
			self.press(Key::Backspace).await;
		}
		self.type_text(next).await;
		// the field writes as its focus leaves
		self.press(Key::Tab).await;
	}

	async fn type_text(&mut self, text: &str) {
		S::type_text(self, text);
		self.settle(8);
	}

	async fn press(&mut self, key: Key) {
		match &key {
			Key::Character(text) => S::type_text(self, text),
			key => S::press(self, key),
		}
		self.settle(8);
	}

	async fn chord(&mut self, held: &[Key], key: Key) {
		S::chord(self, held, &key);
		self.settle(8);
	}

	async fn wait_for_count(&mut self, text: &str, count: usize) {
		let needle = S::needle(text);
		self.step_until_text(
			&format!("the frame never showed {text:?} {count} times"),
			|shown| shown.matches(&needle).count() >= count,
		)
		.await;
	}

	async fn wait_for_in_order(&mut self, texts: &[&str]) {
		let needles =
			texts.iter().map(|text| S::needle(text)).collect::<Vec<_>>();
		let needles = needles.iter().map(String::as_str).collect::<Vec<_>>();
		self.step_until_text(
			&format!("the frame never showed {texts:?} in order"),
			|shown| shows_in_order(shown, &needles),
		)
		.await;
	}

	async fn wait_for_absence(&mut self, text: &str) {
		let needle = S::needle(text);
		self.step_until_text(
			&format!("the frame kept showing {text:?}"),
			|shown| !shown.contains(&needle),
		)
		.await;
	}

	async fn count_text(&mut self, text: &str) -> usize {
		S::text(self).matches(&S::needle(text)).count()
	}

	async fn color_of(&mut self, text: &str) -> Option<Color> {
		let point = self.point_of(text, 0);
		S::color_at(self, point)
	}

	async fn count_tag(&mut self, tag: &str) -> usize { self.tag_count(tag) }

	async fn picture(&mut self, alt: &str) -> String {
		self.app.update();
		self.app
			.world_mut()
			.run_system_once_with(
				|In((host, alt)): In<(Entity, String)>,
				 pages: Query<&SurfaceRefs>,
				 tree: RenderTreeQuery,
				 elements: ElementQuery| {
					let page = pages.get(host).ok()?.page();
					// the first as the page reads, not as the world stores them
					tree.iter_descendants_inclusive_depth_first(page).find_map(
						|entity| {
							let element = elements.get(entity).ok()?;
							let shows = |key: &str| {
								element
									.attribute(key)
									.and_then(|attribute| {
										attribute.value.as_str().ok()
									})
									.map(str::to_string)
							};
							(element.tag() == "img"
								&& shows("alt").as_deref()
									== Some(alt.as_str()))
							.then(|| shows("src"))
							.flatten()
						},
					)
				},
				(self.host, alt.to_string()),
			)
			.unwrap()
			.unwrap_or_else(|| panic!("the page holds no image {alt:?}"))
	}

	async fn wait_for_tags(&mut self, tag: &str, count: usize) {
		for _ in 0..Self::MAX_FRAMES {
			AsyncRunner::step(&mut self.app).await;
			if self.tag_count(tag) == count {
				return;
			}
		}
		panic!(
			"the page never held {count} `{tag}`, but {}",
			self.tag_count(tag)
		);
	}

	async fn focused(&mut self) -> Entity {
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

	async fn focused_name(&mut self) -> Option<String> {
		// a frame first, so a poll of it sees the world move
		AsyncRunner::step(&mut self.app).await;
		self.app
			.world_mut()
			.run_system_once_with(
				|surface: In<Entity>,
				 focused: Query<Entity, With<Focus>>,
				 surfaces: SurfaceQuery,
				 tree: RenderTreeQuery,
				 values: Query<(Entity, &Value), Without<Element>>,
				 elements: ElementQuery| {
					let entity = focused.iter().find(|entity| {
						surfaces.surface_of(*entity) == Some(*surface)
					})?;
					let name = elements
						.get(entity)
						.map(|element| element.attribute_string("name"))
						.unwrap_or_default();
					if !name.is_empty() {
						return Some(name);
					}
					text_of(entity, &tree, &values).trim().to_string().xsome()
				},
				self.host,
			)
			.unwrap()
	}

	async fn stored(&self, path: &str) -> SeedDocument {
		ExampleStore::document(&self.store, path).await
	}

	fn allow_faults(&mut self, needle: &str) {
		TestScope::excuse_escapes(needle);
	}

	async fn close(self) {}
}
