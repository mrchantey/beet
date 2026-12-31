//! [`ThinPage`]: where a page's head marks it for a thin runtime.
use crate::prelude::VouchedScript;
use beet_core::prelude::*;

/// Marks a page whose package ships a
/// [`ThinWebRuntime`](super::ThinWebRuntime) and which needs one
/// ([`RuntimeNeed::thin`]): what the page says of itself, for the html
/// renderer to complete with its [`PageTable`](super::PageTable) once it knows
/// where each node stands.
///
/// Renders as the last children of the head, so no other node of it moves, or
/// the last of a page with none: the scripts booting a full runtime, as soon
/// as the page turns out to need one, then the table and what serves it.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component)]
pub struct ThinPage {
	/// What the documents of the page need. A full runtime's part is raised by
	/// what the render finds a thin one cannot serve, unless
	/// [`placed`](Self::placed).
	pub need: RuntimeNeed,
	/// Whether the page's author placed the policy a full runtime boots by.
	pub placed: bool,
	/// The address of the thin runtime's own file
	/// ([`ThinWebRuntime::body`](super::ThinWebRuntime::body)).
	pub src: SmolStr,
	/// The scripts booting a full runtime, `None` where the package ships none
	/// for the browser.
	pub loader: Option<PageLoader>,
	/// Where a tab keeps its user's records.
	pub store: Option<EntryUserStore>,
	/// The row naming the package its user's records follow.
	pub upstream: Option<Value>,
	/// The address of the document a script is run in.
	pub sandbox: SmolStr,
}

/// The scripts booting a page's full runtime, composed for the policy it
/// boots by.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PageLoader {
	/// The launch it boots with ([`BootstrapConfig::to_script`]), `None` where
	/// the page names none.
	pub bootstrap: Option<String>,
	/// The body of the module script that boots it.
	pub module: String,
}

/// A `<script>` beet writes into a page, its text never escaped.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PageScriptElement {
	/// Its `type`, `None` for a classic script.
	pub r#type: Option<&'static str>,
	/// Its address, `None` for an inline one.
	pub src: Option<SmolStr>,
	/// Its text.
	pub text: String,
	/// The program of a script this one writes into the page.
	pub written: Option<String>,
}

impl ThinPage {
	/// The `type` of a module script.
	const MODULE: &'static str = "module";
	/// The refusal of a page a full runtime serves whose package ships none.
	const NO_RUNTIME: &'static str = "this page holds what only a full runtime \
		serves, and its package ships none for the browser: \
		`<Runtime platform=\"browser\"/>` under its `<Package>`";

	/// The page of the world just rendered as `nodes`, `None` where nothing
	/// rendered is marked.
	pub(crate) fn of_render(
		world: &World,
		nodes: &super::PageNodes,
	) -> Option<Self> {
		nodes
			.walked()
			.iter()
			.find_map(|entity| world.get::<Self>(*entity))
			.cloned()
	}

	/// What this page renders as, `nodes` where its own were written and
	/// `shortcuts` whether an element of it claims a key.
	///
	/// ## Errors
	/// Errors where the page needs a full runtime and its package ships none.
	#[cfg(feature = "thin")]
	pub(crate) fn scripts(
		self,
		world: &mut World,
		nodes: &super::PageNodes,
		inline_classes: &HashMap<Entity, ClassName>,
		shortcuts: bool,
	) -> Result<Vec<PageScriptElement>> {
		use super::PageTable;
		use super::ThinWebRuntime;
		use crate::prelude::*;
		let (table, needs_full) =
			PageTable::of_page(world, &self, nodes, inline_classes)?;
		let boot = match needs_full && !self.placed {
			true => self.need.boot(),
			false => self.need.full,
		};
		let table =
			(!table.is_empty()).then(|| table.to_script()).transpose()?;
		let is_thin = table.is_some() && !needs_full;
		let loader = match (self.loader, boot, &table) {
			// nothing to boot for
			(_, BootPolicy::Never, None) => None,
			(Some(loader), ..) => Some(loader),
			(None, BootPolicy::Never, _) => None,
			(None, ..) => bevybail!("{}", Self::NO_RUNTIME),
		};
		// a page with no full runtime holds its events for a thin one, and
		// answers its keys, all the same
		let queue = (loader.is_none() && (table.is_some() || shortcuts))
			.then(|| PreBoot::script(boot, None, is_thin, shortcuts))
			.map(PageScriptElement::classic);
		loader
			.map(|loader| loader.scripts(boot, is_thin, shortcuts))
			.unwrap_or_default()
			.into_iter()
			.chain(queue)
			.chain(table.into_iter().flat_map(|table| {
				[
					PageScriptElement {
						r#type: Some(PageTable::SCRIPT_TYPE),
						text: table,
						..default()
					},
					PageScriptElement::classic(ThinWebRuntime::head().into()),
					PageScriptElement {
						r#type: Some(Self::MODULE),
						src: Some(self.src.clone()),
						..default()
					},
				]
			}))
			.collect::<Vec<_>>()
			.xok()
	}

	/// What this page renders as in a build serving no thin runtime: the
	/// scripts booting a full one for the whole of what it needs.
	///
	/// ## Errors
	/// Errors where the page needs a runtime and its package ships none.
	#[cfg(not(feature = "thin"))]
	pub(crate) fn scripts(self) -> Result<Vec<PageScriptElement>> {
		let boot = self.need.boot();
		match (self.loader, boot) {
			(_, BootPolicy::Never) => Vec::new(),
			(Some(loader), _) => loader.scripts(boot, false, false),
			(None, _) => bevybail!("{}", Self::NO_RUNTIME),
		}
		.xok()
	}
}

impl PageScriptElement {
	/// A classic inline script.
	#[cfg(feature = "thin")]
	fn classic(text: String) -> Self { Self { text, ..default() } }

	/// The element as html.
	pub fn to_html(&self) -> String {
		let mut html = String::from("<script");
		for (key, value) in
			[("type", self.r#type), ("src", self.src.as_deref())]
		{
			if let Some(value) = value {
				html.push_str(&format!(
					" {key}=\"{}\"",
					html_ext::escape_attribute(value)
				));
			}
		}
		html.push('>');
		html.push_str(&self.text);
		html.push_str("</script>");
		html
	}

	/// What of it a browser runs from the page itself, `None` where it is a file,
	/// run by its address, or data.
	pub(crate) fn vouched(&self) -> Option<VouchedScript> {
		if self.src.is_some()
			|| !html_ext::script_type_runs(self.r#type.unwrap_or_default())
		{
			return None;
		}
		let script = VouchedScript::new(&self.text);
		match &self.written {
			Some(written) => script.with_written(written),
			None => script,
		}
		.xsome()
	}
}

impl PageLoader {
	/// [`scripts`](Self::scripts) as the elements of a page.
	#[cfg(feature = "template")]
	pub fn into_snippet(self, boot: BootPolicy) -> Snippet {
		use crate::prelude::*;
		let awaits = (boot == BootPolicy::Immediate).then_some(AwaitsRuntime);
		let scripts = self
			.scripts(boot, false, false)
			.into_iter()
			.map(|script| (script.vouched(), script))
			.map(|(vouched, script)| match script.r#type {
				Some(r#type) => rsx! {
					<script {awaits} {vouched} type=r#type>{script.text}</script>
				},
				None => rsx! {
					<script {awaits} {vouched}>{script.text}</script>
				},
			})
			.collect::<Vec<_>>();
		rsx! { {scripts} }
	}

	/// The scripts of a page booting by `boot`, in order: the pre-boot queue
	/// ([`PreBoot`](crate::prelude::PreBoot)), the launch, then the loader,
	/// which the queue holds until someone asks for it unless `boot` is at
	/// once. `is_thin` and `shortcuts` are as [`PreBoot::script`] takes them.
	pub fn scripts(
		self,
		boot: BootPolicy,
		is_thin: bool,
		shortcuts: bool,
	) -> Vec<PageScriptElement> {
		use crate::prelude::*;
		let pre_boot =
			PreBoot::script(boot, Some(&self.module), is_thin, shortcuts);
		let (module, written) = match boot {
			BootPolicy::Immediate => (Some(self.module), None),
			_ => (None, Some(self.module)),
		};
		let typed = |r#type, text| PageScriptElement {
			r#type: Some(r#type),
			text,
			..default()
		};
		[
			Some(PageScriptElement {
				text: pre_boot,
				written,
				..default()
			}),
			self.bootstrap
				.map(|launch| typed(BootstrapConfig::SCRIPT_TYPE, launch)),
			module.map(|module| typed(ThinPage::MODULE, module)),
		]
		.into_iter()
		.flatten()
		.collect()
	}
}
