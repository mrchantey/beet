//! [`RecordParamsPlugin`]: each [`RecordParams`]'s record and the url of the page
//! showing it, kept together.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::*;
use bevy::ecs::component::Mutable;
use bevy::ecs::system::SystemParam;

/// Keeps each [`RecordParams`]'s record and the url of the page showing it
/// together (design items 309 and 345), the record's half being
/// `beet_scene`'s, which lays the url over it as it lands.
///
/// - **The request**: a `RecordParams` built for a request captures its params,
///   the url the page was opened at, a navigation, a reload or a move through
///   the tab's history alike, so the page reads its url as it is built and
///   the server's first paint shows it. A [`RecordRows`] captures them too,
///   opening the row its `select` param names, whose own `RecordParams`
///   writes that name back as another row opens.
/// - **An edit** of the record, or its base moving as a draft is saved or
///   discarded, replaces the params the adapter owns in the url its surface
///   shows: no navigation, no route invoked and nothing saved, a tab's own
///   address replaced in place ([`DomHost::replace_address`]) rather than pushed, and a
///   burst of edits written once per [`WRITE_INTERVAL`](Self::WRITE_INTERVAL).
///   Arriving writes nothing, so a url keeps its spelling until its user
///   edits. A page shown in an element of its own ([`FollowsLinks`]), ie a
///   pane's, has a url of its own there ([`ReplaceUrl`]), its surface's left
///   as it is. That url changed elsewhere ([`UrlReplaced`]) is laid over the
///   record again.
/// - **A url too long**, past [`RecordParams::MAX_URL_LENGTH`] counted whole, or
///   a history write the tab refuses, leaves the last url written and marks
///   the record [`RecordParamsStale`] until the state fits again.
/// - **A share link** ([`ShareUrl`]) encodes the record's changes from what
///   every recipient holds, its fields' defaults or the file its list opens,
///   with the selection dropped, refused while too long.
#[derive(Default)]
pub struct RecordParamsPlugin;

impl Plugin for RecordParamsPlugin {
	fn build(&self, app: &mut App) {
		app.add_observer(capture_request::<RecordParams>)
			.add_observer(capture_request::<RecordRows>)
			.add_observer(share)
			.add_observer(read_replaced)
			.add_systems(PostUpdate, (follow_records, write_urls).chain());
	}
}

impl RecordParamsPlugin {
	/// The least time between two url writes on one surface, so a burst of
	/// edits writes the last of them and a browser never throttles its
	/// history.
	pub const WRITE_INTERVAL: Duration = Duration::from_millis(100);
}

/// What the url of a [`RecordParams`]'s page last said of its record: the value
/// and the base it was encoded from, so arriving and reading again write
/// nothing.
#[derive(Debug, Clone, PartialEq, Component)]
struct RecordParamsWritten {
	value: Value,
	base: Value,
}

/// Marks a record edited before its page was shown on any surface, its url
/// written once it is.
#[derive(Debug, Default, Clone, Copy, Component)]
struct RecordParamsUnshown;

/// The url a page's holder ([`PageUrlQuery`]) is to show next, written once a
/// surface's interval has passed and at once by what [`FollowsLinks`], and the
/// records whose edits it carries.
#[derive(Debug, Clone, Component)]
struct PendingUrl {
	/// The url it is written in place of.
	replaces: Url,
	url: Url,
	records: Vec<Entity>,
}

/// What holds the url of the page an entity is on: the nearest that
/// [`FollowsLinks`], else the [`Navigator`] of its surface.
#[derive(SystemParam)]
struct PageUrlQuery<'w, 's> {
	links: LinkQuery<'w, 's>,
	surfaces: SurfaceQuery<'w, 's>,
	navigators: Query<'w, 's, &'static Navigator>,
}

impl PageUrlQuery<'_, '_> {
	/// The holder of the url `entity`'s page is at and the url, `None` for a
	/// page rendered once.
	fn get(&self, entity: Entity) -> Option<(Entity, &Url)> {
		self.links.follower_of(entity).or_else(|| {
			let surface = self.surfaces.surface_of(entity)?;
			let navigator = self.navigators.get(surface).ok()?;
			Some((surface, navigator.current_url()))
		})
	}

	/// `url` of the page `entity` is on as an address bar spells it: in a tab
	/// with the page's origin and fragment, elsewhere as it stands.
	#[cfg_attr(not(target_arch = "wasm32"), allow(unused_variables))]
	fn spell(&self, entity: Entity, url: &Url) -> String {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				let origin = document_ext::origin().unwrap_or_default();
				match self.links.follower_of(entity) {
					Some(_) => format!("{origin}{url}"),
					None => format!(
						"{origin}{}{}",
						url.path_and_query(),
						document_ext::location_hash()
					),
				}
			} else {
				url.to_string()
			}
		}
	}
}

/// A surface's url writes, one per [`RecordParamsPlugin::WRITE_INTERVAL`].
#[derive(Debug, Clone, Deref, DerefMut, Component)]
pub(super) struct SurfaceUrlWrites(Throttle);

impl Default for SurfaceUrlWrites {
	fn default() -> Self {
		Self(Throttle::new(RecordParamsPlugin::WRITE_INTERVAL))
	}
}

/// What reads the params of the request its page is built for.
trait CaptureRequest: Component<Mutability = Mutable> {
	/// Capture `params` as that request's.
	fn capture(&mut self, params: Option<RequestParams>);
}

impl CaptureRequest for RecordParams {
	fn capture(&mut self, params: Option<RequestParams>) {
		self.set_request(params);
	}
}

/// A list's first listing opens the row its url selects.
impl CaptureRequest for RecordRows {
	fn capture(&mut self, params: Option<RequestParams>) {
		self.set_request(params);
	}
}

/// Observer: capture the params of the request the page of a `T` is built for,
/// in place, so it reads them as it lands.
fn capture_request<T: CaptureRequest>(
	ev: On<Insert<T>>,
	stack: Option<Res<RequestContextStack>>,
	// a page's clone lands still held, unheld once whole
	mut captures: Query<&mut T, Allow<Held>>,
) {
	let Ok(mut capture) = captures.get_mut(ev.entity) else {
		return;
	};
	let params = stack
		.as_ref()
		.and_then(|stack| stack.try_current())
		.map(|cx| cx.parts().params().clone());
	capture.capture(params);
}

/// System: each params-bound record edited, or its base moved, since its url
/// was last written writes its changes into the url its page is at,
/// pending until [`write_urls`] writes it.
fn follow_records(
	changed: Populated<
		(
			Entity,
			&RecordParams,
			&Record,
			&RecordParamsBinding,
			Option<&RecordParamsWritten>,
		),
		Or<(
			Changed<Record>,
			Changed<RecordParamsBinding>,
			With<RecordParamsUnshown>,
		)>,
	>,
	urls: PageUrlQuery,
	held_urls: Query<&PendingUrl>,
	registry: Res<AppTypeRegistry>,
	mut commands: Commands,
) {
	let types = registry.read();
	let resolver = SchemaResolver::default().with_types(&types);
	// what each holder is to show, so two records edited at once compose
	let mut pending = HashMap::<Entity, PendingUrl>::default();
	for (entity, record_params, record, binding, written) in changed.iter() {
		let now = RecordParamsWritten {
			value: record.value.clone(),
			base: binding.base.clone(),
		};
		let Some((holder, page_url)) = urls.get(entity) else {
			// a page not yet shown, or rendered once and never to be: what it
			// arrived with is its url's, and an edit since waits on a surface
			let mut entity = commands.entity(entity);
			match written {
				None => entity.insert(now),
				Some(written) if *written != now => {
					entity.insert(RecordParamsUnshown)
				}
				Some(_) => entity.remove::<RecordParamsUnshown>(),
			};
			continue;
		};
		commands.entity(entity).remove::<RecordParamsUnshown>();
		// one for a page its holder has left goes unwritten
		let held = held_urls
			.get(holder)
			.ok()
			.filter(|held| held.replaces == *page_url);
		let current = pending
			.get(&holder)
			.map(|next| &next.url)
			.or(held.map(|held| &held.url))
			.unwrap_or(page_url);
		// arriving writes nothing, nor does a record its url already says,
		// selection and all, so opening a listed row writes its selection
		if written.is_none_or(|written| *written == now)
			&& record_params.says_selection(current, binding.selected.as_ref())
		{
			if written.is_none() {
				commands.entity(entity).insert(now);
			}
			continue;
		}
		commands.entity(entity).insert(now);
		let next = pending.entry(holder).or_insert_with(|| match held {
			Some(held) => held.clone(),
			None => PendingUrl {
				replaces: page_url.clone(),
				url: page_url.clone(),
				records: Vec::new(),
			},
		});
		let url = record_params
			.contract(resolver, &binding.schema, Some(&binding.base))
			.and_then(|contract| {
				record_params
					.encode(
						resolver,
						&binding.schema,
						&record.value,
						&binding.base,
					)
					.map(|changes| {
						record_params.url_selecting(
							record_params
								.url_with(&contract, &next.url, changes),
							binding.selected.as_ref(),
						)
					})
			});
		let url = match url {
			Ok(url) => url,
			Err(err) => {
				commands.queue(move |world: &mut World| {
					world.handle_command_error::<RecordParamsPlugin>(err)
				});
				continue;
			}
		};
		match RecordParams::assert_fits(&urls.spell(entity, &url)) {
			Ok(()) => {
				next.url = url;
				next.records.push(entity);
				commands.queue(move |world: &mut World| {
					mark_stale(world, entity, None)
				});
			}
			Err(err) => {
				let stale = RecordParamsStale::new(
					RecordParamsStaleKind::Overflow,
					err.to_string(),
				);
				commands.queue(move |world: &mut World| {
					mark_stale(world, entity, Some(stale))
				});
			}
		}
	}
	for (holder, next) in pending {
		commands.entity(holder).insert(next);
	}
}

/// System: write each pending url, a surface's once its interval has passed,
/// unless its holder has gone to another since: a navigator's current entry replaced, and a
/// tab's address with it, or the page of what [`FollowsLinks`].
fn write_urls(
	mut pending: Populated<(
		Entity,
		&PendingUrl,
		Option<&FollowsLinks>,
		Option<&mut Navigator>,
		Option<&mut SurfaceUrlWrites>,
		Has<DomHost>,
	)>,
	mut commands: Commands,
) {
	let now = Instant::now();
	for (holder, next, follows, navigator, writes, tab) in pending.iter_mut() {
		// the interval is a surface's, whose history a browser throttles, where
		// what follows its own links keeps its url in a record
		if writes.is_some_and(|mut writes| !writes.try_pass(now)) {
			continue;
		}
		commands.entity(holder).remove::<PendingUrl>();
		let current = follows
			.map(|follows| &follows.page)
			.or(navigator.as_ref().map(|navigator| navigator.current_url()));
		if current != Some(&next.replaces) {
			continue;
		}
		let written = match tab {
			true => DomHost::replace_address(&next.url),
			false => Ok(()),
		};
		let stale = match (written, navigator) {
			(Ok(()), Some(mut navigator)) => {
				navigator.replace_url(next.url.clone());
				None
			}
			(Ok(()), None) => {
				commands.trigger(ReplaceUrl {
					entity: holder,
					url: next.url.clone(),
				});
				None
			}
			(Err(err), _) => RecordParamsStale::new(
				RecordParamsStaleKind::History,
				err.to_string(),
			)
			.xsome(),
		};
		for record in next.records.clone() {
			let stale = stale.clone();
			commands.queue(move |world: &mut World| {
				mark_stale(world, record, stale)
			});
		}
	}
}

/// Observer: lay the url of a page changed elsewhere over each record it carries,
/// as arriving at it does, and open the row it selects.
fn read_replaced(
	ev: On<UrlReplaced>,
	mut records: Query<(
		Entity,
		&mut RecordParams,
		&mut Record,
		&RecordParamsBinding,
		Option<&ChildOf>,
	)>,
	rows: Query<&RecordRow>,
	children: Query<&Children>,
	urls: PageUrlQuery,
	registry: Res<AppTypeRegistry>,
	mut commands: Commands,
) -> Result {
	let types = registry.read();
	let resolver = SchemaResolver::default().with_types(&types);
	for (entity, mut record_params, mut record, binding, parent) in
		records.iter_mut()
	{
		if urls.get(entity).map(|(holder, _)| holder) != Some(ev.entity) {
			continue;
		}
		record_params.set_request(Some(ev.url.params().clone()));
		// another row was opened, whose own record this one is not
		if let Some(selected) = record_params
			.selection()?
			.filter(|key| binding.selected.as_deref() != Some(key.as_str()))
		{
			let row = parent
				.and_then(|parent| children.get(parent.parent()).ok())
				.into_iter()
				.flat_map(|children| children.iter())
				.find(|row| {
					rows.get(*row)
						.is_ok_and(|row| row.name.as_str() == selected.as_str())
				});
			if let Some(entity) = row {
				commands.trigger(OpenRecord { entity });
				continue;
			}
		}
		let value = record_params.resolve(
			resolver,
			&binding.schema,
			binding.base.clone(),
		)?;
		commands.entity(entity).insert(RecordParamsWritten {
			value: value.clone(),
			base: binding.base.clone(),
		});
		if record.value != value {
			record.value = value;
		}
	}
	OK
}

/// Observer: answer a [`ShareUrl`] with the share link of the `RecordParams`
/// record it reaches.
fn share(
	ev: On<ShareUrl>,
	records: RecordResolver,
	record_params_query: AncestorQuery<(
		Entity,
		&RecordParams,
		&Record,
		&RecordParamsBinding,
	)>,
	urls: PageUrlQuery,
	registry: Res<AppTypeRegistry>,
) {
	let Some(reply) = ev.reply.claim() else {
		return;
	};
	let answer = (|| {
		let (entity, record_params, record, binding) =
			// a control beside the record, ie in a list's editor, reaches it
			// through its binding
			record_params_query
				.get(records.entity(ev.entity, &RecordPath::Ancestor))
				.or_else(|_| record_params_query.get(ev.entity))
				.map_err(|_| {
				bevyhow!(
					"{} is bound under no `RecordParams` to share",
					ev.entity
				)
			})?;
		let current = urls
			.get(entity)
			.map(|(_, url)| url.clone())
			.unwrap_or_else(|| Url::coerce("/"));
		if !binding.is_shareable {
			bevybail!(
				"a share link of {} would show nothing: its list names no \
				 row to `open`",
				ev.entity
			);
		}
		let types = registry.read();
		let url = record_params.share(
			SchemaResolver::default().with_types(&types),
			&binding.schema,
			&current,
			&record.value,
			&binding.defaults,
		)?;
		let full = urls.spell(entity, &url);
		RecordParams::assert_fits(&full)?;
		Value::Str(full.into()).xok()
	})();
	reply.signal(answer);
}

/// Mark the params-bound record on `entity` and each element it holds
/// `stale`, or no longer.
fn mark_stale(
	world: &mut World,
	entity: Entity,
	stale: Option<RecordParamsStale>,
) {
	for marked in LayeredRecord::marked(world, entity) {
		let mut marked = world.entity_mut(marked);
		match &stale {
			Some(stale) => {
				marked.insert(stale.clone());
			}
			None => {
				marked.remove::<RecordParamsStale>();
			}
		}
	}
	if let Some(stale) = stale {
		world.handle_command_error::<RecordParamsPlugin>(
			bevyhow!("{}", stale.message)
				.with_severity(bevy::ecs::error::Severity::Warning),
		);
	}
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::*;
	use bevy::math::UVec2;

	/// A counter whose count is its url's.
	const COUNTER: &str = r#"<p {Record{value:{count:0}}} {RecordParams}>{$record:count} counted</p>"#;

	/// The counter page served on a navigator opened at `home`, its page
	/// host and navigator one surface.
	async fn counter_at(home: &str) -> (App, Entity) {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			RouterPlugin,
			RealtimeParsePlugin,
			PageHostPlugin,
			NavigatorPlugin,
		));
		test_package::load_files(app.world_mut(), &[
			("counter.bsx", COUNTER),
			(
				"main.bsx",
				r#"<Router><Route path="counter" {ScenePage{document:"counter.bsx"}}/></Router>"#,
			),
		])
		.await;
		let router = app
			.world_mut()
			.query_filtered::<Entity, With<Router>>()
			.single(app.world())
			.unwrap();
		let host = app
			.world_mut()
			.spawn((
				PageHost::bundle(DoubleBuffer::new(UVec2::new(40, 8))),
				Navigator::in_world(router, home),
			))
			.id();
		// bound, and its page shown on the host, so an edit has a url to
		// write, however late the page is bound to its surface
		drive_while(&mut app, |app| {
			bound(app).is_none_or(|entity| {
				app.world_mut()
					.with_state::<SurfaceQuery, _>(|surfaces| {
						surfaces.surface_of(entity)
					})
					.is_none()
			})
		})
		.await;
		(app, host)
	}

	/// Drive `app` a frame at a time, yielding to the host between each,
	/// while `keep_going` answers true.
	async fn drive_while(
		app: &mut App,
		mut keep_going: impl FnMut(&mut App) -> bool,
	) {
		for _ in 0..200 {
			app.update();
			if !keep_going(app) {
				return;
			}
			time_ext::sleep_millis(0).await;
		}
		panic!("never settled");
	}

	/// Drive `app` past the write interval until no url is pending, so an
	/// edit staged since is written, waiting on the write itself.
	async fn drive_past_interval(app: &mut App) {
		time_ext::sleep(RecordParamsPlugin::WRITE_INTERVAL).await;
		app.update();
		drive_while(app, |app| {
			app.world_mut()
				.query::<&super::PendingUrl>()
				.iter(app.world())
				.next()
				.is_some()
		})
		.await;
	}

	/// The params-bound record, once bound.
	fn bound(app: &mut App) -> Option<Entity> {
		app.world_mut()
			.query_filtered::<Entity, (With<RecordParams>, With<RecordParamsBinding>)>(
			)
			.iter(app.world())
			.next()
	}

	fn record(app: &mut App) -> Value {
		let entity = bound(app).unwrap();
		app.world().get::<Record>(entity).unwrap().value.clone()
	}

	fn set_count(app: &mut App, count: i64) {
		let entity = bound(app).unwrap();
		app.world_mut().get_mut::<Record>(entity).unwrap().value =
			value!({ "count": count });
	}

	fn url(app: &App, host: Entity) -> String {
		app.world()
			.get::<Navigator>(host)
			.unwrap()
			.current_url()
			.to_string()
	}

	fn stale(app: &mut App) -> Option<RecordParamsStaleKind> {
		let entity = bound(app).unwrap();
		app.world()
			.get::<RecordParamsStale>(entity)
			.map(|stale| stale.kind)
	}

	/// The page reads its url as it is built, arriving writes nothing, and
	/// an edit replaces the params the adapter owns, in place.
	#[beet_core::test]
	async fn an_edit_replaces_its_own_params() {
		let (mut app, host) = counter_at("counter?utm_source=x&count=3").await;
		record(&mut app).xpect_eq(value!({ "count": 3 }));
		drive_past_interval(&mut app).await;
		url(&app, host).xpect_contains("counter?utm_source=x&count=3");

		set_count(&mut app, 5);
		drive_past_interval(&mut app).await;
		url(&app, host).xpect_contains("counter?utm_source=x&count=5");
		// back at the default the param goes
		set_count(&mut app, 0);
		drive_past_interval(&mut app).await;
		url(&app, host)
			.xpect_contains("counter?utm_source=x")
			.xnot()
			.xpect_contains("count=");
	}

	/// An edit made while the page is on no surface is written once it is
	/// shown on one.
	#[beet_core::test]
	async fn an_edit_before_a_surface_is_written_on_it() {
		let (mut app, host) = counter_at("counter?count=3").await;
		drive_past_interval(&mut app).await;
		let page = app.world().get::<SurfaceRefs>(host).unwrap().page();
		app.world_mut().entity_mut(page).remove::<SurfaceRef>();
		set_count(&mut app, 5);
		for _ in 0..3 {
			app.update();
		}
		url(&app, host).xpect_contains("counter?count=3");
		app.world_mut().entity_mut(page).insert(SurfaceRef(host));
		drive_past_interval(&mut app).await;
		url(&app, host).xpect_contains("counter?count=5");
	}

	/// A burst of edits writes the last of them.
	#[beet_core::test]
	async fn a_burst_writes_its_last_edit() {
		let (mut app, host) = counter_at("counter").await;
		for count in 1..=4 {
			set_count(&mut app, count);
			app.update();
		}
		drive_past_interval(&mut app).await;
		url(&app, host).xpect_contains("counter?count=4");
	}

	/// A url past the budget is left as last written, the record marked
	/// stale until it fits again.
	#[beet_core::test]
	async fn an_overflow_is_marked_until_it_fits() {
		let (mut app, host) = counter_at("counter").await;
		let entity = bound(&mut app).unwrap();
		app.world_mut().get_mut::<Record>(entity).unwrap().value =
			value!({ "count": "x".repeat(RecordParams::MAX_URL_LENGTH) });
		drive_past_interval(&mut app).await;
		stale(&mut app).xpect_eq(Some(RecordParamsStaleKind::Overflow));
		url(&app, host).xnot().xpect_contains("count=");
		// a state too long is never shared as current
		share(&mut app)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("longer than");

		set_count(&mut app, 7);
		drive_past_interval(&mut app).await;
		stale(&mut app).xpect_none();
		url(&app, host).xpect_contains("counter?count=7");
	}

	/// A history write the tab refuses leaves the last url written and marks
	/// the record stale, until a write lands again. Native only, where a
	/// [`DomHost`] has no tab to write to: a wasm test runtime has a window
	/// but no document, which the host's dom systems need.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn a_history_failure_is_marked_until_written() {
		let (mut app, host) = counter_at("counter").await;
		// off a tab, a tab's history refuses every write
		app.world_mut().entity_mut(host).insert(DomHost);
		set_count(&mut app, 4);
		drive_past_interval(&mut app).await;
		stale(&mut app).xpect_eq(Some(RecordParamsStaleKind::History));
		url(&app, host).xnot().xpect_contains("count=");

		app.world_mut().entity_mut(host).remove::<DomHost>();
		set_count(&mut app, 5);
		drive_past_interval(&mut app).await;
		stale(&mut app).xpect_none();
		url(&app, host).xpect_contains("counter?count=5");
	}

	/// A share link carries the record's changes from its defaults.
	#[beet_core::test]
	async fn shares_its_changes() {
		let (mut app, _) = counter_at("counter?utm_source=x").await;
		set_count(&mut app, 2);
		app.update();
		share(&mut app)
			.await
			.unwrap()
			.xfmt()
			.xpect_contains("counter?utm_source=x&count=2");
	}

	/// A record a link selecting nothing would not show has no share link.
	#[beet_core::test]
	async fn refuses_a_link_showing_nothing() {
		let (mut app, _) = counter_at("counter").await;
		let entity = bound(&mut app).unwrap();
		app.world_mut()
			.get_mut::<RecordParamsBinding>(entity)
			.unwrap()
			.is_shareable = false;
		share(&mut app)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no row to `open`");
	}

	/// The share link of the params-bound record, or why it is refused.
	async fn share(app: &mut App) -> Result<Value> {
		let entity = bound(app).unwrap();
		let (reply, shared) = EventReply::new();
		app.world_mut()
			.entity_mut(entity)
			.trigger(|entity| ShareUrl {
				entity,
				reply: reply.clone(),
			});
		shared.wait().await
	}
}
