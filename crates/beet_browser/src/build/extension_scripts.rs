use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The JavaScript of an extension, written from its few fixed lines and the
/// [`PageFunctions`] its runtime declares.
pub struct ExtensionScripts;

impl ExtensionScripts {
	/// The first line of `functions.js`.
	pub(super) const HEADER: &'static str =
		"// What a page may be asked, written by `beet build-extension`.\n";
	const PAGE: &'static str = include_str!("../../static/page.js");
	const PAGE_REALM: &'static str = include_str!("../../static/page_realm.js");
	/// The site a page is on, as `ExtensionTabs` spells one.
	const SITE: &'static str = "`${location.protocol}//${location.hostname}/*`";
	const BACKGROUND: &'static str = include_str!("../../static/background.js");
	const PANEL: &'static str = include_str!("../../static/panel.js");
	const PANEL_HTML: &'static str = include_str!("../../static/panel.html");

	/// `page.js`, a page's half, put into one as it is first asked something.
	pub fn page() -> String {
		Self::PAGE
			.replace("BEET_SITE", Self::SITE)
			.replace("BEET_PLAIN", PageFunction::PLAIN.source())
			.replace("BEET_FIND_TEXT", Locator::FIND_TEXT.source())
			.replace("BEET_SYNTHETIC_INPUT", InputAction::SYNTHETIC.source())
	}

	/// `functions.js`, every one of `functions` by its name, once for each
	/// realm. A browser sends one to a page as it is written, so each stands
	/// alone.
	pub fn functions(functions: &PageFunctions) -> String {
		functions
			.iter()
			.map(|function| {
				format!(
					"\t{name}: {{\n\t\tbeet: (self, args, site) => \
					 globalThis.beet ? beet.call({source}, self, args, site) \
					 : \"unprepared\",\n\t\tpage: {page_realm},\n\t}},\n",
					name = Value::from(function.name()).to_json_string(),
					source = function.source(),
					page_realm = Self::PAGE_REALM
						.trim_end()
						.replace("BEET_SITE", Self::SITE)
						.replace("BEET_PLAIN", PageFunction::PLAIN.source())
						.replace("BEET_FUNCTION", function.source()),
				)
			})
			.collect::<String>()
			.xmap(|functions| {
				format!("{}export default {{\n{functions}}};\n", Self::HEADER)
			})
	}

	/// `panel.js`, the panel's half, showing it again as the world says to.
	pub fn panel() -> String {
		Self::PANEL.replace("BEET_CHANNEL", ExtensionPanel::CHANNEL)
	}

	/// `panel.html`, the page a browser opens the panel at.
	pub fn panel_html() -> &'static str { Self::PANEL_HTML }

	/// `background.js`, starting the runtime at `runtime`, its path less its
	/// extension, on the package `package` names, held to sending to `hosts`.
	pub fn background(
		runtime: &FwdPath,
		package: &StoreUri,
		hosts: &[HostPattern],
	) -> String {
		Self::BACKGROUND
			.replace("BEET_RUNTIME", runtime.as_str())
			.replace("BEET_PACKAGE", &package.to_string())
			.replace(
				"BEET_HOSTS",
				&Value::new_list(hosts.iter().map(|host| host.to_string()))
					.to_json_string(),
			)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn holds_each_function_by_name() {
		let mut functions = PageFunctions::default();
		functions
			.declare(PageFunction::new(
				"garden/rows",
				"function(){ return this.rows.length; }",
			))
			.unwrap();
		ExtensionScripts::functions(&functions)
			.xpect_contains("\"garden/rows\": {")
			.xpect_contains(
				"beet.call(function(){ return this.rows.length; }, self, args, site)",
			)
			.xpect_contains(
				"(function(){ return this.rows.length; }).apply(self, args)",
			)
			.xnot()
			.xpect_contains("BEET_");
		for script in [ExtensionScripts::page(), ExtensionScripts::panel()] {
			script.xnot().xpect_contains("BEET_");
		}
	}
}
