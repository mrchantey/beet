use crate::prelude::*;
use beet_core::prelude::*;
use bevy::input::keyboard::Key;

/// One step of a person's input, sent by [`PageProvider::input`] through the
/// browser's own input pipeline where the provider has
/// [`PageAbility::TrustedInput`]: hit-testing applies, `isTrusted` is true, and
/// focus follows the pointer.
///
/// Without it the same events are dispatched and their usual effects carried
/// out by script, `isTrusted` false. To poke the DOM regardless of visibility
/// use [`Page::evaluate`] instead.
#[derive(Debug, Clone, PartialEq)]
pub enum InputAction {
	/// Move the pointer to the center of a node, which must be in view.
	MovePointer(NodeRef),
	/// Press the pointer's primary button.
	PressPointer,
	/// Release the pointer's primary button.
	ReleasePointer,
	/// Press a key.
	PressKey(Key),
	/// Release a key.
	ReleaseKey(Key),
}

impl InputAction {
	/// Carries out one step by script, for a provider without
	/// [`PageAbility::TrustedInput`]: called with the page's input state, an
	/// object kept from one step to the next, then what
	/// [`Self::into_synthetic`] answers, the node in place of the key.
	pub const SYNTHETIC: PageFunction = PageFunction::new(
		"beet/synthetic-input",
		include_str!("synthetic_input.js"),
	);

	/// The name [`Self::SYNTHETIC`] knows this step by, then the node or the
	/// key it is of.
	pub fn into_synthetic(
		self,
	) -> (&'static str, Option<NodeRef>, Option<String>) {
		// the browser names a key as bevy does, but the ones that write
		let key_name = |key: Key| match key {
			Key::Character(text) => text.to_string(),
			Key::Space => " ".to_string(),
			key => format!("{key:?}"),
		};
		match self {
			Self::MovePointer(node) => ("movePointer", Some(node), None),
			Self::PressPointer => ("pressPointer", None, None),
			Self::ReleasePointer => ("releasePointer", None, None),
			Self::PressKey(key) => ("pressKey", None, Some(key_name(key))),
			Self::ReleaseKey(key) => ("releaseKey", None, Some(key_name(key))),
		}
	}

	/// `key` pressed and released.
	pub fn tap(key: Key) -> [Self; 2] {
		[Self::PressKey(key.clone()), Self::ReleaseKey(key)]
	}

	/// `text` typed, a tap per character.
	pub fn text(text: &str) -> impl Iterator<Item = Self> + '_ {
		text.chars().flat_map(|char| {
			Self::tap(match char {
				' ' => Key::Space,
				char => Key::Character(char.to_string().into()),
			})
		})
	}
}

impl WebElement {
	/// What the input asks of a page.
	pub(super) const INPUT_FUNCTIONS: [PageFunction; 2] =
		[Self::SCROLL_INTO_VIEW, Self::FOCUS];
	const SCROLL_INTO_VIEW: PageFunction = PageFunction::new(
		"beet/scroll-into-view",
		"function(){ this.scrollIntoView({block: 'center', inline: 'center', behavior: 'instant'}); }",
	);
	const FOCUS: PageFunction =
		PageFunction::new("beet/focus", "function(){ this.focus(); }");

	/// Click the element's center. Hit-testing applies: a covered or invisible
	/// element does not receive the click.
	pub async fn click(&self) -> Result {
		self.point_at().await?;
		self.press_pointer().await
	}

	/// Move the pointer to the element's center, which does nothing yet.
	async fn point_at(&self) -> Result {
		// a pointer cannot reach what is out of view
		self.read(Self::SCROLL_INTO_VIEW, default()).await?;
		self.input(vec![InputAction::MovePointer(self.node().clone())])
			.await
	}

	/// Press and release the pointer where it is.
	async fn press_pointer(&self) -> Result {
		self.input(vec![InputAction::PressPointer, InputAction::ReleasePointer])
			.await
	}

	/// Focus the element as a page script does (`focus()`): the `focusin`
	/// without the click, for a control whose trusted click opens a native
	/// popup no key action reaches in a headless browser (a `<select>`), so
	/// the keys that follow land on the control closed.
	pub async fn focus(&self) -> Result {
		self.read(Self::FOCUS, default()).await?;
		Ok(())
	}

	/// Press a key on the element, [focused](Self::focus) first.
	pub async fn press(&self, key: Key) -> Result {
		self.focus().await?;
		self.input(InputAction::tap(key).into()).await
	}

	/// Focus the element with a click, move the caret to the end and type
	/// `text` as key events, character by character: an append, wherever in the
	/// existing text the click landed.
	pub async fn type_text(&self, text: &str) -> Result {
		self.click().await?;
		let actions = InputAction::tap(Key::End)
			.into_iter()
			.chain(InputAction::text(text))
			.collect();
		self.input(actions).await
	}

	/// [`type_text`](Self::type_text) for a [`Secret`]: the value reaches the
	/// page as key events and nothing else, and an error from the
	/// driver is scrubbed of it before it surfaces. Two things stay the
	/// caller's: a driver's log, which writes every command's params at its
	/// `Info` and above, so one that types a secret keeps the default `Warn`;
	/// and the page, which sees what any user types.
	#[cfg(feature = "vault")]
	pub async fn type_secret(&self, secret: &Secret) -> Result<()> {
		let value = secret.value.expose();
		self.type_text(value).await.map_err(|err| {
			let text = err.to_string();
			let text = match value.is_empty() {
				true => text,
				false => text.replace(value, "<redacted>"),
			};
			bevyhow!("typing `{}` failed: {text}", secret.name)
		})
	}

	/// Choose the option of a `<select>` whose label starts with `prefix`,
	/// through the browser's own type-ahead: the select [focused](Self::focus)
	/// closed and the prefix typed as keys, so `input` and `change` fire as they
	/// do for a keyboard user. The search starts at the chosen option and wraps,
	/// the first label matching the whole prefix winning, so name enough of it to
	/// be unique; a prefix typed within a second of the last continues it rather
	/// than starting over.
	pub async fn type_ahead(&self, prefix: &str) -> Result {
		self.focus().await?;
		self.input(InputAction::text(prefix).collect()).await
	}

	/// Send `actions` to the element's page.
	async fn input(&self, actions: Vec<InputAction>) -> Result {
		self.page().provider().input(actions).await
	}
}

impl Page {
	/// Press a key on the focused element, ie `page.press(Key::Enter)` or
	/// `page.press(Key::Character("a".into()))`.
	pub async fn press(&self, key: Key) -> Result {
		self.provider().input(InputAction::tap(key).into()).await
	}

	/// Find the first match and click it, looking again until the pointer is on
	/// it: a render between the two replaces the node, so each retry starts from
	/// a fresh find. Bounded by [`Page::timeout`].
	///
	/// It is pressed once whatever comes of that, since a press that failed may
	/// still have done what it does, ie sent a message.
	///
	/// Open-coded rather than through `poll_ext` for the same `Send`-inference
	/// reason as [`Page::try_find`], and this one is load-bearing downstream:
	/// routing it through [`poll_ext::poll_result_async_with`] was tried and
	/// reverted, because the `async ||` probe's higher-ranked environment
	/// lifetime stops the future being provably `Send`, which a caller boxing
	/// a click chain as `dyn Future + Send` depends on.
	pub async fn click(&self, locator: impl Into<Locator>) -> Result {
		let locator = locator.into();
		let clock = OwnClock::start();
		loop {
			let expired = clock.elapsed() >= self.timeout();
			let located = self.poll_for(&locator, None).await?;
			match located.point_at().await {
				Ok(()) => return located.press_pointer().await,
				Err(err) if expired => return Err(err),
				Err(_) => time_ext::sleep(poll_ext::DEFAULT_INTERVAL).await,
			}
		}
	}

	/// [`Self::click`] by exact rendered text instead of a css selector.
	pub async fn click_text(&self, text: &str) -> Result {
		self.click(Locator::text(text)).await
	}
}

/// A click chain must stay boxable as a `Send` future: a caller driving a
/// login flow boxes one as `Box<dyn Future + Send>`, and an `async ||` probe
/// anywhere under [`Page::click`] makes that future no longer provably `Send`,
/// failing at the coercion here rather than inside the probe. Never called;
/// it exists so the coercion is type-checked on every build.
#[allow(dead_code)]
fn click_future_stays_send<'a>(
	page: &'a Page,
	selector: &'a str,
) -> core::pin::Pin<
	Box<dyn core::future::Future<Output = Result<()>> + Send + 'a>,
> {
	Box::pin(async move { page.click(selector).await })
}
