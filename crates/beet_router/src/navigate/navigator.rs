use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::CarriedText;
use beet_ui::prelude::ColorSchemeParams;
use beet_ui::prelude::SurfaceRefs;

const DEFAULT_HOME: &str = "about:blank";

/// How a [`Navigator`] request travels to reach a page.
///
/// Two independent transports, chosen at construction: a real network fetch for
/// remote URLs, or an in-world dispatch to a local router entity for browsing the
/// runtime's own routes without a socket. The transport decides only *how the request
/// travels*, not what becomes of the result (that fork lives in the render step).
#[derive(Debug, Clone, Default)]
pub enum NavigatorTransport {
	/// Normal network fetch via [`Request::send`], for remote URLs.
	#[default]
	Http,
	/// Dispatch the path straight to a local `router` entity in-world, no socket.
	/// The live TUI browsing its own site uses this.
	InWorld {
		/// The router entity requests are dispatched to.
		router: Entity,
	},
}

/// Why a [`Navigator`] loaded a page, so a surface tells a page load from a
/// page it already counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadCause {
	/// The navigator's first page: in a browser tab, the served page it
	/// adopts, which loaded as a document.
	Open,
	/// A navigation to a url, ie a followed link.
	Navigate,
	/// A move through history, back or forward, to a page already shown.
	History,
	/// The current page again, ie a package edit's reload.
	Reload,
}

/// Triggered on a [`Navigator`] once a page it loaded is bound and its page
/// view recorded, for each load but an `about:` page.
#[derive(Debug, Clone, EntityEvent)]
pub struct PageLoaded {
	/// The navigator that loaded the page.
	#[event_target]
	pub navigator: Entity,
	/// The url of the page shown, where any redirect led.
	pub url: Url,
	/// Why it loaded.
	pub cause: LoadCause,
}

/// A browser-style navigation component that manages page history and fetches
/// pages through its [`NavigatorTransport`].
///
/// History works like a browser: navigating to a new URL truncates any
/// forward entries and appends the new URL.  [`Navigator::back`] and
/// [`Navigator::forward`] move through that stack without making new
/// requests unless the cursor actually moves.
///
/// An in-world navigator's entity reads through the router it browses, a
/// scope of it ([`ScopeOf`]) unless it is one already, so what applies to the pages it
/// shows, ie a theme, applies to the surface showing them wherever it is
/// spawned.
#[derive(Debug, Clone, Component)]
#[component(on_add = on_add)]
#[require(super::record_params_sync::SurfaceUrlWrites)]
pub struct Navigator {
	user_agent: SmolStr,
	/// Media types accepted by this navigator, in preference order.
	accepts: Vec<MediaType>,
	/// How requests travel: a network fetch, or in-world router dispatch.
	transport: NavigatorTransport,
	/// `true` while a request is in-flight.
	loading: bool,
	/// The newest page load this navigator began. Only the newest load may
	/// show its page: one the user navigated away from before it finished
	/// throws its page away, as a browser abandons a page you click past.
	newest_load: LoadId,
	home_url: Url,
	/// Whether a command line wrote the home url, so a request for it is held
	/// to what its route takes ([`TypedAddress`]).
	is_home_typed: bool,
	/// The path its in-world router's url space is served below.
	mount: Option<UrlMount>,
	/// The urls visited and which is displayed.
	history: History<Url>,
	/// The analytics session id: one session per surface (a terminal
	/// connection), stamped on every page view this navigator records.
	session: Uuid,
	/// The session's client country, resolved once when the surface opens and
	/// stamped on every page view this navigator records.
	country: Option<SmolStr>,
	/// How the person browsing reached this process, stamped on every
	/// in-world request.
	arrived_by: ArrivedBy,
	/// The current in-world page's land time and url, used to emit a page-view
	/// analytics event with its dwell duration when navigating away or on
	/// despawn. `None` until the first in-world page, and for network browsing.
	current_page: Option<(Instant, Url)>,
}

fn on_add(mut world: DeferredWorld, cx: HookContext) {
	if let NavigatorTransport::InWorld { router } = world
		.entity(cx.entity)
		.get::<Navigator>()
		.unwrap()
		.transport
		&& !world.entity(cx.entity).contains::<ScopeOf>()
	{
		world.commands().entity(cx.entity).insert(ScopeOf(router));
	}
	// the opening load begins here rather than in the task, so it is the
	// first load whatever order the tasks run in, and a navigation made before
	// its page lands is newer and wins
	let load = world
		.get_mut::<Navigator>(cx.entity)
		.unwrap()
		.begin_navigation(None);
	world
		.commands()
		.entity(cx.entity)
		.queue_async(async |entity| {
			let navigator = entity.id();
			let home_url = load.url.clone();
			// world handle kept before the load consumes `entity`, for the
			// error-page render below.
			let world = entity.world().clone();
			// a failed opening load (eg network down) renders a user-facing
			// error page in place of the missing page rather than crashing the
			// host or leaving it blank, while still logging the cause. A
			// session can close (despawning its co-located navigator) before
			// this task runs, eg a multi-tenant SSH client that connects and
			// immediately disconnects, which is a clean exit.
			if let Err(err) =
				Navigator::fetch_and_render(entity, load, LoadCause::Open).await
				&& world
					.with(move |world| world.get_entity(navigator).is_ok())
					.await
			{
				let error = HttpError::reason_of(&err);
				error!("Navigator failed to open {home_url}: {error}");
				world
					.with(move |world| match PageHost::of(world, navigator) {
						Some(host) => {
							let message =
								Navigator::told(world, navigator, err);
							set_error_page(world, host, message, error);
						}
						None => error!(
							"navigator {navigator} has no page host for the error page"
						),
					})
					.await;
			}
			Ok(())
		});
}

/// Show `page` on `navigator`'s surface if `load_id`, the load that built
/// it, is still the navigator's newest, answering whether it was shown.
/// Otherwise the user has navigated on since, and the page is thrown away
/// so it never covers the page they asked for last. A page loaded again keeps
/// what is being typed in it ([`CarriedText`]).
fn show_if_newest(
	world: &mut World,
	navigator: Entity,
	load_id: LoadId,
	cause: LoadCause,
	page: impl Into<SurfacePage>,
) -> bool {
	let page = page.into();
	match world
		.get::<Navigator>(navigator)
		.is_none_or(|nav| nav.newest_load == load_id)
	{
		true => {
			if cause == LoadCause::Reload
				&& let Some(outgoing) = PageHost::of(world, navigator)
					.and_then(|host| world.get::<SurfaceRefs>(host))
					.map(SurfaceRefs::page)
			{
				CarriedText::carry(world, outgoing, page.page);
			}
			bind_or_reclaim(world, navigator, page);
			true
		}
		false => {
			despawn_page_ephemerals(world, page.page, None);
			false
		}
	}
}

/// Bind `page` to `navigator`'s surface (its [`PageHost`], resolved
/// structurally), reclaiming the page if it has none.
fn bind_or_reclaim(
	world: &mut World,
	navigator: Entity,
	page: impl Into<SurfacePage>,
) {
	let page = page.into();
	match PageHost::of(world, navigator) {
		Some(host) => bind_surface_page(world, host, page),
		None => {
			// a *despawned* navigator is an ssh client that disconnected while
			// its page was building, not a misconfiguration; either way the
			// finished page has nowhere to paint, so reclaim it.
			if world.get_entity(navigator).is_ok() {
				error!("navigator {navigator} has no page host to render into");
			}
			despawn_page_ephemerals(world, page.page, None);
		}
	}
}

impl Default for Navigator {
	fn default() -> Self {
		let home = Url::coerce(DEFAULT_HOME);
		Self {
			user_agent: SmolStr::new_static("Mozilla/5.0 Beet/0.1"),
			home_url: home.clone(),
			is_home_typed: false,
			mount: None,
			accepts: vec![
				// prefer markdown — beet skips scripts/styles so less content
				// means faster rendering
				MediaType::Markdown,
				MediaType::Html,
				// MediaType::Markdown,
				// MediaType::other("*/*"),
			],
			transport: NavigatorTransport::Http,
			loading: false,
			newest_load: LoadId::default(),
			// home navigated to by on_add
			history: default(),
			session: uuid_ext::now_v7(),
			country: None,
			arrived_by: default(),
			current_page: None,
		}
	}
}

impl Navigator {
	/// A navigator opening at `home_url`.
	///
	/// The home is an address in a url space, so it is
	/// [rooted](Url::is_rooted) however it was spelled: only a link FROM a page
	/// is a relative reference, and those resolve against the current url (see
	/// [`navigate_to`](Self::navigate_to)).
	pub fn new(home_url: impl Into<Url>) -> Self {
		Self {
			home_url: home_url.into().with_rooted(true),
			..default()
		}
	}

	/// An in-world navigator: requests dispatch to the local `router` entity
	/// (no socket), for browsing the runtime's own routes. Starts at `home_url`.
	///
	/// Accepts terminal media types (no HTML), so a layout's content negotiation
	/// treats it as the non-web target: the document chrome seeds the dark scheme
	/// itself rather than relying on the web `color-scheme` script.
	pub fn in_world(router: Entity, home_url: impl Into<Url>) -> Self {
		Self {
			home_url: home_url.into().with_rooted(true),
			transport: NavigatorTransport::InWorld { router },
			accepts: vec![
				MediaType::AnsiTerm,
				MediaType::Text,
				MediaType::Markdown,
			],
			..default()
		}
	}

	/// The media types this navigator accepts, in preference order: the web
	/// surface negotiates html where the terminal's default asks for text.
	pub fn with_accepts(mut self, accepts: Vec<MediaType>) -> Self {
		self.accepts = accepts;
		self
	}

	/// Whether a command line wrote the home url, ie `ssh -t <host> /docs`, so a
	/// param or a route misspelt in it is refused where its url space is strict
	/// ([`RejectUnknownParams`]) rather than skipped. A page the user moves on
	/// to is a link's, never a command line's.
	pub fn with_typed_home(mut self, is_home_typed: bool) -> Self {
		self.is_home_typed = is_home_typed;
		self
	}

	/// The path the in-world router's url space is served below, which every
	/// url this navigator visits and shows carries and its router never sees,
	/// ie `/@beetmania.beet.org`.
	pub fn with_mount(mut self, mount: Option<UrlMount>) -> Self {
		self.mount = mount;
		self
	}

	/// The path its router's url space is served below, `None` for the root.
	pub fn mount(&self) -> Option<&UrlMount> { self.mount.as_ref() }

	/// The country of the client this navigator's surface serves, stamped on
	/// every page view it records, ie an ssh peer's.
	pub fn with_country(mut self, country: Option<SmolStr>) -> Self {
		self.country = country;
		self
	}

	/// How the person this navigator's surface serves reached this process,
	/// the arrival of every in-world request it makes, ie
	/// [`ArrivedBy::Server`] for an ssh peer, whose pages are asked for on
	/// their behalf.
	pub fn with_arrived_by(mut self, arrived_by: ArrivedBy) -> Self {
		self.arrived_by = arrived_by;
		self
	}

	/// The transport this navigator uses to reach pages.
	pub fn transport(&self) -> &NavigatorTransport { &self.transport }

	/// The URL currently being displayed (or loading).
	pub fn current_url(&self) -> &Url {
		// if history is empty (eg before on_add runs), fall back to home_url
		self.history.current().unwrap_or(&self.home_url)
	}

	pub fn is_loading(&self) -> bool { self.loading }

	/// Whether a page is behind the one displayed.
	pub fn can_go_back(&self) -> bool { self.history.can_go_back() }

	/// Whether a page is ahead of the one displayed.
	pub fn can_go_forward(&self) -> bool { self.history.can_go_forward() }

	/// Resolve `url` against the current page, handling relative paths.
	fn resolve(&self, url: Url) -> Url { self.current_url().join(url) }

	/// Begin loading `url`, making it the newest load so any still in flight
	/// will throw its page away.
	fn begin_load(&mut self, url: Url) -> PageLoad {
		self.loading = true;
		self.newest_load = LoadId(self.newest_load.0 + 1);
		PageLoad {
			id: self.newest_load,
			transport: self.transport.clone(),
			user_agent: self.user_agent.clone(),
			url,
			accepts: self.accepts.clone(),
		}
	}

	/// Push `url`, resolved against the current page, onto history and begin
	/// loading it, the home url where `None`.
	fn begin_navigation(&mut self, url: Option<Url>) -> PageLoad {
		let url = url.unwrap_or_else(|| self.home_url.clone());
		let resolved = self.resolve(url);
		self.history.push(resolved.clone());
		self.begin_load(resolved)
	}

	/// Begin loading the current history entry.
	fn begin_current(&mut self) -> PageLoad {
		let url = self.current_url().clone();
		self.begin_load(url)
	}

	/// Replace the current history entry with `url`, so a followed redirect
	/// records where it led rather than the url that redirected.
	fn replace_current(&mut self, url: Url) {
		if let Some(current) = self.history.current_mut() {
			*current = url;
		}
	}

	/// Replace the url the current page shows, its history entry with it,
	/// loading nothing: what a [`RecordParams`]'s edit writes.
	pub fn replace_url(&mut self, url: Url) { self.replace_current(url); }

	/// Navigate to `url`, pushing it onto the history stack.
	///
	/// ## Errors
	/// - No [`Navigator`] found on entity
	/// - Network request failed
	/// - No [`DocRenderers`] found
	pub async fn navigate_to(
		entity: AsyncEntity,
		url: impl Into<Url>,
	) -> Result {
		Self::navigate_with(entity, url, LoadCause::Navigate).await
	}

	/// Navigate to the url a surface's own history moved to, ie a tab's back
	/// button, pushed as [`Self::navigate_to`] does but loading as
	/// [`LoadCause::History`], a page already shown.
	pub async fn follow_history(
		entity: AsyncEntity,
		url: impl Into<Url>,
	) -> Result {
		Self::navigate_with(entity, url, LoadCause::History).await
	}

	/// Push `url` onto history and load it for `cause`.
	async fn navigate_with(
		entity: AsyncEntity,
		url: impl Into<Url>,
		cause: LoadCause,
	) -> Result {
		let url = url.into();
		let load = entity
			.get_mut(move |mut nav: Mut<Navigator>| {
				nav.begin_navigation(Some(url))
			})
			.await?;
		Self::fetch_and_render(entity, load, cause).await
	}

	/// Navigate one step back in history, if possible.
	pub async fn back(entity: AsyncEntity) -> Result {
		let load = entity
			.get_mut(|mut nav: Mut<Navigator>| {
				nav.history.back()?;
				Some(nav.begin_current())
			})
			.await?;
		if let Some(load) = load {
			Self::fetch_and_render(entity, load, LoadCause::History).await?;
		}
		Ok(())
	}

	/// Navigate one step forward in history, if possible.
	pub async fn forward(entity: AsyncEntity) -> Result {
		let load = entity
			.get_mut(|mut nav: Mut<Navigator>| {
				nav.history.forward()?;
				Some(nav.begin_current())
			})
			.await?;
		if let Some(load) = load {
			Self::fetch_and_render(entity, load, LoadCause::History).await?;
		}
		Ok(())
	}

	/// Every in-world navigator, a terminal's or a browser tab's, browsing the
	/// runtime's own routes with no socket between.
	pub fn all_in_world(world: &mut World) -> Vec<Entity> {
		world.with_state::<Query<(Entity, &Navigator)>, _>(|query| {
			query
				.iter()
				.filter(|(_, nav)| {
					matches!(
						nav.transport(),
						NavigatorTransport::InWorld { .. }
					)
				})
				.map(|(entity, _)| entity)
				.collect()
		})
	}

	/// Re-fetch and re-render the current page without touching history, ie the
	/// browser's refresh.
	///
	/// A package reloading drives this on every in-world navigator: re-running
	/// the current URL through [`build_live_page`] rebuilds the page from the
	/// package as it now stands and the page host repaints, so a terminal or a
	/// tab's runtime updates live (a page with no runtime reloads itself on the
	/// store change its [`ClientIoScript`](crate::prelude::ClientIoScript)
	/// hears instead).
	pub async fn reload(entity: AsyncEntity) -> Result {
		let load = entity
			.get_mut(|mut nav: Mut<Navigator>| nav.begin_current())
			.await?;
		Self::fetch_and_render(entity, load, LoadCause::Reload).await
	}

	/// [Reloads](Self::reload) every in-world navigator
	/// ([`all_in_world`](Self::all_in_world)).
	pub async fn reload_all(world: &AsyncWorld) -> Result {
		for navigator in world.with(Self::all_in_world).await {
			Self::reload(world.entity(navigator)).await?;
		}
		Ok(())
	}

	/// Shared fetch → render → clear-loading path used by all navigation
	/// methods, announcing the load with its `cause` ([`PageLoaded`]).
	///
	/// A load that stopped being the newest before its page was shown ends
	/// there, its page thrown away and nothing announced: the newer load owns
	/// the surface, the history entry and the `loading` flag.
	///
	/// The transport decides how the request travels (network vs in-world
	/// router dispatch); both end by binding a living page tree to the navigator's
	/// surface, which the page host paints. The static serialize-and-despawn path
	/// is untouched.
	async fn fetch_and_render(
		entity: AsyncEntity,
		load: PageLoad,
		cause: LoadCause,
	) -> Result {
		let PageLoad {
			id: load_id,
			transport,
			user_agent,
			url,
			accepts,
		} = load;
		let navigator = entity.id();
		// `about:` urls (eg the default `about:blank` home) are empty documents:
		// render nothing without touching the network or router.
		if url.scheme() == &Scheme::About {
			let bound = entity
				.world()
				.with(move |world| -> Result<bool> {
					let page = parse_page(
						world,
						MediaBytes::new(MediaType::Text, Vec::new()),
					)?;
					show_if_newest(world, navigator, load_id, cause, page).xok()
				})
				.await?;
			if !bound {
				return Ok(());
			}
			return entity
				.get_mut(|mut nav: Mut<Navigator>| nav.loading = false)
				.await;
		}

		// the url of the page shown, which a followed redirect moves
		let Some(shown) = (match transport {
			NavigatorTransport::Http => {
				// a real network fetch, then parse the bytes into a living tree and
				// bind it under one access, so nothing is orphaned if this task is
				// cancelled between the two
				let bytes =
					Self::http_fetch(user_agent, url.clone(), accepts).await?;
				entity
					.world()
					.with(move |world| -> Result<bool> {
						let page = parse_page(world, bytes)?;
						show_if_newest(world, navigator, load_id, cause, page)
							.xok()
					})
					.await?
					.then_some(url)
			}
			NavigatorTransport::InWorld { router } => {
				Self::follow_in_world(
					&entity, load_id, cause, router, user_agent, url, accepts,
				)
				.await?
			}
		}) else {
			return Ok(());
		};

		// record the page-view analytics: finalize the previous page's dwell and
		// open the new one. A no-op for network browsing and without an observer.
		record_page_view(&entity, &shown).await?;
		entity
			.get_mut(|mut nav: Mut<Navigator>| nav.loading = false)
			.await?;
		entity
			.trigger(move |navigator| PageLoaded {
				navigator,
				url: shown,
				cause,
			})
			.await
	}

	/// Dispatch `url` in-world to the local `router`, keeping the built tree
	/// and following redirects as a browser does, the history recording where
	/// they lead. Answers the url of the page shown, or `None` when the
	/// navigator began a newer load before this one finished.
	///
	/// Each request carries the navigator's host as its [`LiveSurface`], so
	/// the page knows at its build that a surface will hold it. The scheme
	/// its user wears is no part of the request: the page follows it as it
	/// changes ([`UserScheme`]).
	async fn follow_in_world(
		entity: &AsyncEntity,
		load_id: LoadId,
		cause: LoadCause,
		router: Entity,
		user_agent: SmolStr,
		url: Url,
		accepts: Vec<MediaType>,
	) -> Result<Option<Url>> {
		let navigator = entity.id();
		let host = entity
			.world()
			.with(move |world: &mut World| PageHost::of(world, navigator))
			.await;
		let (arrived_by, mount, typed) = entity
			.get(|nav: &Navigator| {
				(
					nav.arrived_by,
					nav.mount.clone(),
					nav.is_home_typed.then(|| nav.home_url.clone()),
				)
			})
			.await?;
		let mut redirects = RedirectChain::new(url);
		loop {
			let url = redirects.url().clone();
			let mut request = Request::get(&url)
				.with_header::<header::UserAgent>(user_agent.clone())
				.with_header::<header::Accept>(accepts.clone());
			request.request_parts_mut().set_arrived_by(arrived_by);
			if typed.as_ref() == Some(&url) {
				TypedAddress::insert(&mut request);
			}
			if let Some(mount) = &mount
				&& !mount.enter(request.request_parts_mut())
			{
				bevybail!(
					"{url} is outside the url space served below `{}`",
					mount.as_str()
				);
			}
			if let Some(host) = host {
				LiveSurface::insert(&mut request, host);
			}
			// a tab keeps the policy of the page it loaded, so one reaching
			// further than that is the browser's to load
			let path = request.path().clone();
			let is_shown_in_place = entity
				.world()
				.with(move |world: &mut World| -> Result<bool> {
					match world.entity(navigator).contains::<DomHost>() {
						true => LoadedPolicy::admits(
							world, navigator, router, &path,
						),
						false => true.xok(),
					}
				})
				.await?;
			if !is_shown_in_place {
				DomHost::load(&url)?;
				return Ok(None);
			}
			let location = match Self::build_and_bind(
				entity, load_id, cause, router, request,
			)
			.await?
			{
				Built::Bound => return Some(url).xok(),
				Built::Stale => return Ok(None),
				Built::Redirect(location) => location,
			};
			// the router redirects within its own url space
			let location = mount
				.as_ref()
				.and_then(|mount| mount.rebase(&location.to_string()))
				.map(Url::from)
				.unwrap_or(location);
			redirects.follow(location)?;
			let current = redirects.url().clone();
			// a stale load's redirect must not rewrite the newer load's history
			let stale = entity
				.get_mut(move |mut nav: Mut<Navigator>| {
					let stale = nav.newest_load != load_id;
					if !stale {
						nav.replace_current(current);
					}
					stale
				})
				.await?;
			if stale {
				return Ok(None);
			}
		}
	}

	/// Build the page in-world and bind it to this navigator's surface, as a
	/// world task, answering the `Location` to follow when the url redirects
	/// instead, or that the navigator began a newer load before this one's
	/// page was ready.
	///
	/// The build spawns entities across several awaits, and this navigator's
	/// own task is cancelled if it despawns mid-flight (an ssh client
	/// disconnecting), which would orphan them; the world task always reaches
	/// the bind, which reclaims the page when its host is gone.
	async fn build_and_bind(
		entity: &AsyncEntity,
		load_id: LoadId,
		cause: LoadCause,
		router: Entity,
		request: Request,
	) -> Result<Built> {
		let navigator = entity.id();
		let world = entity.world().clone();
		// a browser tab adopts the served page, whose islands are placeholders
		let islands =
			match entity.with(|entity| entity.contains::<DomHost>()).await? {
				true => IslandScope::Placeholders,
				false => IslandScope::Inline,
			};
		let (send, recv) = OnceValue::oneshot();
		world
			.run_async_local(move |world| async move {
				let bound = match build_live_page(
					&world.entity(router),
					request,
					islands,
				)
				.await
				{
					Ok(LiveNavigation::Page(page)) => world
						.with(move |world| {
							match show_if_newest(
								world, navigator, load_id, cause, page,
							) {
								true => Built::Bound,
								false => Built::Stale,
							}
						})
						.await
						.xok(),
					Ok(LiveNavigation::Redirect(location)) => {
						Built::Redirect(location).xok()
					}
					Err(err) => Err(err),
				};
				send.signal(bound);
			})
			.await;
		recv.wait().await
	}

	/// Fetch the page at `url` over the network, returning its bytes.
	///
	/// A pure data fetch with no UI side effect; a 404 renders its error body
	/// rather than bailing.
	async fn http_fetch(
		user_agent: SmolStr,
		url: Url,
		accepts: Vec<MediaType>,
	) -> Result<MediaBytes> {
		Request::get(&url)
			.with_header::<header::UserAgent>(user_agent)
			.with_header::<header::Accept>(accepts)
			.send()
			.await
			.unwrap_or_else(|err| {
				let mut err = err.to_string();
				if err.is_empty() {
					err = "unknown error".to_string();
				}
				Response::from_status_body(
					StatusCode::BAD_REQUEST,
					err,
					MediaType::Text,
				)
			})
			.into_media_bytes()
			.await
	}

	/// What the person at `surface` is told of `err`, which the caller logs
	/// whole. One at this machine is told all of it. One who came through a
	/// server, ie over ssh, is told what an http client would be
	/// ([`HttpError`]), since it may hold a path on the server's disk.
	pub(crate) fn told(
		world: &World,
		surface: Entity,
		err: BevyError,
	) -> String {
		let is_visitor = world
			.get::<Self>(surface)
			.is_none_or(|nav| nav.arrived_by == ArrivedBy::Server);
		if !is_visitor {
			return HttpError::reason_of(&err);
		}
		let error = HttpError::from_opaque(err);
		// whoever asks for its words logs it
		error.report.as_ref().and_then(FailureReport::claim);
		match error.message.is_empty() {
			true => error.to_string(),
			false => BevyhowError::unlocated(&error.message),
		}
	}

	/// This navigator's analytics session id (one session per surface).
	pub(crate) fn analytics_session(&self) -> Uuid { self.session }

	/// This navigator's client country, stamped on its page views.
	pub(crate) fn analytics_country(&self) -> Option<SmolStr> {
		self.country.clone()
	}

	/// Take the currently-tracked in-world page (its land time and url), leaving
	/// none. Used by the page-view recorder when navigating away.
	pub(crate) fn take_current_page(&mut self) -> Option<(Instant, Url)> {
		self.current_page.take()
	}

	/// Set the currently-tracked in-world page.
	pub(crate) fn set_current_page(&mut self, page: Option<(Instant, Url)>) {
		self.current_page = page;
	}

	/// The currently-tracked in-world page, for finalizing its dwell on despawn.
	pub(crate) fn current_page(&self) -> Option<&(Instant, Url)> {
		self.current_page.as_ref()
	}
}

/// The route a freshly-opened TUI surface navigates to, recorded on the router by
/// a starting TUI server.
///
/// The one opening-route mechanism both TUI servers read: the local [`TuiServer`]
/// (one stdio surface) and the multi-tenant SSH server (one surface per
/// connection) each store this on their router from the boot request, then read
/// it back when they spawn a surface's navigator. The SSH boot is two-phase (the
/// boot fans out once, but connections are set up later by an observer that cannot
/// see it), so the route must live on the router rather than be re-derived per
/// connection.
#[derive(Debug, Clone, Component)]
pub struct OpeningRoute(pub Url);

impl OpeningRoute {
	/// An opening route at `path`, ie `docs/form` or `/docs/form`: a page in the
	/// server's url space, so it is rooted however it was spelled.
	pub fn new(path: impl AsRef<str>) -> Self {
		Self(Url::coerce(path).with_rooted(true))
	}

	/// The opening route for the terminal server on `entity`, from its start
	/// request's `parts`.
	pub async fn resolve(
		entity: &AsyncEntity,
		parts: &RequestParts,
	) -> Result<Self> {
		// a server with its own `PathPattern` is mounted under a command route;
		// a despawned server is an error, not an unmounted one.
		let mounted = entity
			.with(|entity| entity.contains::<PathPattern>())
			.await?;
		Self::from_parts(parts, mounted)
	}

	/// The opening route from the start request, relative to the server's own url
	/// space.
	///
	/// An explicit `--path` wins (eg `beet --entry=<dir> serve --server=tui
	/// --path=docs/form`). Otherwise a mounted server opens at its home: a server
	/// under a command route (`<Route path="serve" {TuiServer}>`) is *addressed*
	/// by that path, which is no route in the url space its `Router` child
	/// serves, and dispatch requires an exact pattern match, so the boot path
	/// never carries anything past the mount. An unmounted server roots its own
	/// url space, the one place address and page coincide, so a compiled
	/// binary's own args open the page they name (`beet --entry=chat.bsx
	/// docs/form`).
	///
	/// The start request's params, but for the server's own knobs, open with
	/// the page, ie a card deck's `--slide=3`, so a page param given at launch
	/// reaches the first page as it would a later request.
	pub fn from_parts(parts: &RequestParts, mounted: bool) -> Result<Self> {
		let mut opening = match ServerParams::from_parts(parts)?.path {
			Some(path) => Self::new(path),
			None if mounted => Self(Url::ROOT),
			None => Self(Url::ROOT.with_path(parts.path().clone())),
		};
		let knobs = ParamsDeclaration::new::<
			Self,
			(
				BootParams,
				ServerParams,
				ColorSchemeParams,
				SessionThemeParams,
			),
		>();
		// every other occurrence in order, bare keys and all
		let mut params = parts.params().clone();
		params.retain(|entry| {
			let root = entry.key.split('.').next().unwrap_or_default();
			!knobs.fields().any(|field| field.matches(root))
		});
		opening.0.params_mut().extend(params);
		opening.xok()
	}
}

/// Identifies one page load a [`Navigator`] began. Ids count up, so the
/// newest load holds the largest.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct LoadId(u64);

/// One page load a [`Navigator`] began ([`Navigator::begin_load`]): what it
/// fetches and how, and its id, so it shows its page only while the newest.
struct PageLoad {
	id: LoadId,
	transport: NavigatorTransport,
	user_agent: SmolStr,
	url: Url,
	accepts: Vec<MediaType>,
}

/// Where one in-world build of a load ended.
enum Built {
	/// The page was shown on the surface.
	Bound,
	/// The navigator began a newer load before this one's page was ready,
	/// so the page was thrown away.
	Stale,
	/// The url redirects to this `Location`.
	Redirect(Url),
}

#[cfg(test)]
pub(crate) mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_ui::prelude::DoubleBuffer;

	/// A default navigator uses the [`NavigatorTransport::Http`] transport.
	#[beet_core::test]
	fn defaults_to_http_transport() {
		matches!(Navigator::default().transport(), NavigatorTransport::Http)
			.xpect_true();
	}

	/// A mounted terminal server is *addressed* by its command path, which is no
	/// route in the url space its router serves, so it opens at that space's
	/// home; an unmounted server roots its own url space, so its args name the
	/// page.
	///
	/// Regression: `beet --entry=site serve --server=tui` and every deployed ssh session
	/// (`app --package=.. --server=ssh serve`) opened on a "no route matched
	/// /serve" error page, because the whole request path became the opening
	/// route.
	#[beet_core::test]
	fn a_mounted_server_opens_at_home() {
		use beet_net::prelude::*;

		let opening = |path: &str, mounted: bool| {
			OpeningRoute::from_parts(&RequestParts::get(path), mounted)
				.unwrap()
				.0
				.path_string()
		};
		// the command path that addressed the server is no page in its space
		opening("/serve", true).xpect_eq("/");
		// a compiled binary's own args open the page they name
		opening("/docs/form", false).xpect_eq("/docs/form");
	}

	/// An explicit `--path` is the opening route mounted or not, so
	/// `beet --entry=site serve --server=tui --path=docs/form` lands there.
	#[beet_core::test]
	fn opening_route_prefers_the_path_param() {
		use beet_net::prelude::*;

		let mut parts = RequestParts::get("/serve");
		parts.insert_param("path", "docs/form");
		OpeningRoute::from_parts(&parts, true)
			.unwrap()
			.0
			.path_string()
			.xpect_eq("/docs/form");
	}

	/// A page param given at launch opens with the page, the server's own
	/// knobs left behind, so `--server=tui --slide=3` opens `/?slide=3`.
	#[beet_core::test]
	fn opening_route_keeps_page_params() {
		use beet_net::prelude::*;

		let mut parts = RequestParts::get("/");
		parts.insert_param("server", "tui");
		parts.insert_param("color-scheme", "dark");
		parts.insert_param("slide", "3");
		OpeningRoute::from_parts(&parts, false)
			.unwrap()
			.0
			.to_string()
			.xpect_eq("/?slide=3");
		// a bare page param stays bare, every param in order
		let parts =
			RequestParts::get("/?zoom&server=tui&slide=3").with_flag("raw");
		OpeningRoute::from_parts(&parts, false)
			.unwrap()
			.0
			.to_string()
			.xpect_eq("/?zoom&slide=3&raw");
	}

	/// An in-world navigation records a terminal page view for the page it leaves,
	/// carrying the session, path and a dwell duration; despawning the navigator
	/// (a session closing) finalizes the current page's view.
	#[beet_core::test]
	async fn records_terminal_page_views() {
		use beet_net::prelude::*;
		use std::sync::Arc;
		use std::sync::Mutex;

		let (mut app, host) = navigator_app("alpha");
		let events = Arc::new(Mutex::new(Vec::<AnalyticsEvent>::new()));
		let captor = events.clone();
		app.world_mut().add_observer(move |ev: On<AnalyticsEvent>| {
			captor.lock().unwrap().push(ev.event().clone());
		});

		// the home page renders; still on the first page, so nothing recorded yet.
		drive_until(&mut app, host, "Alpha page").await;
		events.lock().unwrap().is_empty().xpect_true();

		// navigating to beta emits the page view for the alpha page it leaves.
		let url = Url::coerce("beta");
		app.world_mut()
			.entity_mut(host)
			.run_async_local(move |entity| Navigator::navigate_to(entity, url));
		drive_until(&mut app, host, "Beta page").await;

		let leaving = events.lock().unwrap().clone();
		leaving.len().xpect_eq(1);
		leaving[0].event_kind.xpect_eq(AnalyticsEventKind::PageView);
		leaving[0].client_kind.xpect_eq(ClientKind::Terminal);
		leaving[0].path.as_str().xpect_eq("/alpha");
		leaving[0].session.is_some().xpect_true();

		// closing the session (despawning the surface) finalizes the beta view.
		app.world_mut().entity_mut(host).despawn();
		app.update();
		let all = events.lock().unwrap().clone();
		all.len().xpect_eq(2);
		all[1].path.as_str().xpect_eq("/beta");
	}

	/// An in-world navigation to a renamed page's old url lands on the page it
	/// redirects to, the history recording the destination in its place, as a
	/// browser's does.
	///
	/// Regression: a session opened at a `<Redirect/>` route's url
	/// (`ssh -t <host> /blog/post-6`) showed `No Action<Request, PageRequest>`.
	#[beet_core::test]
	async fn follows_a_redirect_into_history() {
		let (mut app, host) = navigator_app("beta");
		drive_until(&mut app, host, "Beta page").await;

		let url = Url::coerce("old-alpha");
		app.world_mut()
			.entity_mut(host)
			.run_async_local(move |entity| Navigator::navigate_to(entity, url));
		drive_until(&mut app, host, "Alpha page").await;
		let navigator = app.world().get::<Navigator>(host).unwrap();
		navigator.current_url().path_string().xpect_eq("/alpha");

		// back leaves the destination for the page before it, not the redirect
		app.world_mut()
			.entity_mut(host)
			.run_async_local(Navigator::back);
		drive_until(&mut app, host, "Beta page").await;
		app.world()
			.get::<Navigator>(host)
			.unwrap()
			.can_go_back()
			.xpect_false();
	}

	/// A session opened at a url the router serves nothing at shows the site's
	/// not-found page, as an http request for it does.
	///
	/// Regression: it showed the raw `no route matched /nowhere` error.
	#[beet_core::test]
	async fn opens_an_unknown_url_on_not_found() {
		let (mut app, host) = navigator_app("nowhere");
		drive_until(&mut app, host, "/nowhere not found.").await;
	}

	/// The opening load begins as the navigator is inserted rather than in
	/// its task, so a navigation made before that task runs is the newer
	/// load and wins.
	///
	/// Regression: under `bevy_multithreaded` a navigation could begin its
	/// load before the opening one, which then painted over it.
	#[beet_core::test]
	fn begins_its_opening_load_as_it_is_inserted() {
		let (app, host) = navigator_app("alpha");
		let navigator = app.world().get::<Navigator>(host).unwrap();
		navigator.is_loading().xpect_true();
		navigator.current_url().path_string().xpect_eq("/alpha");
	}

	/// A page that finishes loading after the user navigated on is thrown
	/// away: the page navigated to last stays on screen.
	///
	/// Regression: the site's terminal suite navigated while its opening page
	/// was still building, and the opening page then painted over the one
	/// navigated to, the url still reading the page that never showed.
	#[beet_core::test]
	async fn a_stale_load_never_paints() {
		use bevy::math::UVec2;

		let (mut app, _) = routed_app();
		let (open, gate) = OnceValue::<()>::oneshot();
		let gate = Store::new(Some(gate));
		let router = app
			.world_mut()
			.spawn((Router, children![
				render_action::async_route(
					"slow",
					move |_cx: ActionContext<Request>| async move {
						if let Some(gate) = gate.take() {
							gate.wait().await;
						}
						rsx! { <p>"Slow page"</p> }
					}
				),
				render_action::fixed_func_route("fast", || rsx! {
					<p>"Fast page"</p>
				}),
			]))
			.flush();
		let host = app
			.world_mut()
			.spawn((
				PageHost::bundle(DoubleBuffer::new(UVec2::new(80, 12))),
				Navigator::in_world(router, "slow"),
			))
			.id();
		app.update();
		NavStep::To("fast").run(&mut app, host);
		drive_until(&mut app, host, "Fast page").await;
		open.signal(());
		for _ in 0..20 {
			app.update();
			AsyncRunner::tick(app.world()).await;
		}
		frame(&app, host)
			.xpect_contains("Fast page")
			.xnot()
			.xpect_contains("Slow page");
		let navigator = app.world().get::<Navigator>(host).unwrap();
		navigator.current_url().path_string().xpect_eq("/fast");
		navigator.is_loading().xpect_false();
	}

	/// Each load says why it loaded: the first page opens, a navigation
	/// navigates, back, forward and a tab's own history move through it, and
	/// a reload reloads.
	#[beet_core::test]
	async fn announces_why_each_page_loaded() {
		let (mut app, host) = navigator_app("alpha");
		let causes = Store::new_vec();
		let captor = causes.clone();
		app.world_mut().add_observer(move |ev: On<PageLoaded>| {
			captor.push(ev.cause);
		});
		let mut expect = Vec::new();
		for (cause, step) in [
			(LoadCause::Open, None),
			(LoadCause::Navigate, Some(NavStep::To("beta"))),
			(LoadCause::History, Some(NavStep::Back)),
			(LoadCause::History, Some(NavStep::Forward)),
			(LoadCause::Reload, Some(NavStep::Reload)),
			(LoadCause::History, Some(NavStep::History("alpha"))),
		] {
			if let Some(step) = step {
				step.run(&mut app, host);
			}
			expect.push(cause);
			drive_while_loads(&mut app, &causes, expect.len()).await;
			causes.get().xpect_eq(expect.clone());
		}
	}

	/// A tab announces a page load for a navigation its navigator commits
	/// alone: its first page is the served document, and a move through
	/// history or a reload shows a page already counted.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn a_tab_marks_only_a_navigation_a_page_load() {
		let (mut app, router) = routed_app();
		let tab = app
			.world_mut()
			.spawn((DomHost::bundle(), Navigator::in_world(router, "alpha")))
			.id();
		let loads = Store::new_vec();
		let captor = loads.clone();
		app.world_mut().add_observer(move |ev: On<PageLoaded>| {
			captor.push(ev.cause);
		});
		let mut count = 0;
		for (step, marked) in [
			(None, false),
			(Some(NavStep::To("beta")), true),
			(Some(NavStep::Back), false),
			(Some(NavStep::Reload), false),
			(Some(NavStep::History("beta")), false),
			(Some(NavStep::To("alpha")), true),
		] {
			if let Some(step) = step {
				step.run(&mut app, tab);
			}
			count += 1;
			drive_while_loads(&mut app, &loads, count).await;
			app.world_mut()
				.entity_mut(tab)
				.take::<PageLoadPending>()
				.is_some()
				.xpect_eq(marked);
		}
	}

	/// One move a test makes a navigator take.
	enum NavStep {
		To(&'static str),
		Back,
		Forward,
		Reload,
		History(&'static str),
	}

	impl NavStep {
		fn run(self, app: &mut App, host: Entity) {
			let mut entity = app.world_mut().entity_mut(host);
			match self {
				Self::To(path) => entity.run_async_local(move |entity| {
					Navigator::navigate_to(entity, Url::coerce(path))
				}),
				Self::Back => entity.run_async_local(Navigator::back),
				Self::Forward => entity.run_async_local(Navigator::forward),
				Self::Reload => entity.run_async_local(Navigator::reload),
				Self::History(path) => entity.run_async_local(move |entity| {
					Navigator::follow_history(entity, Url::coerce(path))
				}),
			};
		}
	}

	/// Update `app` until `loads` holds `count` announced loads.
	async fn drive_while_loads<T: 'static + Send + Sync + Clone>(
		app: &mut App,
		loads: &Store<Vec<T>>,
		count: usize,
	) {
		for _ in 0..400 {
			if loads.get().len() >= count {
				return;
			}
			app.update();
			AsyncRunner::tick(app.world()).await;
		}
		panic!("only {} of {count} loads announced", loads.get().len());
	}

	/// An `App` over a router serving `alpha` and `beta` pages and an
	/// `old-alpha` redirect to `alpha`, answering the `App` and the router.
	fn routed_app() -> (App, Entity) {
		use beet_ui::prelude::*;

		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			RouterPlugin,
			RealtimeParsePlugin,
			PageHostPlugin,
			NavigatorPlugin,
		));
		let router = app
			.world_mut()
			.spawn((Router, children![
				render_action::fixed_func_route("alpha", || rsx! {
					<p>"Alpha page"</p>
				}),
				render_action::fixed_func_route("beta", || rsx! {
					<p>"Beta page"</p>
				}),
			]))
			.flush();
		app.world_mut()
			.spawn_template(Snippet::from_bundle((ChildOf(router), rsx! {
				<Redirect path="old-alpha" redirect="alpha"/>
			})))
			.unwrap();
		app.world_mut().flush();
		(app, router)
	}

	/// An `App` whose in-world navigator opens at `home` over [`routed_app`]'s
	/// router, answering the `App` and the navigator's surface.
	fn navigator_app(home: &str) -> (App, Entity) {
		use bevy::math::UVec2;

		let (mut app, router) = routed_app();
		let host = app
			.world_mut()
			.spawn((
				PageHost::bundle(DoubleBuffer::new(UVec2::new(80, 12))),
				Navigator::in_world(router, home),
			))
			.id();
		(app, host)
	}

	/// Update `app` until the frame `host` paints contains `needle`, yielding
	/// between updates so async work (the navigation task, the bridge)
	/// progresses at top-level tick depth rather than starving inside the
	/// test's own poll under a loaded suite.
	pub(crate) async fn drive_until(app: &mut App, host: Entity, needle: &str) {
		let mut last = String::new();
		for _ in 0..200 {
			app.update();
			AsyncRunner::tick(app.world()).await;
			last = frame(app, host);
			if last.contains(needle) {
				return;
			}
		}
		panic!("frame never contained '{needle}', last:\n{last}");
	}

	/// The frame `host` paints, a heading's fullwidth glyphs folded back to
	/// ascii.
	fn frame(app: &App, host: Entity) -> String {
		use beet_ui::prelude::*;

		app.world()
			.get::<DoubleBuffer>(host)
			.map(|buffer| {
				FontScale::from_fullwidth(
					&buffer.current_buffer().render_plain(),
				)
			})
			.unwrap_or_default()
	}
}
