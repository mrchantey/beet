//! [`ThinPage`]: where a page's head marks it for a thin runtime.
use beet_core::prelude::*;

/// Marks a page whose package ships a
/// [`ThinWebRuntime`](super::ThinWebRuntime) and which needs one
/// ([`RuntimeNeed::thin`]): what the page says of itself, for the html
/// renderer to complete with its [`PageTable`](super::PageTable) once it knows
/// where each node stands.
///
/// Renders as the last children of the head, so no other node of it moves, or
/// the last of a page with none: the scripts booting a full runtime, as soon
/// as the page turns out to need one, then the table.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component)]
pub struct ThinPage {
	/// What the documents of the page need. A full runtime's part is raised by
	/// what the render finds a thin one cannot serve, unless
	/// [`placed`](Self::placed).
	pub need: RuntimeNeed,
	/// Whether the page's author placed the policy a full runtime boots by.
	pub placed: bool,
	/// The scripts booting a full runtime, `None` where the package ships none
	/// for the browser.
	pub loader: Option<PageLoader>,
	/// Where a tab keeps its user's records.
	pub store: Option<EntryUserStore>,
	/// The row naming the package its user's records follow.
	pub upstream: Option<Value>,
	/// The address of the document a script is run in.
	pub sandbox: Option<SmolStr>,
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

/// A `<script>` of a page, its text never escaped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageScriptElement {
	/// Its `type`, `None` for a classic script.
	pub r#type: Option<&'static str>,
	/// Its text.
	pub text: String,
}

impl ThinPage {
	/// The page of the world just rendered as `nodes`, `None` where nothing
	/// rendered is marked.
	#[cfg(all(feature = "json", feature = "action"))]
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

	/// What this page renders as, `nodes` where its own were written.
	///
	/// ## Errors
	/// Errors where the page needs a full runtime and its package ships none.
	#[cfg(all(feature = "json", feature = "action"))]
	pub(crate) fn scripts(
		self,
		world: &mut World,
		nodes: &super::PageNodes,
		inline_classes: &HashMap<Entity, ClassName>,
	) -> Result<Vec<PageScriptElement>> {
		use super::PageTable;
		let (table, needs_full) =
			PageTable::of_page(world, &self, nodes, inline_classes)?;
		let boot = match needs_full && !self.placed {
			true => self.need.boot(),
			false => self.need.full,
		};
		let table = (!table.is_empty())
			.then(|| {
				PageScriptElement {
					r#type: Some(PageTable::SCRIPT_TYPE),
					text: table.to_script()?,
				}
				.xok::<BevyError>()
			})
			.transpose()?;
		let loader = match (self.loader, boot, &table) {
			// nothing to boot for
			(_, BootPolicy::Never, None) => None,
			(Some(loader), ..) => Some(loader),
			(None, BootPolicy::Never, _) => None,
			(None, ..) => bevybail!(
				"this page holds what only a full runtime serves, and its \
				 package ships none for the browser: \
				 `<Runtime platform=\"browser\"/>` under its `<Package>`"
			),
		};
		loader
			.map(|loader| loader.scripts(boot))
			.unwrap_or_default()
			.into_iter()
			.chain(table)
			.collect::<Vec<_>>()
			.xok()
	}
}

impl PageScriptElement {
	/// The element as html.
	pub fn to_html(&self) -> String {
		match self.r#type {
			Some(r#type) => {
				format!("<script type=\"{type}\">{}</script>", self.text)
			}
			None => format!("<script>{}</script>", self.text),
		}
	}
}

impl PageLoader {
	/// [`scripts`](Self::scripts) as the elements of a page.
	#[cfg(feature = "template")]
	pub fn into_snippet(self, boot: BootPolicy) -> Snippet {
		use crate::prelude::*;
		let scripts = self
			.scripts(boot)
			.into_iter()
			.map(|script| match script.r#type {
				Some(r#type) => {
					rsx! { <script type=r#type>{script.text}</script> }
				}
				None => rsx! { <script>{script.text}</script> },
			})
			.collect::<Vec<_>>();
		rsx! { {scripts} }
	}

	/// The scripts of a page booting by `boot`, in order: the pre-boot queue
	/// ([`PreBoot`](crate::prelude::PreBoot)), the launch, then the loader,
	/// which the queue holds until someone asks for it unless `boot` is at
	/// once.
	pub fn scripts(self, boot: BootPolicy) -> Vec<PageScriptElement> {
		use crate::prelude::PreBoot;
		let (pre_boot, module) = match boot {
			BootPolicy::Immediate => (PreBoot::script(None), Some(self.module)),
			_ => (PreBoot::script(Some(&self.module)), None),
		};
		[
			Some((None, pre_boot)),
			self.bootstrap
				.map(|launch| (Some(BootstrapConfig::SCRIPT_TYPE), launch)),
			module.map(|module| (Some("module"), module)),
		]
		.into_iter()
		.flatten()
		.map(|(r#type, text)| PageScriptElement { r#type, text })
		.collect()
	}
}
