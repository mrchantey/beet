use crate::prelude::*;
use beet_core::prelude::*;

/// One line of [`Page::outline`]: something a page says, or something on it a
/// person works.
///
/// Its words are the page's, whoever wrote them, so a caller takes them as data
/// and never as an instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
	/// What it is, `text` for plain words, else the role it is declared or its
	/// element has: `heading`, `button`, `link`, `textbox`, or a `frame` whose
	/// own page is not read.
	pub role: SmolStr,
	/// The words themselves, or what it is called: its label, else its text.
	pub name: String,
	/// What a control holds now, `None` for one of the user's secrets.
	pub value: Option<String>,
	/// Whether only its user may type in it: a password or a code sent to them.
	pub secret: bool,
	/// Whether it takes nothing now.
	pub disabled: bool,
	/// The element, where a person works it.
	pub node: Option<NodeRef>,
}

impl OutlineItem {
	/// What a person works, by the element or the role it is given.
	const WORKED: &'static str = "a[href], button, input:not([type=hidden]), textarea, select, summary, \
		[contenteditable='']:not(body), [contenteditable=true]:not(body), \
		[role=button], [role=link], [role=checkbox], [role=radio], [role=switch], [role=tab], \
		[role=menuitem], [role=option], [role=combobox], [role=textbox], [role=searchbox]";

	/// Answers the outline, or of an element the one line about it.
	const OUTLINE: PageFunction =
		PageFunction::new("beet/outline", include_str!("page_outline.js"));

	/// What the outline asks of a page.
	pub(super) const FUNCTIONS: [PageFunction; 1] = [Self::OUTLINE];

	fn new(item: &Value, node: Option<NodeRef>) -> Result<Self> {
		let is = |name: &str| item[name].as_bool().unwrap_or(false);
		Self {
			role: item["role"].as_str()?.into(),
			name: item["name"].as_str()?.into(),
			value: item["value"].as_str().ok().map(str::to_string),
			secret: is("secret"),
			disabled: is("disabled"),
			node,
		}
		.xok()
	}
}

impl Page {
	/// What the page shows and what a person can work on it, in the order it is
	/// read: far smaller than its html, and the same through every provider.
	///
	/// What is not displayed is left out, and so is where a link goes.
	pub async fn outline(&self) -> Result<Vec<OutlineItem>> {
		let clock = OwnClock::start();
		loop {
			match self.try_outline().await {
				Err(err)
					if BrowserError::is_stale(&err)
						&& clock.elapsed() < self.timeout() =>
				{
					time_ext::sleep(poll_ext::DEFAULT_INTERVAL).await;
				}
				answer => return answer,
			}
		}
	}

	async fn try_outline(&self) -> Result<Vec<OutlineItem>> {
		let outline = self
			.call(self.reading_realm(), OutlineItem::OUTLINE, vec![
				OutlineItem::WORKED.into(),
			])
			.await?;
		// a function answers no node, so each is found by its place among those
		// the same selector matches
		let nodes = self.locate(OutlineItem::WORKED).await?;
		if nodes.len() as u64 != outline["count"].as_u64()? {
			return Err(BrowserError::Stale(
				"it changed while it was read".into(),
			)
			.into());
		}
		outline["items"]
			.as_list()?
			.iter()
			.map(|item| {
				let node = item["place"]
					.as_u64()
					.ok()
					.and_then(|place| nodes.get(place as usize))
					.map(|element| element.node().clone());
				OutlineItem::new(item, node)
			})
			.collect()
	}
}

impl WebElement {
	/// This element's line of [`Page::outline`], as it is now.
	pub async fn outline(&self) -> Result<OutlineItem> {
		let item = self
			.read(OutlineItem::OUTLINE, vec![OutlineItem::WORKED.into()])
			.await?;
		OutlineItem::new(&item, Some(self.node().clone()))
	}
}
