use crate::prelude::*;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;

/// A JavaScript function a page may be asked to run, a constant beside its
/// caller.
///
/// Declared rather than sent as text, since a browser extension may run only
/// what it was published with: its build writes each declared function into the
/// extension, and a call names one. A provider driving the browser from outside
/// sends the [`source`](Self::source).
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// const ROW_COUNT: PageFunction = PageFunction::new(
/// 	"garden/row-count",
/// 	"function(){ return this.rows.length; }",
/// );
/// // held for a provider that runs no other
/// App::new().install(ROW_COUNT);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PageFunction {
	name: &'static str,
	source: &'static str,
}

impl PageFunction {
	/// Flattens what a script answered into json text, whatever is not plain
	/// data becoming null, for a provider whose browser does not.
	pub const PLAIN: Self = Self::new(
		"beet/plain",
		"function(answer){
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
	}",
	);

	/// The function `source` is, a `function` expression, called `name`: its
	/// owner then what it does, ie `beet/title`, one name to one source.
	pub const fn new(name: &'static str, source: &'static str) -> Self {
		Self { name, source }
	}

	/// What a provider holding the function calls it by.
	pub const fn name(&self) -> &'static str { self.name }

	/// The `function` expression.
	pub const fn source(&self) -> &'static str { self.source }
}

/// Declares the function to the providers holding every one they call
/// ([`PageFunctions`]).
///
/// ## Panics
/// Panics where another function has its name.
impl Installer for PageFunction {
	fn install(self, app: &mut App) {
		app.world_mut()
			.get_resource_or_init::<PageFunctions>()
			.declare(self)
			.unwrap_or_else(|err| panic!("{err}"));
	}
}

/// Every [`PageFunction`] this runtime's plugins declare, which a browser
/// extension's build writes into it: Beet's own by [`PagePlugin`], an adapter's
/// by its own plugin, `app.install(ROW_COUNT)`.
#[derive(Debug, Default, Clone, Resource)]
pub struct PageFunctions(BTreeMap<&'static str, PageFunction>);

impl PageFunctions {
	/// Declare `function`, again to no effect.
	///
	/// ## Errors
	/// Errors where another function has its name.
	pub fn declare(&mut self, function: PageFunction) -> Result<&mut Self> {
		let held = *self.0.entry(function.name()).or_insert(function);
		if held != function {
			bevybail!("two page functions are called `{function}`");
		}
		self.xok()
	}

	/// The functions, by name.
	pub fn iter(&self) -> impl Iterator<Item = &PageFunction> {
		self.0.values()
	}
}

/// Declares the functions Beet's own handles call, so a runtime working pages
/// from inside a browser holds them.
#[derive(Default)]
pub struct PagePlugin;

impl Plugin for PagePlugin {
	fn build(&self, app: &mut App) {
		for function in WebElement::FUNCTIONS
			.into_iter()
			.chain(WebElement::INPUT_FUNCTIONS)
			.chain(Page::FUNCTIONS)
			.chain(OutlineItem::FUNCTIONS)
		{
			app.install(function);
		}
		#[cfg(any(test, feature = "testing"))]
		for function in page_test::FUNCTIONS {
			app.install(function);
		}
	}
}

impl core::fmt::Display for PageFunction {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(self.name)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn holds_one_function_a_name() {
		let mut functions = PageFunctions::default();
		let rows = PageFunction::new("garden/rows", "function(){ return 1; }");
		functions
			.declare(rows)
			.unwrap()
			.declare(rows)
			.unwrap()
			.declare(PageFunction::new("garden/rows", "function(){}"))
			.unwrap_err()
			.to_string()
			.xpect_contains("garden/rows");
		functions.iter().count().xpect_eq(1);
	}
}
