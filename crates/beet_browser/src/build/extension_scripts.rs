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
	const BACKGROUND: &'static str = include_str!("../../static/background.js");

	/// `page.js`, a page's half, put into one as it is first asked something.
	pub fn page() -> String {
		Self::PAGE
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
					"\t{name}: {{\n\t\tbeet: (self, args) => globalThis.beet \
					 ? beet.call({source}, self, args) : \"unprepared\",\n\t\t\
					 page: {page_realm},\n\t}},\n",
					name = Value::from(function.name()).to_json_string(),
					source = function.source(),
					page_realm = Self::PAGE_REALM
						.trim_end()
						.replace("BEET_PLAIN", PageFunction::PLAIN.source())
						.replace("BEET_FUNCTION", function.source()),
				)
			})
			.collect::<String>()
			.xmap(|functions| {
				format!("{}export default {{\n{functions}}};\n", Self::HEADER)
			})
	}

	/// `background.js`, starting the runtime at `runtime`, its path less its
	/// extension, on the package `package` names.
	pub fn background(runtime: &FwdPath, package: &StoreUri) -> String {
		Self::BACKGROUND
			.replace("BEET_RUNTIME", runtime.as_str())
			.replace("BEET_PACKAGE", &package.to_string())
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
				"beet.call(function(){ return this.rows.length; }, self, args)",
			)
			.xpect_contains(
				"(function(){ return this.rows.length; }).apply(self, args)",
			)
			.xnot()
			.xpect_contains("BEET_");
		ExtensionScripts::page().xnot().xpect_contains("BEET_");
	}
}
