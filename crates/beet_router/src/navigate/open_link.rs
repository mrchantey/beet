//! Link behavior: internal links navigate in-world, external links open per
//! [`OnOpenLink`].
//!
//! A clicked `<a>`'s href is classified internal (a relative/same-origin path)
//! vs external (an absolute URL to another origin, see [`Url::is_external`]).
//! An internal link navigates the in-world [`Navigator`] of its surface, unless
//! something nearer follows it. External links follow [`OnOpenLink`]: `External`
//! (default) hands the link off outside the runtime, `Internal` points the
//! `Navigator` at the external URL (the in-terminal mini-browser).
//!
//! A link in an element showing a page of its own ([`FollowsLinks`]), ie a
//! pane's, is relative to that page, and an internal one is that element's to
//! follow ([`FollowLink`]), its surface staying where it is. One with a `target`
//! names where it opens, so is the surface's.
//!
//! One that is a script ([`html_ext::is_script`]) is followed nowhere.
//!
//! How an external hand-off happens depends on the surface's terminal, not a
//! config flag: a remote (SSH) surface (a
//! [`ChannelTerminal`](beet_ui::prelude::ChannelTerminal)) can't reach the user's
//! browser, so the URL is copied to the *client's* clipboard via
//! [`CopyToClipboard`](beet_ui::prelude::CopyToClipboard) (which works over SSH);
//! a local surface launches the system browser through the [`OpenExternalLink`]
//! event, which a test (or embedder) can intercept without spawning a process.

use crate::prelude::*;
use beet_core::prelude::*;
// only the native loopback rewrite below reads beet_net (`CanonicalPort`)
#[cfg(not(target_arch = "wasm32"))]
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// How the runtime opens an external link (an absolute URL to another origin).
///
/// A config component on the live host or the [`Navigator`]; the host-level
/// default applies to every external link. (A per-`<a>` override is a future
/// option: an [`OnOpenLink`] on the link element would win over the host
/// default.)
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect, Component)]
#[reflect(Component)]
pub enum OnOpenLink {
	/// Open the link in a live (system) browser, the default.
	#[default]
	External,
	/// Open the link in this runtime (the in-terminal mini-browser): point the
	/// [`Navigator`] at the external URL.
	Internal,
}

/// Request to open `url` in the system browser, fired when an external link is
/// followed under [`OnOpenLink::External`] on a *local* surface.
///
/// The default handler [`open_external_link`] launches the system browser via the
/// `webbrowser` crate (native) or opens a new tab via `window.open` (wasm); a test
/// or embedder can observe this instead to intercept the open without spawning a
/// process. Not fired on a remote (SSH) surface, which copies the URL to the
/// client clipboard via [`CopyToClipboard`](beet_ui::prelude::CopyToClipboard)
/// instead.
#[derive(Debug, Clone, Message)]
pub struct OpenExternalLink {
	/// The absolute URL to open.
	pub url: Url,
}

/// Registers the link-open observers: the `<a>` click classifier and the default
/// system-browser opener.
#[derive(Default)]
pub struct OpenLinkPlugin;

impl Plugin for OpenLinkPlugin {
	fn build(&self, app: &mut App) {
		app.add_message::<OpenExternalLink>()
			.register_type::<OnOpenLink>()
			.add_systems(Update, open_external_link)
			.add_observer(on_link_click);
	}
}

/// Observer: classify a clicked `<a>` and route it.
///
/// An internal link is followed by the nearest [`FollowsLinks`] around it, else
/// by its surface's [`Navigator`]; external links follow the host's
/// [`OnOpenLink`] (`Internal`: navigate the `Navigator` at the external URL;
/// `External`, the default: hand off outside the runtime). The hand-off is chosen by
/// the surface's terminal: a remote (SSH) surface (a
/// [`ChannelTerminal`](beet_ui::prelude::ChannelTerminal)) can't reach the user's
/// browser, so the URL is copied to the *client's* clipboard via
/// [`CopyToClipboard`](beet_ui::prelude::CopyToClipboard); a local surface opens
/// the system browser via [`OpenExternalLink`].
///
/// The navigator is resolved from the clicked link's own surface (the
/// [`SurfaceRef`] ancestor, on which the [`Navigator`] is co-located), so a
/// click acts only on that session when many surfaces coexist. A browser
/// surface ([`DomHost`]) owns its links but for an internal one its DOM
/// listener took from the browser, activated under [`InWorldLink`]: that one
/// navigates in world with no page load, and every other link is the
/// browser's.
fn on_link_click(
	ev: On<PointerUp>,
	mut commands: Commands,
	elements: ElementQuery,
	surfaces: SurfaceQuery,
	links: LinkQuery,
	navigators: Query<Option<&OnOpenLink>, With<Navigator>>,
	dom_hosts: Query<(), With<DomHost>>,
	in_world: Query<(), With<InWorldLink>>,
	// an `<img>`/`<iframe>` collapsed to its alt/title link carries a `Hyperlink`
	// (its src/alt-src), so the fallback follows its link exactly like an anchor.
	hyperlinks: Query<&Hyperlink>,
	// an `<img>` drawn as its picture, a terminal's or a pixel surface's, is no
	// link; only the alt-text fallback (neither loaded) acts as an anchor.
	pictures: Query<(), Or<(With<KittyImage>, With<PixelFrame>)>>,
	mut open: MessageWriter<OpenExternalLink>,
	// a remote surface routes external links to the client clipboard instead of a
	// server-side browser; both only exist under the terminal renderer.
	#[cfg(feature = "tui")] remote: Query<(), With<ChannelTerminal>>,
	#[cfg(feature = "tui")] mut copy: MessageWriter<CopyToClipboard>,
) -> Result {
	let link_entity = ev.event().target;
	if pictures.contains(link_entity) {
		return Ok(());
	}
	// an `<a>`'s href (LinkView), or an `<img>`/`<iframe>`'s collapsed hyperlink;
	// any other target carries neither and is ignored.
	let Some(href) = elements
		.get_as::<LinkView>(link_entity)
		.map(|link| link.href.to_string())
		.ok()
		.or_else(|| {
			hyperlinks
				.get(link_entity)
				.ok()
				.map(|link| link.0.to_string())
		})
	else {
		return Ok(());
	};
	if html_ext::is_script(&href) {
		warn!("a link that would run a script is not followed");
		return Ok(());
	}
	let url = Url::coerce(&href);
	// the navigator is co-located on the link's surface; resolve it from the link
	// rather than assuming a single global navigator, so each session acts
	// independently.
	let Some(navigator) = surfaces.surface_of(link_entity) else {
		return Ok(());
	};
	if dom_hosts.contains(navigator) && !in_world.contains(ev.event().pointer) {
		return Ok(());
	}
	let Ok(on_open) = navigators.get(navigator) else {
		return Ok(());
	};
	let on_open = on_open.copied().unwrap_or_default();
	let follower = links.follower_of(link_entity);
	let url = match follower {
		Some((_, page)) => page.join(url),
		None => url,
	};

	// a link to a static file (a path with a file extension, eg an image's src)
	// is not an in-world route: hand it off like an external link rather than
	// navigating the router to a path that has no page.
	let is_file = url.file_extension().is_some();
	let opens_elsewhere = elements.get(link_entity).is_ok_and(|element| {
		!matches!(element.attribute_string("target").as_str(), "" | "_self")
	});
	if let Some((follower, _)) = follower
		&& !is_file
		&& !opens_elsewhere
		&& !url.is_external()
	{
		commands.trigger(FollowLink {
			entity: follower,
			url,
		});
		return Ok(());
	}
	// internal, or another site's page rendered in-world, both navigate the
	// Navigator; a static file is never navigated in-world.
	let is_page = !url.is_external()
		|| on_open == OnOpenLink::Internal && url.authority().is_some();
	if !is_file && is_page {
		commands
			.entity(navigator)
			.queue_async(move |entity| async move {
				// a session can close (despawning its co-located navigator) between the
				// click and this task, eg a multi-tenant SSH client that disconnects
				// mid-navigation. A despawned navigator is a clean no-op; a genuine load
				// failure is logged rather than escalated to the command error handler,
				// as the boot navigation in `Navigator::on_add` also does.
				if !entity.is_alive().await {
					return;
				}
				if let Err(err) = Navigator::navigate_to(entity, url).await {
					error!("navigation failed: {err}");
				}
			});
		return Ok(());
	}

	// hand off outside the runtime (an external link, or a static file). An
	// authority-less file link (`/assets/x.jpg`) is rewritten to the running
	// server's loopback origin so the opened/copied URL is absolute and fetchable;
	// an already-absolute URL is left untouched. (On wasm a relative URL resolves
	// against the document origin in the browser, so no rewrite is needed.)
	#[cfg(not(target_arch = "wasm32"))]
	let url = if is_file && !url.is_external() {
		match CanonicalPort::get() {
			Ok(port) => url
				.with_scheme(Scheme::Http)
				.with_authority(format!("127.0.0.1:{port}")),
			Err(err) => {
				warn!("no loopback origin for {}: {err}", url.path_string());
				url
			}
		}
	} else {
		url
	};

	// external + OnOpenLink::External: hand off outside the runtime.
	#[cfg(feature = "tui")]
	if remote.contains(navigator) {
		// remote (SSH): copy to the client's clipboard (a server-side browser
		// would open on the wrong machine).
		copy.write(CopyToClipboard {
			surface: navigator,
			content: url.to_string().into(),
		});
		return Ok(());
	}
	// local: open in the system browser, through the interceptable event so the
	// open is authoritative (not OSC-8 delegated).
	open.write(OpenExternalLink { url });
	Ok(())
}

/// System: open each [`OpenExternalLink`] in the system browser (native) or a
/// new browser tab (wasm).
///
/// The default external-open behavior. A test that wants to assert intent
/// without launching a browser observes [`OpenExternalLink`] instead (this
/// system still runs but `webbrowser::open` failing in a headless CI is ignored).
fn open_external_link(mut events: MessageReader<OpenExternalLink>) {
	for ev in events.read() {
		let url = ev.url.to_string();
		// native: a failed launch (eg headless CI) is non-fatal; the intent was
		// recorded. `webbrowser` is native-only.
		#[cfg(not(target_arch = "wasm32"))]
		let _ = webbrowser::open(&url);
		// wasm: the browser opens the link in a new tab. A failure (no window, or a
		// popup blocker) is surfaced as an error rather than dropped silently.
		#[cfg(target_arch = "wasm32")]
		if let Err(err) = open_in_new_tab(&url) {
			error!("{err}");
		}
	}
}

/// Open `url` in a new browser tab via `window.open(url, "_blank")`.
///
/// Errors when there is no window, the call throws, or the browser returns no
/// window handle (a popup blocker), so the caller can report the failure.
#[cfg(target_arch = "wasm32")]
fn open_in_new_tab(url: &str) -> Result {
	use beet_core::exports::web_sys;
	let window = web_sys::window().ok_or_else(|| {
		bevyhow!("no browser window available to open `{url}`")
	})?;
	window
		.open_with_url_and_target(url, "_blank")
		.map_err(|err| bevyhow!("browser refused to open `{url}`: {err:?}"))?
		.ok_or_else(|| {
			bevyhow!(
				"browser blocked opening `{url}` in a new tab (popup blocker?)"
			)
		})?;
	Ok(())
}

#[cfg(test)]
mod test {
	use super::*;

	/// Records every [`OpenExternalLink`] (a local browser-open intent), the test
	/// seam over the system-browser launch.
	#[derive(Resource, Default)]
	struct ExternalOpens(Vec<Url>);

	/// Records every [`CopyToClipboard`] (a remote clipboard-copy intent), the test
	/// seam over the OSC-52 write.
	#[cfg(feature = "tui")]
	#[derive(Resource, Default)]
	struct ClipboardCopies(Vec<SmolStr>);

	/// An `App` with the link plumbing and the document/template substrate, plus
	/// systems recording the two external-link intents (the test seams over the
	/// browser launch and the OSC-52 write).
	fn link_app() -> App {
		let mut app = App::new();
		// AsyncPlugin: the Navigator's on_add queues a home navigation through
		// queue_async, and the internal-nav branch queues navigate_to.
		app.add_plugins((
			MinimalPlugins,
			AsyncPlugin,
			TemplatePlugin,
			RecordPlugin,
			CharcellPlugin,
			OpenLinkPlugin,
		));
		app.init_resource::<ExternalOpens>();
		app.add_systems(
			Update,
			|mut events: MessageReader<OpenExternalLink>,
			 mut opens: ResMut<ExternalOpens>| {
				for ev in events.read() {
					opens.0.push(ev.url.clone());
				}
			},
		);
		#[cfg(feature = "tui")]
		{
			app.init_resource::<ClipboardCopies>();
			app.add_systems(
				Update,
				|mut events: MessageReader<CopyToClipboard>,
				 mut copies: ResMut<ClipboardCopies>| {
					for ev in events.read() {
						copies.0.push(ev.content.clone());
					}
				},
			);
		}
		app
	}

	/// Spawn a Navigator (with an optional [`OnOpenLink`]) co-located on a surface,
	/// plus an `<a href>` page tree bound to that surface via [`SurfaceRef`],
	/// returning the `<a>` element entity. A `remote` surface also carries a
	/// [`ChannelTerminal`](beet_ui::prelude::ChannelTerminal), the SSH marker the
	/// handler keys off. Mirrors the real runtime: the click handler resolves the
	/// navigator from the link's surface.
	// `remote` only routes under the terminal renderer, so a non-tui build never
	// reads it.
	#[cfg_attr(not(feature = "tui"), allow(unused_variables))]
	fn spawn_link(
		app: &mut App,
		on_open: Option<OnOpenLink>,
		remote: bool,
		href: &str,
	) -> Entity {
		let mut nav = app.world_mut().spawn(Navigator::default());
		if let Some(on_open) = on_open {
			nav.insert(on_open);
		}
		// a remote (SSH) surface is marked by a ChannelTerminal; only the terminal
		// renderer defines it, so the marker (and remote routing) is tui-only.
		#[cfg(feature = "tui")]
		if remote {
			nav.insert(ChannelTerminal::new(TerminalConfig::default()).0);
		}
		let navigator = nav.id();
		// build the <a> through the template substrate so it is a real Element with
		// the href attribute LinkView reads; bind its tree to the navigator's surface.
		let root = app
			.world_mut()
			.spawn_template(rsx! { <a href=href.to_string()>"link"</a> })
			.unwrap()
			.id();
		app.world_mut()
			.entity_mut(root)
			.insert(SurfaceRef(navigator));
		app.update();
		// the <a> is the descendant Element whose tag is "a".
		app.world_mut()
			.query::<(Entity, &Element)>()
			.iter(app.world())
			.find(|(_, element)| element.tag() == "a")
			.map(|(entity, _)| entity)
			.unwrap_or(root)
	}

	/// Spawn an `<img>`/`<iframe>` element carrying a [`Hyperlink`] (its collapsed
	/// src/alt-src), bound to a Navigator's surface, returning the element entity.
	/// The terminal anchor-fallback path: the decorator attaches the `Hyperlink`, so
	/// the click handler follows it exactly as it does an `<a>`.
	// `remote` only routes under the terminal renderer, so a non-tui build never
	// reads it.
	#[cfg_attr(not(feature = "tui"), allow(unused_variables))]
	fn spawn_media_link(
		app: &mut App,
		tag: &str,
		remote: bool,
		href: &str,
	) -> Entity {
		let navigator = app.world_mut().spawn(Navigator::default()).id();
		#[cfg(feature = "tui")]
		if remote {
			app.world_mut()
				.entity_mut(navigator)
				.insert(ChannelTerminal::new(TerminalConfig::default()).0);
		}
		let root = if tag == "iframe" {
			app.world_mut()
				.spawn_template(rsx! { <iframe src=href.to_string()/> })
				.unwrap()
				.id()
		} else {
			app.world_mut()
				.spawn_template(rsx! { <img src=href.to_string()/> })
				.unwrap()
				.id()
		};
		app.world_mut()
			.entity_mut(root)
			.insert(SurfaceRef(navigator));
		app.update();
		let element = app
			.world_mut()
			.query::<(Entity, &Element)>()
			.iter(app.world())
			.find(|(_, element)| element.tag() == tag)
			.map(|(entity, _)| entity)
			.unwrap_or(root);
		// the decorator attaches this in the charcell PostParseTree pass; insert it
		// directly so the test exercises the handler, not the decorate schedule.
		app.world_mut()
			.entity_mut(element)
			.insert(Hyperlink(href.into()));
		element
	}

	/// Trigger a `PointerUp` on `entity`, as the hit-test would on a click.
	fn click(app: &mut App, entity: Entity) {
		let pointer = app.world_mut().spawn_empty().id();
		app.world_mut()
			.entity_mut(entity)
			.trigger(PointerUp::new(pointer));
		app.update();
	}

	/// A local surface opens an external link in the system browser via
	/// [`OpenExternalLink`].
	#[beet_core::test]
	#[ignore = "the open_external_link system launches the real system browser; behavior verified, but it pops a browser tab on every run"]
	fn local_external_link_opens_browser() {
		let mut app = link_app();
		let link = spawn_link(&mut app, None, false, "https://example.com");
		click(&mut app, link);
		let opens = &app.world().resource::<ExternalOpens>().0;
		opens.len().xpect_eq(1);
		opens[0].authority().xpect_eq(Some("example.com"));
	}

	/// A link that would run a script is followed nowhere: neither handed off,
	/// where a new tab would run it as the page, nor navigated.
	#[beet_core::test]
	fn a_link_that_runs_a_script_goes_nowhere() {
		for on_open in [OnOpenLink::External, OnOpenLink::Internal] {
			let mut app = link_app();
			let link =
				spawn_link(&mut app, Some(on_open), false, "JavaScript:run()");
			click(&mut app, link);
			app.world()
				.resource::<ExternalOpens>()
				.0
				.is_empty()
				.xpect_true();
		}
	}

	/// A browser surface owns its links: a click on a [`DomHost`]'s page hands
	/// nothing off, the anchor's own default action being the page load.
	#[beet_core::test]
	fn a_dom_host_leaves_links_to_the_browser() {
		let mut app = link_app();
		let link = spawn_link(&mut app, None, false, "https://example.com");
		let navigator = app
			.world_mut()
			.query_filtered::<Entity, With<Navigator>>()
			.single(app.world())
			.unwrap();
		app.world_mut().entity_mut(navigator).insert(DomHost);
		click(&mut app, link);
		app.world()
			.resource::<ExternalOpens>()
			.0
			.is_empty()
			.xpect_true();
	}

	/// A remote (SSH) surface copies an external link to the client clipboard
	/// instead of launching a server-side browser.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn remote_external_link_copies_to_clipboard() {
		let mut app = link_app();
		let link = spawn_link(&mut app, None, true, "https://example.com");
		click(&mut app, link);
		// copied to the client, not opened server-side (the URL is canonicalized
		// with a trailing slash by `Url::to_string`).
		app.world()
			.resource::<ClipboardCopies>()
			.0
			.xpect_eq(vec![SmolStr::new("https://example.com/")]);
		app.world()
			.resource::<ExternalOpens>()
			.0
			.is_empty()
			.xpect_true();
	}

	/// Under `OnOpenLink::Internal`, an external link does NOT hand off (it is
	/// routed to the in-world Navigator instead), even on a remote surface.
	#[beet_core::test]
	fn external_link_internal_mode_navigates_in_world() {
		let mut app = link_app();
		let link = spawn_link(
			&mut app,
			Some(OnOpenLink::Internal),
			true,
			"https://example.com",
		);
		click(&mut app, link);
		// no hand-off: the Internal mode navigated the Navigator instead.
		app.world()
			.resource::<ExternalOpens>()
			.0
			.is_empty()
			.xpect_true();
		#[cfg(feature = "tui")]
		app.world()
			.resource::<ClipboardCopies>()
			.0
			.is_empty()
			.xpect_true();
	}

	/// REGRESSION: a link naming a scheme and no host was sent to the Navigator
	/// as a page of the runtime. No page answers it in world either.
	#[beet_core::test]
	fn a_scheme_of_its_own_hands_off() {
		for href in ["mailto:ada@example.org", "tel:+61255501234"] {
			for on_open in [None, Some(OnOpenLink::Internal)] {
				let mut app = link_app();
				let link = spawn_link(&mut app, on_open, false, href);
				click(&mut app, link);
				app.world()
					.resource::<ExternalOpens>()
					.0
					.iter()
					.map(|opened| opened.to_string())
					.collect::<Vec<_>>()
					.xpect_eq(vec![href.to_string()]);
			}
		}
	}

	/// An internal (relative) link never hands off regardless of surface; it
	/// navigates the in-world Navigator.
	#[beet_core::test]
	fn internal_link_never_hands_off() {
		let mut app = link_app();
		let link = spawn_link(&mut app, None, true, "/beta");
		click(&mut app, link);
		app.world()
			.resource::<ExternalOpens>()
			.0
			.is_empty()
			.xpect_true();
		#[cfg(feature = "tui")]
		app.world()
			.resource::<ClipboardCopies>()
			.0
			.is_empty()
			.xpect_true();
	}

	/// Where the link `href`, opening in `target`, asks what follows it to go,
	/// `None` where its surface is asked instead.
	#[cfg(feature = "tui")]
	fn followed(href: &str, target: Option<&str>) -> Option<String> {
		let mut app = link_app();
		let link = spawn_link(&mut app, None, true, href);
		app.world_mut().entity_mut(link).insert(FollowsLinks {
			page: Url::coerce("/docs/intro"),
		});
		if let Some(target) = target {
			app.world_mut().spawn((
				AttributeOf::new(link),
				Attribute::new("target"),
				Value::str(target),
			));
		}
		let followed = Store::<Option<String>>::default();
		let asked = followed.clone();
		app.add_observer(move |ev: On<FollowLink>| {
			asked.set(Some(ev.url.to_string()));
		});
		click(&mut app, link);
		followed.get()
	}

	/// A link in what follows its own goes there resolved against its page, the
	/// surface asked nothing, but for one naming where it opens, one to a file
	/// and one to another site.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn a_link_belongs_to_what_follows_it() {
		for (href, target, expected) in [
			("next", None, Some("/docs/next")),
			("next", Some("_self"), Some("/docs/next")),
			("next", Some("_blank"), None),
			("#top", None, Some("/docs/intro#top")),
			("/assets/x.jpg", None, None),
			("https://example.com", None, None),
		] {
			followed(href, target).as_deref().xpect_eq(expected);
		}
	}

	/// An `<img>` whose collapsed hyperlink is a static file (`/assets/…`) is not
	/// an in-world route: clicking it hands off (here, the local browser-open intent)
	/// rather than navigating the router to a path with no page.
	#[beet_core::test]
	#[ignore = "the open_external_link system launches the real system browser; behavior verified, but with no running server the file link opens x.jpg on every run"]
	fn img_file_link_hands_off_not_navigated() {
		let mut app = link_app();
		let img =
			spawn_media_link(&mut app, "img", false, "/assets/blog/x.jpg");
		click(&mut app, img);
		let opens = &app.world().resource::<ExternalOpens>().0;
		opens.len().xpect_eq(1);
		opens[0].path_string().xpect_eq("/assets/blog/x.jpg");
	}

	/// An `<iframe>` collapsed to an external watch link follows its hyperlink like
	/// an anchor: on a remote (SSH) surface it copies to the client clipboard.
	#[cfg(feature = "tui")]
	#[beet_core::test]
	fn iframe_external_link_follows_hyperlink() {
		let mut app = link_app();
		let iframe = spawn_media_link(
			&mut app,
			"iframe",
			true,
			"https://youtu.be/abc123",
		);
		click(&mut app, iframe);
		let copies = &app.world().resource::<ClipboardCopies>().0;
		copies.len().xpect_eq(1);
		copies[0].as_str().xpect_contains("youtu.be/abc123");
	}

	/// An `<img>` drawn as its picture, a terminal's [`KittyImage`] or a pixel
	/// surface's [`PixelFrame`], is no link: clicking it does nothing, so only
	/// the alt-text fallback is an anchor.
	#[beet_core::test]
	fn a_drawn_picture_is_not_clickable() {
		let mut app = link_app();
		let [in_terminal, in_pixels] = [(); 2].map(|_| {
			spawn_media_link(&mut app, "img", false, "/assets/blog/x.jpg")
		});
		app.world_mut().entity_mut(in_terminal).insert(KittyImage {
			id: 1,
			data: String::new(),
			px: UVec2::ONE,
			scale: 1,
		});
		app.world_mut()
			.entity_mut(in_pixels)
			.insert(PixelFrame::filled(UVec2::ONE, [255; 4]));
		click(&mut app, in_terminal);
		click(&mut app, in_pixels);
		app.world()
			.resource::<ExternalOpens>()
			.0
			.is_empty()
			.xpect_true();
	}
}
