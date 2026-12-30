//! [`PageTable`]: what a page tells the script serving it with no world.
use super::NodePath;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// `org.beet.ui#pageTable`: the records a page shows, where it shows each and
/// the scripts it runs, rendered into the page as data for a
/// [`ThinWebRuntime`](super::ThinWebRuntime).
///
/// Every value is in its wire form ([`AtprotoValue`]), so a float is told from
/// an integer where a script has one number for both, and every field is
/// written as a script writes one ([`FieldPath::parse`]).
///
/// A binding or a script the page holds that is not here is a full runtime's.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Default, LexiconDef)]
pub struct PageTable {
	/// The version of this shape and of what a runtime does with it
	/// ([`CONTRACT`](Self::CONTRACT)).
	pub contract: u32,
	/// Where the tab keeps its user's records.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub store: Option<EntryUserStore>,
	/// The row naming the package its user's records follow, written beside
	/// the first of them.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub upstream: Option<Value>,
	/// The address of the document its scripts run in, absent where its router
	/// serves none, so a full runtime runs them.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub sandbox: Option<SmolStr>,
	/// The records shown and written.
	pub subjects: Vec<PageSubject>,
	/// Each place a field is shown, in the order of the page.
	pub bindings: Vec<PageBinding>,
	/// Each event answered, in the order of the page.
	pub scripts: Vec<PageScript>,
}

/// A record of the user's the page shows or writes, laid over its default as
/// it was served, or what they set of a component, laid over nothing.
#[derive(Debug, Default, Clone, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Default)]
pub struct PageSubject {
	/// The address its patch is made at.
	pub target: SmolStr,
	/// Its patch's key.
	pub key: SmolStr,
	/// The value its scene declares, which its patch is what differs from.
	#[serde(rename = "default")]
	pub declared: Value,
	/// For a component, the collection of the record setting it everywhere, in
	/// the user's home and under what is set here.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub home: Option<SmolStr>,
	/// The fields something other than a binding here shows, so a change to
	/// one is a full runtime's to finish.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub full: Vec<SmolStr>,
}

/// One place a field is shown.
#[derive(Debug, Default, Clone, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Default)]
pub struct PageBinding {
	/// The text node, or the element an attribute is on.
	pub node: NodePath,
	/// Which part of the node.
	pub slot: BoundSlot,
	/// The index of the record in [`PageTable::subjects`].
	pub subject: u32,
	/// The field shown.
	pub field: SmolStr,
	/// What a value is shown as in place of itself, by its text.
	#[serde(default, skip_serializing_if = "ShownAs::is_empty")]
	pub shown: ShownAs,
	/// The text as served: the field's own for a text node, the whole value
	/// for an attribute, empty for one left out of the page.
	pub served: SmolStr,
}

/// The part of a node a field is shown in.
#[derive(Debug, Clone, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Default)]
#[serde(rename_all = "snake_case")]
pub enum BoundSlot {
	/// Part of a text node, which may hold the words around it too.
	Text {
		/// Where it starts as served, in UTF-16 units.
		offset: u32,
	},
	/// An attribute.
	Attribute {
		/// Its name.
		name: SmolStr,
		/// For a `class`, the element's other class names.
		#[serde(default, skip_serializing_if = "Vec::is_empty")]
		classes: Vec<SmolStr>,
		/// Whether it holds an address, so is left out where that is a script
		/// ([`html_ext::holds_address`]).
		#[serde(default, skip_serializing_if = "core::ops::Not::not")]
		address: bool,
	},
}

impl Default for BoundSlot {
	fn default() -> Self { Self::Text { offset: 0 } }
}

/// A script answering an event on an element.
#[derive(Debug, Default, Clone, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Default)]
pub struct PageScript {
	/// The element.
	pub node: NodePath,
	/// The event, ie [`OnEvent::CLICK`].
	pub event: SmolStr,
	/// The program as it is evaluated.
	pub source: SmolStr,
	/// How many milliseconds it may run for.
	pub timeout: u64,
	/// Whether it has a `console`.
	pub console: bool,
	/// The record its element is under, absent where a script here cannot
	/// reach it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub record: Option<PageReach>,
	/// The path of that record its fields are named from.
	#[serde(default, skip_serializing_if = "SmolStr::is_empty")]
	pub scope: SmolStr,
	/// What of the user's own fields it may do, by the component's short name:
	/// each component in reach a binding of the page shows, another a full
	/// runtime's.
	#[serde(default, skip_serializing_if = "HashMap::is_empty")]
	pub user: HashMap<SmolStr, PageReach>,
}

/// What a script may do with a record, or with what its user set of a
/// component.
#[derive(Debug, Default, Clone, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Default)]
pub struct PageReach {
	/// The index of the record in [`PageTable::subjects`].
	pub subject: u32,
	/// Of a component, the fields the page shows everything of
	/// ([`PaintFields`]): a write to another is a full runtime's.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub fields: Vec<SmolStr>,
	/// What a read is refused with, absent where it is allowed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub read: Option<SmolStr>,
	/// What a write is refused with, absent where it is allowed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub write: Option<SmolStr>,
}

impl PageTable {
	/// The version this build writes.
	pub const CONTRACT: u32 = 2;
	/// The type of the `<script>` holding one, which a browser never runs.
	pub const SCRIPT_TYPE: &'static str = "application/vnd.beet.page+json";

	/// Whether the page holds nothing a thin runtime serves.
	pub fn is_empty(&self) -> bool {
		self.bindings.is_empty() && self.scripts.is_empty()
	}

	/// The table as the text of its element: json, with every `<` escaped so
	/// nothing in a value ends the element.
	pub fn to_script(&self) -> Result<String> {
		json_ext::to_string(self)?.replace('<', "\\u003c").xok()
	}

	/// The table an element's text holds.
	pub fn from_script(text: &str) -> Result<Self> { json_ext::from_str(text) }

	/// The [`claims`](Self::claims) of the page this runtime is on, none where
	/// it has no table.
	#[cfg(target_arch = "wasm32")]
	pub fn document_claims() -> Result<PaintClaims> {
		let selector = format!("script[type=\"{}\"]", Self::SCRIPT_TYPE);
		web_sys::window()
			.and_then(|window| window.document())
			.map(|document| document.query_selector(&selector).map_jserr())
			.transpose()?
			.flatten()
			.and_then(|script| script.text_content())
			.map(|text| Self::claims(&Value::parse_json(&text)?))
			.transpose()?
			.unwrap_or_default()
			.xok()
	}

	/// The user's records a page shows with no world, `table` its table as
	/// data: each inline one nothing but its bindings follows. What is set of
	/// a component is claimed by its type ([`PaintFields`]).
	///
	/// Not read as a [`PageTable`], since a tab asks nothing else of one and
	/// would carry the reader of every type in it.
	///
	/// ## Errors
	/// Errors where `table` is not the shape of one.
	pub fn claims(table: &Value) -> Result<PaintClaims> {
		let list = |key: &str| {
			table
				.get(key)
				.ok_or_else(|| bevyhow!("a page's table has no `{key}`"))?
				.as_list()?
				.xok::<BevyError>()
		};
		let subjects = list("subjects")?;
		list("bindings")?.iter().try_fold(
			PaintClaims::default(),
			|claims, binding| {
				let subject = binding["subject"].as_u64()? as usize;
				match subjects.get(subject) {
					Some(subject)
						if subject.get("full").is_none()
							&& subject.get("home").is_none() =>
					{
						claims.with_record(subject["target"].as_str()?)
					}
					_ => claims,
				}
				.xok()
			},
		)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Nothing a value holds ends the element it is written in, and what was
	/// written reads back.
	#[beet_core::test]
	fn escapes_what_would_end_its_element() {
		let table = PageTable {
			contract: PageTable::CONTRACT,
			subjects: vec![PageSubject {
				declared: value!({ "html": "</script><script>alert(1)</script>" }),
				..default()
			}],
			..default()
		};
		let text = table.to_script().unwrap();
		text.as_str().xnot().xpect_contains("<");
		PageTable::from_script(&text).unwrap().xpect_eq(table);
	}

	/// A page claims the records it shows and nothing else follows, read off
	/// the table as it is written.
	#[beet_core::test]
	fn claims_what_only_its_bindings_follow() {
		let subject = |target: &str, full: Vec<SmolStr>| PageSubject {
			target: target.into(),
			full,
			..default()
		};
		let binding = |subject| PageBinding {
			subject,
			..default()
		};
		let table = PageTable {
			subjects: vec![
				subject("shown", default()),
				subject("followed", vec!["count".into()]),
				subject("written", default()),
			],
			bindings: vec![binding(0), binding(1)],
			..default()
		}
		.to_script()
		.unwrap();
		let claims =
			PageTable::claims(&Value::parse_json(&table).unwrap()).unwrap();
		claims.claims_record("shown").xpect_true();
		claims.claims_record("followed").xpect_false();
		claims.claims_record("written").xpect_false();
		PageTable::claims(&value!({ "bindings": [] })).xpect_err();
	}
}
