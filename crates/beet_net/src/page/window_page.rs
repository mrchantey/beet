use crate::prelude::*;
use beet_core::exports::async_channel;
use beet_core::exports::futures_lite::future;
use beet_core::exports::futures_lite::stream;
use beet_core::prelude::*;
use bevy::input::keyboard::Key;
use js_sys::Array;
use js_sys::Function;
use js_sys::Object;
use js_sys::Promise;
use js_sys::Reflect;
use js_sys::WeakMap;
use js_sys::WeakRef;
use send_wrapper::SendWrapper;
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Arc;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::JsFuture;
use web_sys::Document;
use web_sys::Element;
use web_sys::HtmlIFrameElement;
use web_sys::Node;
use web_sys::Window;

/// A [`PageProvider`] worked from inside, by script alone: the window this
/// runtime runs in, or a frame of it on the same origin.
///
/// It has no optional [`PageAbility`]. Input is dispatched as the events a
/// person's would be, `isTrusted` false, and their usual effects carried out:
/// focus, a click's, text typed and deleted, the caret to either end, a form
/// submitted by Enter, a select's type-ahead and arrows. Anything further, ie
/// Tab moving the focus, is the page's own to do.
///
/// A script is compiled by the page's `eval`, so a page whose content security
/// policy forbids that refuses one.
#[derive(Clone)]
pub struct WindowPage(Arc<SendWrapper<PageWindow>>);

impl WindowPage {
	/// The window this runtime runs in. Navigating it would end the runtime,
	/// so it goes no further than a fragment.
	pub fn window() -> Self { Self::new(None) }

	/// The page a frame holds, now and as it navigates.
	pub fn frame(frame: HtmlIFrameElement) -> Self { Self::new(Some(frame)) }

	fn new(frame: Option<HtmlIFrameElement>) -> Self {
		Self(Arc::new(SendWrapper::new(PageWindow {
			frame,
			nodes: default(),
			ids: WeakMap::new(),
			last_id: default(),
			input: Object::new(),
		})))
	}

	/// The url and title it is at.
	pub(super) fn place(&self) -> Result<(Url, SmolStr)> {
		let document = self.0.document()?;
		(
			Url::coerce(document.url().map_jserr()?),
			document.title().into(),
		)
			.xok()
	}

	/// Run `func` on the page as a future that is [`Send`], as every future in
	/// the one thread of a browser may claim to be.
	fn run<T: 'static, Fut: 'static + Future<Output = Result<T>>>(
		&self,
		func: impl FnOnce(Self) -> Fut,
	) -> SendBoxedFuture<Result<T>> {
		Box::pin(SendWrapper::new(func(self.clone())))
	}
}

/// The window of a [`WindowPage`], and what it has told its caller of.
struct PageWindow {
	/// The frame holding the page, `None` for the runtime's own window.
	frame: Option<HtmlIFrameElement>,
	/// The nodes a caller holds a [`NodeRef`] to, none kept alive by it.
	nodes: RefCell<HashMap<NodeRef, WeakRef>>,
	/// The id of each of them, so a node met again is the same one.
	ids: WeakMap,
	last_id: Cell<u64>,
	/// What input holds from one step to the next: where the pointer is, the
	/// keys held.
	input: Object,
}

impl PageWindow {
	/// Flattens what a script answered into json text.
	const PLAIN: &'static str = "function(answer){
		return JSON.stringify(answer, (key, value) => {
			if (value === undefined || typeof value === 'function' || typeof value?.nodeType === 'number')
				return null;
			switch (Object.prototype.toString.call(value)) {
				case '[object Map]': return Object.fromEntries(value);
				case '[object Set]': return [...value];
				case '[object BigInt]': return value.toString();
				default: return value;
			}
		});
	}";

	/// The window, gone with its frame.
	fn window(&self) -> Result<Window> {
		match &self.frame {
			None => document_ext::window().xok(),
			Some(frame) => frame.content_window().ok_or_else(|| {
				BrowserError::Stale("its frame has closed".into()).into()
			}),
		}
	}

	/// The document, where its origin lets script reach it.
	fn document(&self) -> Result<Document> {
		self.window()?;
		match &self.frame {
			None => document_ext::document().xok(),
			Some(frame) => frame.content_document().ok_or_else(|| {
				bevyhow!(
					"the frame of `{}` did not load, or holds another origin's page, which no script reaches",
					frame.src()
				)
			}),
		}
	}

	/// The completion value of `script` in the page's global scope.
	fn eval(&self, script: &str) -> Result<JsValue> {
		self.document()?;
		let window = self.window()?;
		Reflect::get(&window, &"eval".into())
			.map_jserr()?
			.unchecked_into::<Function>()
			.call1(&window, &script.into())
			.map_err(script_error)
	}

	/// The function `source` is, compiled in the page.
	fn function(&self, source: &str) -> Result<Function> {
		self.eval(&format!("({source})"))?
			.unchecked_into::<Function>()
			.xok()
	}

	/// What `answer` settles to, as plain data.
	async fn settle(&self, answer: JsValue) -> Result<Value> {
		// compiled first, since the page may leave while the answer is awaited
		let plain = self.function(Self::PLAIN)?;
		let settled = JsFuture::from(Promise::resolve(&answer))
			.await
			.map_err(script_error)?;
		plain
			.call1(&JsValue::UNDEFINED, &settled)
			.map_err(script_error)?
			.as_string()
			.map(|json| Value::parse_json(&json))
			.transpose()?
			.unwrap_or_default()
			.xok()
	}

	/// The reference `node` is known by.
	fn node_ref(&self, node: &JsValue) -> NodeRef {
		let node = node.unchecked_ref::<Object>();
		if let Some(id) = self.ids.get(node).as_string() {
			return NodeRef::new(id);
		}
		self.last_id.set(self.last_id.get() + 1);
		let id = self.last_id.get().to_string();
		self.ids.set(node, &id.as_str().into());
		let node_ref = NodeRef::new(id);
		self.nodes
			.borrow_mut()
			.insert(node_ref.clone(), WeakRef::new(node));
		node_ref
	}

	/// The node `node_ref` names, stale once its document has gone.
	fn node(&self, node_ref: &NodeRef) -> Result<Node> {
		self.nodes
			.borrow()
			.get(node_ref)
			.and_then(|node| node.deref())
			.map(|node| node.unchecked_into::<Node>())
			.filter(|node| {
				node.owner_document()
					.and_then(|document| document.default_view())
					.is_some()
			})
			.ok_or_else(|| {
				BrowserError::Stale("the node's document has gone".into())
					.into()
			})
	}

	/// The nodes matching `locator` now.
	fn locate(
		&self,
		locator: &Locator,
		within: Option<&NodeRef>,
		limit: Option<u32>,
	) -> Result<Vec<Node>> {
		let within = within.map(|within| self.node(within)).transpose()?;
		let limit = limit.unwrap_or(u32::MAX);
		match locator {
			Locator::Css(selector) => {
				let nodes = match &within {
					Some(within) => within
						.unchecked_ref::<Element>()
						.query_selector_all(selector),
					None => self.document()?.query_selector_all(selector),
				}
				.map_err(script_error)?;
				(0..nodes.length().min(limit))
					.filter_map(|index| nodes.get(index))
					.collect::<Vec<_>>()
					.xok()
			}
			Locator::Text(text) => self
				.function(Locator::FIND_TEXT.source())?
				.call3(
					&JsValue::UNDEFINED,
					&text.as_str().into(),
					&within.map(JsValue::from).unwrap_or(JsValue::NULL),
					&limit.into(),
				)
				.map_err(script_error)?
				.unchecked_into::<Array>()
				.iter()
				.map(|node| node.unchecked_into::<Node>())
				.collect::<Vec<_>>()
				.xok(),
			Locator::Role { .. } => {
				bevybail!("script cannot ask for a role")
			}
		}
	}

	/// Load `url`, resolving once it has.
	async fn navigate(&self, url: &Url) -> Result {
		let url = url.to_string();
		let here = self.document()?.url().map_jserr()?;
		let page = |url: &str| url.split('#').next().map(str::to_string);
		// a fragment moves within the document, which loads nothing
		if url.contains('#') && page(&url) == page(&here) {
			return self
				.window()?
				.location()
				.set_href(&url)
				.map_err(script_error);
		}
		let Some(frame) = &self.frame else {
			bevybail!(
				"the window this runtime runs in cannot navigate to {url}, which would end the runtime"
			);
		};
		let mut loads = HtmlEventListener::<web_sys::Event>::new_with_target(
			"load",
			frame.clone(),
		);
		let closing = self.closing()?;
		frame.set_src(&url);
		let loaded = async {
			loads.next().await;
			Ok(())
		};
		let closed = async {
			closing.wait().await;
			bevybail!("the frame closed before {url} loaded")
		};
		future::or(loaded, closed).await?;
		self.document()?;
		Ok(())
	}

	/// Listens for the frame closing, which the runtime's own window never does.
	fn closing(&self) -> Result<Closing> {
		let (sender, closed) = async_channel::bounded(1);
		let removal = match self.frame.clone() {
			None => None,
			Some(frame) => {
				let Some(document) = frame.owner_document() else {
					bevybail!("the frame is in no document")
				};
				let sender = sender.clone();
				MutationListener::nodes(&document, move || {
					if !frame.is_connected() {
						sender.try_send(()).ok();
					}
				})?
				.xsome()
			}
		};
		Closing {
			closed,
			_sender: sender,
			_removal: removal,
		}
		.xok()
	}

	/// Send one step of input.
	fn act(&self, action: InputAction) -> Result {
		// the browser names a key as bevy does, but the ones that write
		let key_name = |key: Key| match key {
			Key::Character(text) => text.to_string(),
			Key::Space => " ".to_string(),
			key => format!("{key:?}"),
		};
		let (name, value) = match action {
			InputAction::MovePointer(node) => {
				("movePointer", self.node(&node)?.into())
			}
			InputAction::PressPointer => ("pressPointer", JsValue::NULL),
			InputAction::ReleasePointer => ("releasePointer", JsValue::NULL),
			InputAction::PressKey(key) => ("pressKey", key_name(key).into()),
			InputAction::ReleaseKey(key) => {
				("releaseKey", key_name(key).into())
			}
		};
		self.function(include_str!("synthetic_input.js"))?
			.call3(&JsValue::UNDEFINED, &self.input, &name.into(), &value)
			.map_err(script_error)?;
		Ok(())
	}
}

/// The closing of a page's frame, listened for while held.
struct Closing {
	closed: async_channel::Receiver<()>,
	/// Held so the wait never ends for want of a sender.
	_sender: async_channel::Sender<()>,
	_removal: Option<MutationListener>,
}

impl Closing {
	/// Resolves once the frame has closed.
	async fn wait(&self) { self.closed.recv().await.ok(); }
}

/// What a page's script threw. Its error is another realm's, which no
/// `instanceof` here knows for one.
fn script_error(thrown: JsValue) -> BevyError {
	let field = |name: &str| {
		thrown
			.is_object()
			.then(|| Reflect::get(&thrown, &name.into()).ok())
			.flatten()
			.and_then(|value| value.as_string())
	};
	match (field("name"), field("message")) {
		(Some(name), Some(message)) => {
			bevyhow!("script threw: {name}: {message}")
		}
		_ => bevyhow!(
			"script threw: {}",
			thrown.as_string().unwrap_or_else(|| format!("{thrown:?}"))
		),
	}
}

impl PageProvider for WindowPage {
	fn box_clone(&self) -> Box<dyn PageProvider> { Box::new(self.clone()) }

	fn id(&self) -> SmolStr { "window".into() }

	fn describe(&self) -> String {
		match &self.0.frame {
			Some(frame) => format!("the frame of {}", frame.src()),
			None => "this runtime's own window".to_string(),
		}
	}

	fn supports(&self, ability: PageAbility) -> bool {
		ability == PageAbility::Evaluate
	}

	fn navigate(&self, url: &Url) -> SendBoxedFuture<Result> {
		let url = url.clone();
		self.run(|this| async move { this.0.navigate(&url).await })
	}

	fn locate(
		&self,
		locator: Locator,
		within: Option<NodeRef>,
		limit: Option<u32>,
	) -> SendBoxedFuture<Result<Vec<NodeRef>>> {
		if let Locator::Role { .. } = locator {
			return BrowserError::refuse(self, PageAbility::RoleLocator);
		}
		self.run(|this| async move {
			this.0
				.locate(&locator, within.as_ref(), limit)?
				.iter()
				.map(|node| this.0.node_ref(node))
				.collect::<Vec<_>>()
				.xok()
		})
	}

	fn call(
		&self,
		realm: Realm,
		function: PageFunction,
		this: Option<NodeRef>,
		args: Vec<Value>,
	) -> SendBoxedFuture<Result<Value>> {
		if realm == Realm::Beet {
			return BrowserError::refuse(self, PageAbility::IsolatedRealm);
		}
		self.run(|page| async move {
			let this = match this {
				Some(node) => page.0.node(&node)?.into(),
				None => JsValue::UNDEFINED,
			};
			let args = page
				.0
				.function("function(json){ return JSON.parse(json); }")?
				.call1(
					&JsValue::UNDEFINED,
					&Value::List(args).to_json_string().into(),
				)
				.map_err(script_error)?
				.unchecked_into::<Array>();
			let answer = page
				.0
				.function(function.source())?
				.apply(&this, &args)
				.map_err(script_error)?;
			page.0.settle(answer).await
		})
	}

	fn evaluate(
		&self,
		realm: Realm,
		script: SmolStr,
	) -> SendBoxedFuture<Result<Value>> {
		if realm == Realm::Beet {
			return BrowserError::refuse(self, PageAbility::IsolatedRealm);
		}
		self.run(|this| async move {
			let answer = this.0.eval(&script)?;
			this.0.settle(answer).await
		})
	}

	fn input(&self, actions: Vec<InputAction>) -> SendBoxedFuture<Result> {
		self.run(|this| async move {
			for action in actions {
				this.0.act(action)?;
				// each its own task, as a person's are, so the page answers
				// one before the next
				time_ext::sleep(Duration::ZERO).await;
			}
			Ok(())
		})
	}

	fn watch(&self, locator: Locator) -> SendBoxedFuture<Result<PageChanges>> {
		if let Locator::Role { .. } = locator {
			return BrowserError::refuse(self, PageAbility::RoleLocator);
		}
		self.run(|this| async move {
			WindowWatch::start(this, locator)?.into_changes().xok()
		})
	}
}

/// One [`PageProvider::watch`].
struct WindowWatch {
	page: WindowPage,
	locator: Locator,
	/// Tells that the page may have changed, many times told once.
	ticker: async_channel::Sender<()>,
	ticks: async_channel::Receiver<()>,
	/// Of the document there now.
	_observer: MutationListener,
	/// Tells of the frame's next document.
	_loads: Option<HtmlEventHandler>,
	closing: Closing,
	watched: WatchedNodes,
	pending: VecDeque<PageChange>,
}

impl WindowWatch {
	fn start(page: WindowPage, locator: Locator) -> Result<Self> {
		// a bad locator fails here rather than in the stream
		page.0.locate(&locator, None, Some(1))?;
		let (ticker, ticks) = async_channel::bounded(1);
		let closing = page.0.closing()?;
		let tick = |ticker: &async_channel::Sender<()>| {
			let ticker = ticker.clone();
			move || {
				ticker.try_send(()).ok();
			}
		};
		// the first look is owed at once
		tick(&ticker)();
		Self {
			_observer: MutationListener::deep(
				&page.0.document()?.into(),
				tick(&ticker),
			)?,
			_loads: page.0.frame.clone().map(|frame| {
				let tick = tick(&ticker);
				HtmlEventHandler::new("load", frame, move |_| tick())
			}),
			page,
			locator,
			ticker,
			ticks,
			closing,
			watched: default(),
			pending: default(),
		}
		.xok()
	}

	/// Look at the document there now, observing it from here on.
	fn look(&mut self) -> Result {
		let document = self.page.0.document()?;
		let ticker = self.ticker.clone();
		self._observer = MutationListener::deep(&document, move || {
			ticker.try_send(()).ok();
		})?;
		let seen = self
			.page
			.0
			.locate(&self.locator, None, None)?
			.iter()
			.map(|node| {
				(
					self.page.0.node_ref(node),
					node.text_content().unwrap_or_default(),
				)
			})
			.collect();
		self.pending = self.watched.look(seen).into();
		Ok(())
	}

	fn into_changes(self) -> PageChanges {
		Box::pin(SendWrapper::new(Box::pin(stream::unfold(
			Some(self),
			|watch| async move {
				let mut watch = watch?;
				loop {
					if let Some(change) = watch.pending.pop_front() {
						return Some((Ok(change), Some(watch)));
					}
					let closed = async {
						watch.closing.wait().await;
						false
					};
					let changed = async { watch.ticks.recv().await.is_ok() };
					if !future::or(closed, changed).await {
						return None;
					}
					if let Err(err) = watch.look() {
						return Some((Err(err), None));
					}
				}
			},
		))))
	}
}
