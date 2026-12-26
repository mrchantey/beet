use beet_core::exports::async_channel;
use beet_core::prelude::*;
use js_sys::Function;
use js_sys::JSON;
use js_sys::Object;
use js_sys::Reflect;
use std::cell::Cell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;

/// What both browsers call `browser`, which `background.js` names in Chromium.
#[wasm_bindgen]
extern "C" {
	/// One of the browser's events.
	#[derive(Clone)]
	type ApiEvent;
	#[wasm_bindgen(method, js_name = addListener)]
	fn add_listener(this: &ApiEvent, listener: &Function);
	#[wasm_bindgen(method, js_name = removeListener)]
	fn remove_listener(this: &ApiEvent, listener: &Function);

	#[wasm_bindgen(thread_local_v2, js_namespace = ["browser", "tabs"], js_name = onCreated)]
	static TAB_CREATED: ApiEvent;
	#[wasm_bindgen(thread_local_v2, js_namespace = ["browser", "tabs"], js_name = onUpdated)]
	static TAB_UPDATED: ApiEvent;
	#[wasm_bindgen(thread_local_v2, js_namespace = ["browser", "tabs"], js_name = onRemoved)]
	static TAB_REMOVED: ApiEvent;
	#[wasm_bindgen(thread_local_v2, js_namespace = ["browser", "permissions"], js_name = onAdded)]
	static SITE_ADDED: ApiEvent;
	#[wasm_bindgen(thread_local_v2, js_namespace = ["browser", "permissions"], js_name = onRemoved)]
	static SITE_REMOVED: ApiEvent;

	#[wasm_bindgen(js_namespace = ["browser", "tabs"], js_name = get, catch)]
	async fn tabs_get(tab: i32) -> Result<JsValue, JsValue>;
	#[wasm_bindgen(js_namespace = ["browser", "tabs"], js_name = query, catch)]
	async fn tabs_query(filter: &JsValue) -> Result<JsValue, JsValue>;
	#[wasm_bindgen(js_namespace = ["browser", "tabs"], js_name = create, catch)]
	async fn tabs_create(options: &JsValue) -> Result<JsValue, JsValue>;
	#[wasm_bindgen(js_namespace = ["browser", "tabs"], js_name = update, catch)]
	async fn tabs_update(
		tab: i32,
		options: &JsValue,
	) -> Result<JsValue, JsValue>;
	#[wasm_bindgen(js_namespace = ["browser", "tabs"], js_name = remove, catch)]
	async fn tabs_remove(tab: i32) -> Result<JsValue, JsValue>;
	#[wasm_bindgen(js_namespace = ["browser", "tabs"], js_name = connect, catch)]
	fn tabs_connect(tab: i32, options: &JsValue) -> Result<Port, JsValue>;
	#[wasm_bindgen(js_namespace = ["browser", "permissions"], js_name = contains, catch)]
	async fn permissions_contains(filter: &JsValue)
	-> Result<JsValue, JsValue>;
	#[wasm_bindgen(js_namespace = ["browser", "permissions"], js_name = getAll, catch)]
	async fn permissions_get_all() -> Result<JsValue, JsValue>;
	#[wasm_bindgen(js_namespace = ["browser", "permissions"], js_name = remove, catch)]
	async fn permissions_remove(filter: &JsValue) -> Result<JsValue, JsValue>;
	#[wasm_bindgen(js_namespace = ["browser", "scripting"], js_name = getRegisteredContentScripts, catch)]
	async fn registered_scripts(filter: &JsValue) -> Result<JsValue, JsValue>;
	#[wasm_bindgen(js_namespace = ["browser", "scripting"], js_name = unregisterContentScripts, catch)]
	async fn unregister_scripts(filter: &JsValue) -> Result<JsValue, JsValue>;
	#[wasm_bindgen(js_namespace = ["browser", "scripting"], js_name = registerContentScripts, catch)]
	async fn register_scripts(scripts: &JsValue) -> Result<JsValue, JsValue>;
	#[wasm_bindgen(js_namespace = ["browser", "scripting"], js_name = executeScript, catch)]
	async fn execute_script(options: &JsValue) -> Result<JsValue, JsValue>;

	#[cfg(feature = "atproto")]
	#[wasm_bindgen(js_namespace = ["browser", "identity"], js_name = getRedirectURL)]
	fn redirect_url() -> String;
	#[cfg(feature = "atproto")]
	#[wasm_bindgen(js_namespace = ["browser", "identity"], js_name = launchWebAuthFlow, catch)]
	async fn launch_web_auth_flow(
		options: &JsValue,
	) -> Result<JsValue, JsValue>;

	#[cfg(feature = "debugger")]
	#[wasm_bindgen(thread_local_v2, js_namespace = ["browser", "debugger"], js_name = onDetach)]
	static DEBUGGER_DETACHED: ApiEvent;
	#[cfg(feature = "debugger")]
	#[wasm_bindgen(js_namespace = ["browser", "debugger"], js_name = attach, catch)]
	async fn debugger_attach(
		target: &JsValue,
		version: &str,
	) -> Result<JsValue, JsValue>;
	#[cfg(feature = "debugger")]
	#[wasm_bindgen(js_namespace = ["browser", "debugger"], js_name = detach, catch)]
	async fn debugger_detach(target: &JsValue) -> Result<JsValue, JsValue>;
	#[cfg(feature = "debugger")]
	#[wasm_bindgen(js_namespace = ["browser", "debugger"], js_name = sendCommand, catch)]
	async fn debugger_send(
		target: &JsValue,
		method: &str,
		params: &JsValue,
	) -> Result<JsValue, JsValue>;
	/// Keeps whether the debugger is stopped, as `background.js` does.
	#[cfg(feature = "debugger")]
	#[wasm_bindgen(js_namespace = ["beetDebugger"], js_name = setStopped, catch)]
	async fn debugger_set_stopped(stopped: bool) -> Result<JsValue, JsValue>;

	/// One end of a channel to a page's script.
	type Port;
	#[wasm_bindgen(method, getter, js_name = onMessage)]
	fn on_message(this: &Port) -> ApiEvent;
	#[wasm_bindgen(method, getter, js_name = onDisconnect)]
	fn on_disconnect(this: &Port) -> ApiEvent;
	#[wasm_bindgen(method, js_name = postMessage, catch)]
	fn post_message(this: &Port, message: &JsValue) -> Result<(), JsValue>;
	#[wasm_bindgen(method)]
	fn disconnect(this: &Port);
}

/// The browsers' extension apis, each value plain data.
pub(crate) struct ExtensionApi;

impl ExtensionApi {
	/// Whether this runtime is an extension's.
	pub fn is_available() -> bool {
		Reflect::get(&js_sys::global(), &"browser".into())
			.and_then(|browser| Reflect::get(&browser, &"scripting".into()))
			.is_ok_and(|scripting| scripting.is_object())
	}

	/// The tab `tab`, `None` once it has closed.
	pub async fn tab(tab: i32) -> Option<ApiTab> {
		// refused for no reason but a tab that is not there
		let tab = tabs_get(tab).await.ok()?;
		ApiTab::from_js(&tab).ok()
	}

	/// Every tab open.
	pub async fn tabs() -> Result<Vec<ApiTab>> {
		js_sys::Array::from(&answer(tabs_query(&Object::new().into()).await)?)
			.iter()
			.map(|tab| ApiTab::from_js(&tab))
			.collect()
	}

	/// Open a tab at `url`, in front where `active`.
	pub async fn create(url: &str, active: bool) -> Result<i32> {
		let options = to_js(&value!({ "url": url, "active": active }))?;
		ApiTab::from_js(&answer(tabs_create(&options).await)?)?
			.id
			.xok()
	}

	/// Send `tab` to `url`.
	pub async fn navigate(tab: i32, url: &str) -> Result {
		answer(tabs_update(tab, &to_js(&value!({ "url": url }))?).await)?;
		Ok(())
	}

	/// Close `tab`.
	pub async fn close(tab: i32) -> Result {
		answer(tabs_remove(tab).await)?;
		Ok(())
	}

	/// Whether the extension holds `pattern`, a site's match pattern.
	pub async fn is_shared(pattern: &str) -> Result<bool> {
		let filter = to_js(&value!({ "origins": [pattern] }))?;
		answer(permissions_contains(&filter).await)?
			.is_truthy()
			.xok()
	}

	/// Every site the extension holds, each its match pattern.
	pub async fn shared() -> Result<Vec<SmolStr>> {
		let held = answer(permissions_get_all().await)?;
		js_sys::Array::from(
			&Reflect::get(&held, &"origins".into()).map_jserr()?,
		)
		.iter()
		.filter_map(|site| site.as_string())
		// the policy's own words, which name no site
		.filter(|site| site.starts_with("http"))
		.map(SmolStr::from)
		.collect::<Vec<_>>()
		.xok()
	}

	/// Give up `pattern`, a site's match pattern, answering whether it was
	/// held. One held since the extension was installed is refused.
	pub async fn take_back(pattern: &str) -> Result<bool> {
		let filter = to_js(&value!({ "origins": [pattern] }))?;
		answer(permissions_remove(&filter).await)?.is_truthy().xok()
	}

	/// Have the browser put the extension's file `path` in every page of
	/// `sites` as it loads, in place of the sites it was told before.
	pub async fn register_file(path: &str, sites: &[SmolStr]) -> Result {
		let filter = to_js(&value!({ "ids": [path] }))?;
		let registered =
			js_sys::Array::from(&answer(registered_scripts(&filter).await)?);
		if registered.length() > 0 {
			answer(unregister_scripts(&filter).await)?;
		}
		if !sites.is_empty() {
			let scripts = to_js(&value!([{
				"id": path,
				"js": [path],
				"matches": Value::new_list(sites.iter().map(SmolStr::to_string)),
				"runAt": "document_idle",
				"persistAcrossSessions": true
			}]))?;
			answer(register_scripts(&scripts).await)?;
		}
		Ok(())
	}

	/// Put the extension's file `path` in `tab`'s page, in the isolated world.
	pub async fn execute_file(tab: i32, path: &str) -> Result {
		let options =
			to_js(&value!({ "target": { "tabId": tab }, "files": [path] }))?;
		answer(execute_script(&options).await)?;
		Ok(())
	}

	/// Run `func` in `tab`'s page, in the isolated world unless `main`,
	/// answering the text it does, `None` where the page left first.
	pub async fn execute(
		tab: i32,
		main: bool,
		func: &Function,
		args: Value,
	) -> Result<Option<String>> {
		let options = to_js(&value!({
			"target": { "tabId": tab },
			"world": match main { true => "MAIN", false => "ISOLATED" },
			"args": args,
		}))?;
		Reflect::set(&options, &"func".into(), func).map_jserr()?;
		let results =
			js_sys::Array::from(&answer(execute_script(&options).await)?);
		Reflect::get(&results.get(0), &"result".into())
			.ok()
			.and_then(|result| result.as_string())
			.xok()
	}

	/// The function `name` as `functions.js` holds it for `realm`, `None`
	/// where the build wrote no such one.
	pub fn function(name: &str, realm: &str) -> Option<Function> {
		["beetFunctions", name, realm]
			.into_iter()
			.try_fold(JsValue::from(js_sys::global()), |held, key| {
				Reflect::get(&held, &key.into()).ok()
			})?
			.dyn_into()
			.ok()
	}

	/// Call `func` as any tab opens, moves or closes and as any site is shared
	/// or taken back.
	pub fn on_tabs(func: impl 'static + Clone + Fn()) -> Vec<ApiListener> {
		[
			TAB_CREATED.with(Clone::clone),
			TAB_UPDATED.with(Clone::clone),
			TAB_REMOVED.with(Clone::clone),
		]
		.into_iter()
		.map(|event| ApiListener::new(event, func.clone()))
		.chain(Self::on_sites(func.clone()))
		.collect()
	}

	/// Call `func` as any site is shared or taken back.
	pub fn on_sites(func: impl 'static + Clone + Fn()) -> [ApiListener; 2] {
		[
			SITE_ADDED.with(Clone::clone),
			SITE_REMOVED.with(Clone::clone),
		]
		.map(|event| ApiListener::new(event, func.clone()))
	}
}

/// The browser's own sign in window, where the extension was given it.
#[cfg(feature = "atproto")]
impl ExtensionApi {
	/// The window a user signs in by, ending at the address the browser keeps
	/// for this extension, `None` where it was given none.
	pub fn sign_in_window() -> Option<beet_net::prelude::SignInWindow> {
		Reflect::get(&js_sys::global(), &"browser".into())
			.and_then(|browser| Reflect::get(&browser, &"identity".into()))
			.is_ok_and(|identity| identity.is_object())
			.then(|| {
				beet_net::prelude::SignInWindow::new(redirect_url(), |url| {
					Box::pin(send_wrapper::SendWrapper::new(async move {
						let options = to_js(
							&value!({ "url": url, "interactive": true }),
						)?;
						answer(launch_web_auth_flow(&options).await)?
							.as_string()
							.ok_or_else(|| {
								bevyhow!("the browser answered no address")
							})
					}))
				})
			})
	}
}

/// Chromium's debugger, where the extension was given it.
#[cfg(feature = "debugger")]
impl ExtensionApi {
	/// The version of the debugger's protocol asked for.
	const PROTOCOL: &'static str = "1.3";

	/// Whether the browser gives this extension its debugger and its user has
	/// not stopped it, `None` where it gives none.
	pub fn debugger() -> Option<bool> {
		let held =
			Reflect::get(&js_sys::global(), &"beetDebugger".into()).ok()?;
		Reflect::get(&held, &"stopped".into())
			.ok()?
			.as_bool()
			.map(|stopped| !stopped)
	}

	/// Whether the debugger may be used now.
	pub fn debugger_allowed() -> bool { Self::debugger().unwrap_or(false) }

	/// Keep whether the user has stopped the debugger, which is not used while
	/// they have.
	pub async fn set_debugger_stopped(stopped: bool) -> Result {
		answer(debugger_set_stopped(stopped).await)?;
		Ok(())
	}

	/// Attach the debugger to `tab`.
	pub async fn attach_debugger(tab: i32) -> Result {
		answer(debugger_attach(&target(tab)?, Self::PROTOCOL).await)?;
		Ok(())
	}

	/// Detach the debugger from `tab`.
	pub async fn detach_debugger(tab: i32) -> Result {
		answer(debugger_detach(&target(tab)?).await)?;
		Ok(())
	}

	/// Send the debugger on `tab` one command. Any command would do, so this is
	/// [`Debugger`](super::Debugger)'s alone, which sends the ones on its list.
	pub async fn send_debugger_command(
		tab: i32,
		method: &str,
		params: Value,
	) -> Result<Value> {
		let answer = answer(
			debugger_send(&target(tab)?, method, &to_js(&params)?).await,
		)?;
		JSON::stringify(&answer)
			.map_jserr()?
			.as_string()
			.unwrap_or_else(|| "null".into())
			.xmap(|answer| Value::parse_json(&answer))
	}

	/// Call `func` with each tab the debugger is taken off, by its user, the
	/// browser or the tab closing.
	pub fn on_debugger_detached(func: impl 'static + Fn(i32)) -> ApiListener {
		ApiListener::with_detail(
			DEBUGGER_DETACHED.with(Clone::clone),
			move |from| {
				if let Some(tab) = Reflect::get(&from, &"tabId".into())
					.ok()
					.and_then(|tab| tab.as_f64())
				{
					func(tab as i32);
				}
			},
		)
	}
}

/// The debugger's target that is `tab`.
#[cfg(feature = "debugger")]
fn target(tab: i32) -> Result<JsValue> { to_js(&value!({ "tabId": tab })) }

/// A tab as its browser tells of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ApiTab {
	pub id: i32,
	/// Where it is, `None` on a site the extension does not hold.
	pub url: Option<SmolStr>,
	pub title: SmolStr,
	/// Whether its document has loaded.
	pub loaded: bool,
}

impl ApiTab {
	fn from_js(tab: &JsValue) -> Result<Self> {
		let field = |name: &str| Reflect::get(tab, &name.into()).map_jserr();
		let text = |name: &str| field(name)?.as_string().xok::<BevyError>();
		Self {
			id: field("id")?
				.as_f64()
				.ok_or_else(|| bevyhow!("the browser named a tab by no id"))?
				as i32,
			url: text("url")?
				.filter(|url| !url.is_empty())
				.map(SmolStr::from),
			title: text("title")?.unwrap_or_default().into(),
			loaded: text("status")?.as_deref() == Some("complete"),
		}
		.xok()
	}
}

/// A listener on one of the browser's events, taken off on drop.
pub(crate) struct ApiListener {
	event: ApiEvent,
	closure: Closure<dyn Fn(JsValue)>,
}

impl ApiListener {
	fn new(event: ApiEvent, func: impl 'static + Fn()) -> Self {
		Self::with_detail(event, move |_| func())
	}

	/// As [`new`](Self::new), `func` told the first thing the event says.
	fn with_detail(event: ApiEvent, func: impl 'static + Fn(JsValue)) -> Self {
		let closure = Closure::wrap(Box::new(func) as Box<dyn Fn(JsValue)>);
		event.add_listener(closure.as_ref().unchecked_ref());
		Self { event, closure }
	}
}

impl Drop for ApiListener {
	fn drop(&mut self) {
		self.event
			.remove_listener(self.closure.as_ref().unchecked_ref());
	}
}

/// A channel to the script in a tab's page, which tells of each change to the
/// document it is in. Closed on drop, and by the page as that document goes.
pub(crate) struct ApiPort {
	port: Port,
	closed: Rc<Cell<bool>>,
	_listeners: [ApiListener; 2],
}

impl ApiPort {
	/// Open one to `tab`, ticking `ticker` as the page changes or leaves.
	pub fn connect(
		tab: i32,
		ticker: async_channel::Sender<()>,
	) -> Result<Self> {
		let port = tabs_connect(tab, &to_js(&value!({ "frameId": 0 }))?)
			.map_err(api_error)?;
		let closed = Rc::new(Cell::new(false));
		let _listeners = [
			ApiListener::new(port.on_message(), {
				let ticker = ticker.clone();
				move || {
					ticker.try_send(()).ok();
				}
			}),
			ApiListener::new(port.on_disconnect(), {
				let closed = closed.clone();
				move || {
					closed.set(true);
					ticker.try_send(()).ok();
				}
			}),
		];
		Self {
			port,
			closed,
			_listeners,
		}
		.xok()
	}

	/// Whether the page has closed its end.
	pub fn is_closed(&self) -> bool { self.closed.get() }
}

impl Drop for ApiPort {
	fn drop(&mut self) {
		// told that the watch ended, where one cut off with the background is not
		if !self.is_closed() {
			self.port.post_message(&JsValue::NULL).ok();
		}
		self.port.disconnect();
	}
}

fn to_js(value: &Value) -> Result<JsValue> {
	JSON::parse(&value.to_json_string()).map_jserr()
}

fn answer(answer: Result<JsValue, JsValue>) -> Result<JsValue> {
	answer.map_err(api_error)
}

/// What the browser refused with.
fn api_error(err: JsValue) -> BevyError {
	let message = Reflect::get(&err, &"message".into())
		.ok()
		.and_then(|message| message.as_string())
		.unwrap_or_else(|| format!("{err:?}"));
	bevyhow!("the browser refused: {message}")
}
