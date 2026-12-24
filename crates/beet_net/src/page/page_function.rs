/// A JavaScript function a page may be asked to run, a constant beside its
/// caller.
///
/// Declared rather than sent as text, since a browser extension may run only
/// what it was published with: its build writes each declared function into the
/// extension, and a call names one. A provider driving the browser from outside
/// sends the [`source`](Self::source).
///
/// ```
/// # use beet_net::prelude::*;
/// const ROW_COUNT: PageFunction = PageFunction::new(
/// 	"garden/row-count",
/// 	"function(){ return this.rows.length; }",
/// );
/// assert_eq!(ROW_COUNT.name(), "garden/row-count");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PageFunction {
	name: &'static str,
	source: &'static str,
}

impl PageFunction {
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

impl core::fmt::Display for PageFunction {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(self.name)
	}
}
