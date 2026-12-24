//! [`ScriptBody`]: what an authored script is evaluated as.
use beet_core::prelude::*;

/// Composes the source a script runs as from the body its author wrote, the
/// one rule for every kind of script and every backend.
///
/// Text alone, needing no engine: a page rendered where none is compiled in
/// hands a tab the same source a runtime would have run.
pub struct ScriptBody;

impl ScriptBody {
	/// The authored body as a JavaScript statement list.
	///
	/// A body whose trimmed source starts with `{` is a block and is taken
	/// verbatim; any other body is an expression, and becomes `return (..)`.
	/// That is an arrow function's rule, which is the point: the contract is one
	/// every JavaScript author already holds, not a beet invention, and it needs
	/// no second parse to apply.
	///
	/// A host that binds names for the body to use ([`event`](Self::event))
	/// composes its own prelude around the result, and applies the rule through
	/// here rather than reimplementing it.
	///
	/// ```
	/// # use beet_action::prelude::*;
	/// assert_eq!(ScriptBody::statements("1 + 1"), "return (1 + 1\n);");
	/// assert_eq!(ScriptBody::statements("{ return 2 }"), "{ return 2 }");
	/// ```
	pub fn statements(content: &str) -> String {
		match content.trim_start().starts_with('{') {
			true => content.to_string(),
			// the newline before the closer keeps a body ending in a `//`
			// comment from swallowing it
			false => format!("return ({content}\n);"),
		}
	}

	/// Wrap a script body so its top-level `await` is legal.
	///
	/// Every backend evaluates a script as an expression, not a module, so a bare
	/// `await world.spawn(..)` is a syntax error. Wrapping the body in an async
	/// IIFE once, here, is what makes every script an async *function body*: the
	/// embedded engine settles the promise it returns and the host runner awaits
	/// it, and both receive character-identical source. Doing it per backend is
	/// exactly the drift the one-eval-path design forbids.
	///
	/// The async function is also what makes an expression body need no `await`
	/// of its own: returning a promise from an async function adopts it, so the
	/// value the host awaits is already the resolved one.
	pub fn wrap(content: &str) -> String {
		format!("(async () => {{\n{}\n}})()", Self::statements(content))
	}

	/// The body of a script answering an event: the host's own bindings, then
	/// the authored body through [`statements`](Self::statements).
	///
	/// `target` is the event-target entity, bound as an ordinary lexical `const`:
	/// `world.entity(id)` is the JS face of an [`AsyncEntity`], so
	/// `target.get_field`/`set_field`/`with_field` resolve through the same
	/// ancestor-document walk and [`FieldScope`] prefix a display binding reads
	/// through, which is what stops a handler ever naming a document.
	///
	/// The prelude makes the composed source a block, so the authored body has to
	/// carry its own `return` only where its *own* shape is a block. An expression
	/// body needs neither `return` nor `await`, which is why the counter is one
	/// line: `bx:event:click="target.with_field('count', count => count + 1)"`
	/// becomes `return (..)` inside an async function, whose promise the run
	/// adopts, so the write is awaited and its errors reported rather than left
	/// floating.
	pub fn event(content: &str) -> String {
		format!(
			"{{\nconst target = world.entity(input.target);\n{}\n}}",
			Self::statements(content)
		)
	}
}
