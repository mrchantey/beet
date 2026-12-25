use super::*;
use crate::prelude::*;
use base64::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::input::keyboard::Key;
use bytes::Bytes;
use std::cell::RefCell;
use wasm_bindgen_futures::spawn_local;

/// Chromium's debugger, held on a tab of a site shared with this extension and
/// no other, which gives an [`ExtensionPage`] what a script cannot
/// ([`Self::ABILITIES`]).
///
/// It reaches far more than a page needs, a user's cookies among it, so this is
/// a guard and never a pipe: each method sends the [commands](Self::COMMANDS)
/// it needs, any other is refused by name, and a tab is let go as it leaves its
/// site. The browser says in every window that it is held, and `Cancel` there
/// stops it until the user starts it again.
pub(crate) struct Debugger;

/// A tab the debugger holds.
#[derive(Debug, Clone)]
struct HeldTab {
	/// The site it was taken hold of on.
	site: SitePattern,
	/// Where the pointer is, in css px of the viewport.
	pointer: (f64, f64),
	/// Each modifier held, as the protocol sums them.
	modifiers: i64,
}

impl HeldTab {
	fn new(page: &ExtensionPage) -> Self {
		Self {
			site: page.site().clone(),
			pointer: default(),
			modifiers: 0,
		}
	}
}

thread_local! {
	static HELD: RefCell<HashMap<i32, HeldTab>> = RefCell::default();
	/// Lets go of a tab as it leaves its site, once any has been held.
	static LISTENERS: RefCell<Vec<ApiListener>> = RefCell::default();
}

/// One tab is taken hold of once, however many ask at a time.
static HOLDING: async_lock::Mutex<()> = async_lock::Mutex::new(());

impl Debugger {
	/// What it gives a page.
	pub const ABILITIES: [PageAbility; 4] = [
		PageAbility::TrustedInput,
		PageAbility::RoleLocator,
		PageAbility::Screenshot,
		PageAbility::Pdf,
	];

	/// Every command it may be sent. None reads a cookie, what a site stores or
	/// what it asks of the network, and the one that runs a function runs
	/// [`Self::NAME_NODES`] alone.
	const COMMANDS: [&'static str; 13] = [
		"Accessibility.queryAXTree",
		"DOM.getDocument",
		"DOM.resolveNode",
		"Emulation.setFocusEmulationEnabled",
		"Input.dispatchKeyEvent",
		"Input.dispatchMouseEvent",
		"Page.captureScreenshot",
		"Page.createIsolatedWorld",
		"Page.getFrameTree",
		"Page.getLayoutMetrics",
		"Page.printToPDF",
		"Runtime.callFunctionOn",
		"Runtime.releaseObjectGroup",
	];

	/// Tells the extension's own world of each node by an event of a name only
	/// the two know, as [`ExtensionPlugin::PASS_NODE`] tells the page's.
	const NAME_NODES: &'static str = "function(token, ...nodes){
		for (const node of nodes) node.dispatchEvent(
			new Event(token, { bubbles: true, composed: true }));
	}";
	/// The isolated world the function runs in, and the group its nodes are of.
	const NAME: &'static str = "beet";
	/// A pdf is measured in inches, and its options in cm.
	const CM_PER_INCH: f64 = 2.54;

	/// Send `method`, answering what the browser does, refused where the tab
	/// is no longer on the page's site.
	pub async fn send(
		page: &ExtensionPage,
		method: &str,
		params: Value,
	) -> Result<Value> {
		if !Self::COMMANDS.contains(&method) {
			bevybail!(
				"`{method}` is not a command this extension gives its debugger"
			);
		}
		Self::hold(page).await?;
		let answer =
			ExtensionApi::send_debugger_command(page.tab(), method, params)
				.await
				.map_err(Self::refusal)?;
		// what it read is of the page only while the tab is still there, and
		// input may be what sent it elsewhere
		if !method.starts_with("Input.") {
			page.require_here().await?;
		}
		answer.xok()
	}

	/// Why the browser refused a command, stale where the document it was of
	/// has gone.
	fn refusal(err: BevyError) -> BevyError {
		let message = err.to_string();
		if !ExtensionApi::debugger_allowed() {
			return bevyhow!("the user has stopped the debugger");
		}
		match [
			"Cannot find context",
			"with given id",
			"Detached while",
			"navigated or closed",
			"not attached",
		]
		.iter()
		.any(|gone| message.contains(gone))
		{
			true => BrowserError::Stale(message.into()).into(),
			false => err,
		}
	}

	/// Hold the page's tab, refused where it has left the page's site or the
	/// user has stopped the debugger.
	async fn hold(page: &ExtensionPage) -> Result {
		let _holding = HOLDING.lock().await;
		page.require_here().await?;
		if !ExtensionApi::debugger_allowed() {
			bevybail!("the user has stopped the debugger");
		}
		let tab = page.tab();
		let held =
			HELD.with_borrow(|held| held.get(&tab).map(|tab| tab.site.clone()));
		match held {
			Some(site) if &site == page.site() => return Ok(()),
			Some(_) => Self::let_go(tab).await,
			None => {}
		}
		Self::listen();
		ExtensionApi::attach_debugger(tab).await?;
		HELD.with_borrow_mut(|held| held.insert(tab, HeldTab::new(page)));
		// gone meanwhile, before anything was listening for it
		if let Err(err) = page.require_here().await {
			Self::let_go(tab).await;
			return Err(err);
		}
		// so a tab behind the user's takes input as the one in front does
		ExtensionApi::send_debugger_command(
			tab,
			"Emulation.setFocusEmulationEnabled",
			value!({ "enabled": true }),
		)
		.await?;
		Ok(())
	}

	/// Let go of `tab`, held again as a page of it next needs the debugger.
	pub async fn let_go(tab: i32) {
		HELD.with_borrow_mut(|held| held.remove(&tab));
		// refused where the browser already has
		ExtensionApi::detach_debugger(tab).await.ok();
	}

	/// Follow what the browser and its user do of the tabs held.
	fn listen() {
		if LISTENERS.with_borrow(|listeners| !listeners.is_empty()) {
			return;
		}
		let mut listeners = ExtensionApi::on_tabs(|| {
			spawn_local(Self::let_go_of_left());
		});
		listeners.push(ExtensionApi::on_debugger_detached(|tab| {
			HELD.with_borrow_mut(|held| held.remove(&tab));
			ExtensionPanel::show_again();
		}));
		LISTENERS.set(listeners);
	}

	/// Let go of every tab no longer on the site it was held on, or whose site
	/// was taken back.
	async fn let_go_of_left() {
		let held = HELD.with_borrow(|held| {
			held.iter()
				.map(|(tab, held)| (*tab, held.site.clone()))
				.collect::<Vec<_>>()
		});
		for (tab, site) in held {
			if !ExtensionPage::is_on(tab, &site).await.unwrap_or(false) {
				Self::let_go(tab).await;
			}
		}
	}

	/// Send a person's input.
	pub async fn input(
		page: &ExtensionPage,
		actions: Vec<InputAction>,
	) -> Result {
		Self::hold(page).await?;
		for action in actions {
			let (method, params) = match action {
				InputAction::MovePointer(node) => {
					let center = page
						.ask(
							Realm::Beet,
							ExtensionPlugin::CENTER,
							Some(&node),
							default(),
						)
						.await?;
					let pointer = (center[0].as_f64()?, center[1].as_f64()?);
					Self::with_held(page, |held| held.pointer = pointer);
					Self::pointer(page, "mouseMoved", 0)
				}
				InputAction::PressPointer => {
					Self::pointer(page, "mousePressed", 1)
				}
				InputAction::ReleasePointer => {
					Self::pointer(page, "mouseReleased", 0)
				}
				InputAction::PressKey(key) => {
					let key = DebuggerKey::new(&key)?;
					let modifiers = Self::with_held(page, |held| {
						held.modifiers |= key.modifier;
						held.modifiers
					});
					("Input.dispatchKeyEvent", key.pressed(modifiers))
				}
				InputAction::ReleaseKey(key) => {
					let key = DebuggerKey::new(&key)?;
					let modifiers = Self::with_held(page, |held| {
						held.modifiers &= !key.modifier;
						held.modifiers
					});
					("Input.dispatchKeyEvent", key.released(modifiers))
				}
			};
			Self::send(page, method, params).await?;
		}
		Ok(())
	}

	/// Run `func` on the page's tab as it is held, one not yet held taking a
	/// default that goes with the call.
	fn with_held<T>(
		page: &ExtensionPage,
		func: impl FnOnce(&mut HeldTab) -> T,
	) -> T {
		HELD.with_borrow_mut(|held| match held.get_mut(&page.tab()) {
			Some(held) => func(held),
			None => func(&mut HeldTab::new(page)),
		})
	}

	/// One event of the pointer where it is.
	fn pointer(
		page: &ExtensionPage,
		name: &str,
		buttons: i64,
	) -> (&'static str, Value) {
		let held = Self::with_held(page, |held| held.clone());
		let moved = name == "mouseMoved";
		(
			"Input.dispatchMouseEvent",
			value!({
				"type": name,
				"x": held.pointer.0,
				"y": held.pointer.1,
				"modifiers": held.modifiers,
				"button": match moved { true => "none", false => "left" },
				"buttons": buttons,
				"clickCount": match moved { true => 0, false => 1 },
			}),
		)
	}

	/// The nodes of [`Locator::Role`], as the browser computes roles and names.
	pub async fn locate_role(
		page: &ExtensionPage,
		role: &str,
		name: Option<&str>,
		within: Option<&NodeRef>,
		limit: Option<u32>,
	) -> Result<Vec<NodeRef>> {
		let root =
			Self::send(page, "DOM.getDocument", value!({ "depth": 0 })).await?;
		let mut query = value!({
			"backendNodeId": root["root"]["backendNodeId"].clone(),
			"role": role,
		});
		if let Some(name) = name {
			query.insert("accessibleName", name)?;
		}
		let found =
			Self::send(page, "Accessibility.queryAXTree", query).await?;
		let found = found["nodes"]
			.as_list()?
			.iter()
			.filter(|node| !node["ignored"].as_bool().unwrap_or(false))
			.filter_map(|node| node.get("backendDOMNodeId").cloned())
			.collect::<Vec<_>>();
		if found.is_empty() {
			return Ok(default());
		}
		// a world of the debugger's own over the document, since the page could
		// redefine what the function calls
		let frame = Self::send(page, "Page.getFrameTree", value!({})).await?;
		let world = Self::send(
			page,
			"Page.createIsolatedWorld",
			value!({
				"frameId": frame["frameTree"]["frame"]["id"].clone(),
				"worldName": Self::NAME,
			}),
		)
		.await?["executionContextId"]
			.clone();
		let token = format!("beet-{}", js_sys::Math::random());
		let mut args = vec![value!({ "value": token.as_str() })];
		for node in found {
			let object = Self::send(
				page,
				"DOM.resolveNode",
				value!({
					"backendNodeId": node,
					"executionContextId": world.clone(),
					"objectGroup": Self::NAME,
				}),
			)
			.await?;
			args.push(value!({
				"objectId": object["object"]["objectId"].clone()
			}));
		}
		page.ask(Realm::Beet, ExtensionPlugin::AWAIT_NODES, None, vec![
			token.as_str().into(),
		])
		.await?;
		Self::send(
			page,
			"Runtime.callFunctionOn",
			value!({
				"functionDeclaration": Self::NAME_NODES,
				"executionContextId": world,
				"arguments": args,
			}),
		)
		.await?;
		let nodes = page
			.ask(Realm::Beet, ExtensionPlugin::TAKE_NODES, within, vec![
				token.into(),
				limit.map(Value::from).unwrap_or_default(),
			])
			.await?;
		Self::send(
			page,
			"Runtime.releaseObjectGroup",
			value!({ "objectGroup": Self::NAME }),
		)
		.await?;
		ExtensionPage::nodes(&nodes)
	}

	/// The page as a png, wherever its tab is.
	pub async fn screenshot(
		page: &ExtensionPage,
		options: ScreenshotOptions,
	) -> Result<Bytes> {
		let mut params = value!({ "format": "png" });
		if options.clip.is_some()
			|| options.origin == ScreenshotOrigin::Document
		{
			let layout =
				Self::send(page, "Page.getLayoutMetrics", value!({})).await?;
			let size = |name: &str, field: &str| layout[name][field].as_f64();
			// the browser clips by the document, whatever is in view
			let (left, top) = match options.origin {
				ScreenshotOrigin::Document => (0., 0.),
				ScreenshotOrigin::Viewport => (
					size("cssVisualViewport", "pageX")?,
					size("cssVisualViewport", "pageY")?,
				),
			};
			let (x, y, width, height) = match options.clip {
				Some(clip) => (
					clip.min.x as f64,
					clip.min.y as f64,
					clip.width() as f64,
					clip.height() as f64,
				),
				None => (
					0.,
					0.,
					size("cssContentSize", "width")?,
					size("cssContentSize", "height")?,
				),
			};
			params.insert("captureBeyondViewport", true)?;
			params.insert(
				"clip",
				value!({
					"x": x + left,
					"y": y + top,
					"width": width,
					"height": height,
					"scale": 1,
				}),
			)?;
		}
		Self::captured(page, "Page.captureScreenshot", params).await
	}

	/// The page as a pdf.
	pub async fn export_pdf(
		page: &ExtensionPage,
		options: PdfOptions,
	) -> Result<Bytes> {
		let inches = |cm: f64| cm / Self::CM_PER_INCH;
		let params = value!({
			"landscape": matches!(
				options.orientation,
				PdfOrientation::Landscape
			),
			"printBackground": options.background,
			"scale": options.scale,
			"paperWidth": inches(options.page_size.width),
			"paperHeight": inches(options.page_size.height),
			"marginTop": inches(options.margin.top),
			"marginBottom": inches(options.margin.bottom),
			"marginLeft": inches(options.margin.left),
			"marginRight": inches(options.margin.right),
			"pageRanges": options.page_ranges.join(","),
		});
		Self::captured(page, "Page.printToPDF", params).await
	}

	/// The bytes `method` answers.
	async fn captured(
		page: &ExtensionPage,
		method: &str,
		params: Value,
	) -> Result<Bytes> {
		Self::send(page, method, params).await?["data"]
			.as_str()?
			.xmap(|data| BASE64_STANDARD.decode(data))?
			.xmap(Bytes::from)
			.xok()
	}
}

/// A key as the browser's input takes it.
struct DebuggerKey {
	/// What a page reads of it.
	key: SmolStr,
	/// Where it is on a keyboard, as the browser names the place.
	code: SmolStr,
	/// What a page written before `key` reads.
	number: i64,
	/// What it writes.
	text: Option<SmolStr>,
	/// Its bit where it modifies others.
	modifier: i64,
}

impl DebuggerKey {
	fn new(key: &Key) -> Result<Self> {
		let named = |code: &str, number: i64| Self {
			key: code.trim_end_matches("Left").into(),
			code: code.into(),
			number,
			text: None,
			modifier: 0,
		};
		let modifier = |code: &str, number: i64, modifier: i64| Self {
			modifier,
			..named(code, number)
		};
		match key {
			Key::Character(text) => {
				let char = text.chars().next().unwrap_or_default();
				let (code, number) = match char {
					char if char.is_ascii_alphabetic() => (
						format!("Key{}", char.to_ascii_uppercase()),
						char.to_ascii_uppercase() as i64,
					),
					char if char.is_ascii_digit() => {
						(format!("Digit{char}"), char as i64)
					}
					// on another key by every keyboard's layout, so on none
					_ => (String::new(), 0),
				};
				Self {
					key: text.as_str().into(),
					code: code.into(),
					number,
					text: Some(text.as_str().into()),
					modifier: 0,
				}
			}
			Key::Space => Self {
				key: " ".into(),
				text: Some(" ".into()),
				..named("Space", 32)
			},
			Key::Enter => Self {
				text: Some("\r".into()),
				..named("Enter", 13)
			},
			Key::Backspace => named("Backspace", 8),
			Key::Tab => named("Tab", 9),
			Key::Escape => named("Escape", 27),
			Key::PageUp => named("PageUp", 33),
			Key::PageDown => named("PageDown", 34),
			Key::End => named("End", 35),
			Key::Home => named("Home", 36),
			Key::ArrowLeft => Self {
				key: "ArrowLeft".into(),
				..named("ArrowLeft", 37)
			},
			Key::ArrowUp => named("ArrowUp", 38),
			Key::ArrowRight => named("ArrowRight", 39),
			Key::ArrowDown => named("ArrowDown", 40),
			Key::Delete => named("Delete", 46),
			Key::Alt => modifier("AltLeft", 18, 1),
			Key::Control => modifier("ControlLeft", 17, 2),
			Key::Shift => modifier("ShiftLeft", 16, 8),
			other => bevybail!("the debugger is sent no such key: {other:?}"),
		}
		.xok()
	}

	fn pressed(self, modifiers: i64) -> Value {
		let mut event = self.event(modifiers);
		// a letter held with one of these is a shortcut and writes nothing
		let text = self.text.filter(|_| modifiers & (1 | 2 | 4) == 0);
		event
			.insert("type", match text {
				Some(_) => "keyDown",
				None => "rawKeyDown",
			})
			.ok();
		if let Some(text) = text {
			event.insert("text", text).ok();
		}
		event
	}

	fn released(self, modifiers: i64) -> Value {
		let mut event = self.event(modifiers);
		event.insert("type", "keyUp").ok();
		event
	}

	fn event(&self, modifiers: i64) -> Value {
		value!({
			"key": self.key.as_str(),
			"code": self.code.as_str(),
			"windowsVirtualKeyCode": self.number,
			"modifiers": modifiers,
		})
	}
}
