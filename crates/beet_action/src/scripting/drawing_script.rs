use crate::prelude::*;
use beet_core::prelude::*;
use std::collections::BTreeMap;

/// A drawing script: a pure [`Script`] turning a value into a picture or the
/// files of one, the contract every consumer of a drawing shares.
///
/// The source is a classic script, no `import` or `export`, defining one
/// global, so a page may also load the very same file with `<script src>`.
/// Each drawing calls `call`, an expression naming a function of that global
/// (`BeetLogo.svg`), with one argument:
///
/// ```js
/// input = { props, fills, ...resources }
/// ```
///
/// `props` is the value being drawn, ie the props of the document a picture
/// sits in, `fills` how its colors are written ([`DrawingFills`]), and each resource the consumer hands it sits beside `props` under
/// the name it was declared by, serialized as the consumer's scope holds it
/// ([`ReflectName::read_scoped`]), ie `input.ThemeTones.primary[40]` in the
/// theme of the subtree the declaration sits in. The
/// call answers text, an svg, or an object of file path to text
/// ([`Drawing`]). It declares no knobs, holds no defaults the caller cannot
/// see and touches no DOM, and it runs with no `world` bridge, so a drawing
/// depends on its input and nothing else.
///
/// `ScriptDerivation` writes the files a drawing answers into a store, and
/// `ScriptPicture` shows the svg one answers, both through [`Self::draw`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrawingScript {
	/// The classic script defining the global `call` names.
	source: String,
	/// The function the script answers with, called with the input.
	call: SmolStr,
}

/// How a drawing writes a color it takes from a theme tone, an invocation
/// input beside its `props`, never one of them: the same props drawn either
/// way are the same picture.
///
/// Serializes as `"literal"` or `"variables"`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum DrawingFills {
	/// The tone's hex, so the file shows the same wherever it goes: an
	/// `<img>`, an icon, a raster, another site.
	#[default]
	Literal,
	/// The tone's css variable with its hex as the fallback,
	/// `var(--org-beet-ui-themeTones-primary-40,#006C4F)`, so a drawing placed inline in a page
	/// follows the tones the page declares, and shows the literal wherever
	/// none is declared.
	Variables,
}

impl DrawingFills {
	/// The name a drawing reads, `literal` or `variables`.
	pub fn name(&self) -> &'static str {
		match self {
			Self::Literal => "literal",
			Self::Variables => "variables",
		}
	}
}

/// What a [`DrawingScript`] answers: text, or files by path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Drawing {
	/// One text, ie an svg.
	Text(String),
	/// Each file's text by its path, relative to wherever the consumer writes
	/// them.
	Files(BTreeMap<FwdPath, String>),
}

impl DrawingScript {
	/// The script `source`, drawing by calling `call`.
	pub fn new(source: impl Into<String>, call: impl Into<SmolStr>) -> Self {
		Self {
			source: source.into(),
			call: call.into(),
		}
	}

	/// The input a drawing is called with, `{ props, fills, ...resources }`.
	///
	/// # Errors
	/// Errors when a resource is named `props` or `fills`, which would hide an
	/// input of the drawing's own.
	pub fn input(
		props: Value,
		fills: DrawingFills,
		resources: impl IntoIterator<Item = (ReflectName, Value)>,
	) -> Result<Value> {
		let mut input =
			Map::new([("props", props), ("fills", Value::str(fills.name()))]);
		for (name, value) in resources {
			if matches!(name.as_str(), "props" | "fills") {
				bevybail!(
					"a drawing's input holds its own `props` and `fills`, so no resource may be named `{name}`"
				);
			}
			input.insert(SmolStr::from(name), value);
		}
		Value::Map(input).xok()
	}

	/// Draw `input`, built by [`Self::input`], with no `world` bridge.
	///
	/// # Errors
	/// Errors when the script fails to evaluate, or answers neither text nor
	/// an object of file path to text.
	pub async fn draw(
		&self,
		input: Value,
		world: AsyncWorld,
	) -> Result<Drawing> {
		let body =
			format!("{{\n{}\nreturn {}(input);\n}}", self.source, self.call);
		let config = ScriptConfig {
			world: false,
			..default()
		};
		Script::<Value, Value>::new(body)
			.run(input, world, &config)
			.await?
			.xmap(|value| self.drawing(value))
	}

	/// What the script answered, as a [`Drawing`].
	fn drawing(&self, value: Value) -> Result<Drawing> {
		match value {
			Value::Str(text) => Drawing::Text(text.to_string()).xok(),
			Value::Map(files) => files
				.into_iter()
				.map(|(path, text)| match text {
					Value::Str(text) => {
						(FwdPath::new(&path)?, text.to_string()).xok()
					}
					other => bevybail!(
						"`{}` answered the file `{path}` as {}, not text",
						self.call,
						other.kind()
					),
				})
				.collect::<Result<BTreeMap<_, _>>>()?
				.xmap(Drawing::Files)
				.xok(),
			other => bevybail!(
				"`{}` answered {}, but a drawing answers text or an object of file path to text",
				self.call,
				other.kind()
			),
		}
	}
}

impl Drawing {
	/// The one text drawn.
	///
	/// # Errors
	/// Errors when the drawing answered files.
	pub fn into_text(self) -> Result<String> {
		match self {
			Self::Text(text) => text.xok(),
			Self::Files(_) => {
				bevybail!(
					"the drawing answered files where one text was wanted"
				)
			}
		}
	}

	/// The files drawn, by path.
	///
	/// # Errors
	/// Errors when the drawing answered one text.
	pub fn into_files(self) -> Result<BTreeMap<FwdPath, String>> {
		match self {
			Self::Files(files) => files.xok(),
			Self::Text(_) => bevybail!(
				"the drawing answered one text where an object of file path to text was wanted"
			),
		}
	}
}

#[cfg(all(test, feature = "quickjs"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Draw `input` with `source`, calling `Draw.call`.
	async fn draw(source: &str, input: Value) -> Result<Drawing> {
		let script = DrawingScript::new(source, "Draw.call");
		AsyncPlugin::world()
			.run_async_local_then(move |world| async move {
				script.draw(input, world).await
			})
			.await
	}

	fn input() -> Value {
		DrawingScript::input(value!({ "size": 2 }), DrawingFills::Literal, [(
			ReflectName::new("Tones"),
			value!({ "primary": "#006C4F" }),
		)])
		.unwrap()
	}

	#[beet_core::test]
	async fn draws_text_from_props_and_resources() {
		draw(
			"const Draw = { call: (input) => `<rect width=\"${input.props.size}\" fill=\"${input.Tones.primary}\"/>` };",
			input(),
		)
		.await
		.unwrap()
		.into_text()
		.unwrap()
		.xpect_eq("<rect width=\"2\" fill=\"#006C4F\"/>");
	}

	#[beet_core::test]
	async fn draws_files() {
		draw(
			"const Draw = { call: (input) => ({ 'a/b.svg': String(input.props.size) }) };",
			input(),
		)
		.await
		.unwrap()
		.into_files()
		.unwrap()
		.into_iter()
		.collect::<Vec<_>>()
		.xpect_eq(vec![(fwd_path!("a/b.svg"), "2".to_string())]);
	}

	#[beet_core::test]
	async fn refuses_an_answer_that_is_no_drawing() {
		draw("const Draw = { call: () => 3 };", input())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("answers text or an object");
		draw("const Draw = { call: () => ({ 'a.svg': 3 }) };", input())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("not text");
	}

	#[beet_core::test]
	async fn has_no_world() {
		draw("const Draw = { call: () => typeof world };", input())
			.await
			.unwrap()
			.xpect_eq(Drawing::Text("undefined".into()));
	}

	#[beet_core::test]
	fn refuses_a_resource_named_as_an_input() {
		for name in ["props", "fills"] {
			DrawingScript::input(Value::Null, DrawingFills::Literal, [(
				ReflectName::new(name),
				Value::Null,
			)])
			.unwrap_err()
			.to_string()
			.xpect_contains(format!("no resource may be named `{name}`"));
		}
	}

	#[beet_core::test]
	async fn reads_its_fills() {
		draw(
			"const Draw = { call: (input) => input.fills };",
			DrawingScript::input(Value::Null, DrawingFills::Variables, [])
				.unwrap(),
		)
		.await
		.unwrap()
		.xpect_eq(Drawing::Text("variables".into()));
	}
}
