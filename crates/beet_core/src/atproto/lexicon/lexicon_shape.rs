//! [`LexiconShape`], what beet knows of a shape that the lexicon language has
//! no word for, beside what it says.
use crate::prelude::*;

/// The part of a published [`LexiconSchema`] the lexicon language cannot say,
/// a slider's step, a label, a float's bounds, under the one key
/// [`DEF`](Self::DEF) of the schema it adds to:
///
/// ```json
/// { "type": "integer", "minimum": 0, "org.beet.core#shape": { "step": 5, "label": "Tone" } }
/// ```
///
/// Another reader drops a key it does not know, so the lexicon stays the
/// language's own, and nothing the language can say is repeated here. A
/// schema within one need not be valid in the language. Beet
/// reads both, so a collection's fields come back as they were published
/// ([`LexiconDoc::record_schema`]).
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LexiconShape {
	/// The order of an object's fields where it is not alphabetical, since a
	/// stored record sorts its keys.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub order: Vec<SmolStr>,
	/// Whether an object takes only the fields it declares, or a string only
	/// its known values.
	#[serde(skip_serializing_if = "core::ops::Not::not")]
	pub closed: bool,
	/// Each field of an object whose value no lexicon type describes, ie a
	/// word or an object, so its `properties` leave it out: a reader of
	/// lexicons alone keeps it as a key it was not told of.
	#[serde(skip_serializing_if = "BTreeMap::is_empty")]
	pub untyped: BTreeMap<SmolStr, LexiconSchema>,
	/// Whether a field is written though its object's `required` leaves it
	/// out: an untyped one, or one that may be null.
	#[serde(skip_serializing_if = "core::ops::Not::not")]
	pub required: bool,
	/// Whether a value no object's `nullable` can name may be null: an
	/// untyped field, a list's item, a map's value.
	#[serde(skip_serializing_if = "core::ops::Not::not")]
	pub nullable: bool,
	/// The label a form shows for the field.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub label: Option<SmolStr>,
	/// When a control's edit of the field is written.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub write: Option<WritePolicy>,
	/// What the field reads where it is absent, when its type takes no
	/// `default` of the language's own.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub missing: Option<LexiconMissing>,
	/// The least value of a float.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub minimum: Option<Value>,
	/// The greatest value of a float.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub maximum: Option<Value>,
	/// What a number is a multiple of.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub step: Option<Value>,
	/// The fewest characters a string holds, the language counting bytes.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub min_chars: Option<usize>,
	/// The most characters a string holds, the language counting bytes and
	/// graphemes.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub max_chars: Option<usize>,
	/// Each bound that adjusts a value rather than refusing it.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub adjusts: Vec<LexiconBound>,
	/// Whether an integer is unsigned.
	#[serde(skip_serializing_if = "core::ops::Not::not")]
	pub unsigned: bool,
	/// Whether a string is an email address.
	#[serde(skip_serializing_if = "core::ops::Not::not")]
	pub email: bool,
	/// Whether a string is a secret, hidden wherever it is shown.
	#[serde(skip_serializing_if = "core::ops::Not::not")]
	pub sensitive: bool,
	/// Whether a string is prose of several lines.
	#[serde(skip_serializing_if = "core::ops::Not::not")]
	pub multiline: bool,
	/// Whether a string is the key of an entity.
	#[serde(skip_serializing_if = "core::ops::Not::not")]
	pub entity: bool,
	/// Whether a list holds no item twice.
	#[serde(skip_serializing_if = "core::ops::Not::not")]
	pub unique: bool,
	/// The cases of a choice, each a bare name or an object of one key, the
	/// name, holding its payload.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub variants: Option<Vec<LexiconVariant>>,
	/// The value under every key of a map.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub values: Option<Box<LexiconSchema>>,
	/// Whether each value of a map is described by its key, a def id.
	#[serde(skip_serializing_if = "core::ops::Not::not")]
	pub keyed: bool,
	/// Each item of a list of fixed length, in order.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub items: Option<Vec<LexiconSchema>>,
	/// The field beside this one whose value describes it.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub described_by: Option<SmolStr>,
}

/// What a field reads where it is absent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LexiconMissing {
	/// Its kind's zero, a group's each of its fields' own default.
	Zero,
	/// Nothing: it is refused.
	Error,
	/// This value.
	Default(Value),
}

/// A bound of a value, by the key it is written under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LexiconBound {
	/// The least number.
	Minimum,
	/// The greatest number.
	Maximum,
	/// What a number is a multiple of.
	Step,
	/// The fewest characters of a string.
	MinChars,
	/// The most characters of a string.
	MaxChars,
}

/// One case of a choice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LexiconVariant {
	/// The case's name.
	pub name: SmolStr,
	/// What it holds, `None` for a bare name.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub payload: Option<LexiconSchema>,
}

impl LexiconShape {
	/// The key it is written under, a def of beet's own.
	pub const DEF: DefId = def_id!("org.beet.core#shape");

	/// Every schema it holds.
	pub(super) fn schemas_mut(
		&mut self,
	) -> impl Iterator<Item = &mut LexiconSchema> {
		self.untyped
			.values_mut()
			.chain(
				self.variants
					.iter_mut()
					.flatten()
					.filter_map(|variant| variant.payload.as_mut()),
			)
			.chain(self.values.iter_mut().map(|value| &mut **value))
			.chain(self.items.iter_mut().flatten())
	}

	/// The def published for it, so a stranger who meets the key reads what
	/// it is.
	pub(crate) fn schema() -> LexiconSchema {
		let property = |kind: LexiconKind, description: &str| {
			LexiconSchema::from(kind).with_description(description)
		};
		let flag = |description| {
			property(
				LexiconKind::Boolean {
					default: None,
					r#const: None,
				},
				description,
			)
		};
		let string =
			|description| property(LexiconKind::String(default()), description);
		let integer = |description| {
			property(LexiconKind::Integer(default()), description)
		};
		let unknown = |description| property(LexiconKind::Unknown, description);
		let list = |items: LexiconSchema, description| {
			property(
				LexiconKind::Array(LexiconArray {
					items: Box::new(items),
					..default()
				}),
				description,
			)
		};
		let object = [
			(
				"order",
				list(
					LexiconKind::String(default()).into(),
					"The order of an object's fields.",
				),
			),
			(
				"closed",
				flag(
					"Whether an object takes only the fields it declares, or a string only its known values.",
				),
			),
			(
				"untyped",
				unknown(
					"Each field of an object whose value no lexicon type describes, by name, as a schema.",
				),
			),
			(
				"required",
				flag(
					"Whether a field the object's `required` leaves out is always written.",
				),
			),
			(
				"nullable",
				flag(
					"Whether the value may be null, where no object can say so.",
				),
			),
			("label", string("The label a form shows for the field.")),
			(
				"write",
				string("When a control's edit of the field is written."),
			),
			(
				"adjusts",
				list(
					LexiconKind::String(default()).into(),
					"Each bound that adjusts a value rather than refusing it.",
				),
			),
			("minChars", integer("The fewest characters a string holds.")),
			("maxChars", integer("The most characters a string holds.")),
			("unsigned", flag("Whether an integer is unsigned.")),
			("email", flag("Whether a string is an email address.")),
			("sensitive", flag("Whether a string is a secret.")),
			(
				"multiline",
				flag("Whether a string is prose of several lines."),
			),
			("entity", flag("Whether a string is the key of an entity.")),
			("unique", flag("Whether a list holds no item twice.")),
			(
				"variants",
				list(
					LexiconKind::Unknown.into(),
					"The cases of a choice, each a `name` and the schema of its `payload`.",
				),
			),
			(
				"values",
				unknown("The schema of the value under every key of a map."),
			),
			(
				"keyed",
				flag(
					"Whether each value of a map is described by its key, a def id.",
				),
			),
			(
				"items",
				list(
					LexiconKind::Unknown.into(),
					"The schema of each item of a list of fixed length.",
				),
			),
			(
				"describedBy",
				string("The field beside this one whose value describes it."),
			),
		];
		LexiconSchema::from(LexiconKind::Object(LexiconObject {
			properties: object
				.into_iter()
				.map(|(key, schema)| (SmolStr::new_static(key), schema))
				.collect(),
			..default()
		}))
		.with_description(
			"What the schema holding this key says of its shape beyond the \
			 lexicon language.",
		)
		.xtap(|schema| {
			schema.shape_mut().untyped = [
				("minimum", "The least value of a float."),
				("maximum", "The greatest value of a float."),
				("step", "What a number is a multiple of."),
				(
					"missing",
					"What an absent field reads: `zero`, `error` or an \
					 object of one key, `default`.",
				),
			]
			.into_iter()
			.map(|(key, description)| {
				(SmolStr::new_static(key), unknown(description))
			})
			.collect();
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// The def published describes every key a shape is written with, and no
	/// other.
	#[crate::test]
	fn its_def_names_each_key() {
		let unknown = || LexiconSchema::from(LexiconKind::Unknown);
		let shape = LexiconShape {
			order: vec!["key".into()],
			closed: true,
			untyped: [("key".into(), unknown())].into_iter().collect(),
			required: true,
			nullable: true,
			label: Some("Label".into()),
			write: Some(default()),
			missing: Some(LexiconMissing::Zero),
			minimum: Some(value!(0)),
			maximum: Some(value!(1)),
			step: Some(value!(1)),
			min_chars: Some(1),
			max_chars: Some(1),
			adjusts: vec![LexiconBound::Step],
			unsigned: true,
			email: true,
			sensitive: true,
			multiline: true,
			entity: true,
			unique: true,
			variants: Some(Vec::new()),
			values: Some(Box::new(unknown())),
			keyed: true,
			items: Some(Vec::new()),
			described_by: Some("key".into()),
		};
		let written = Value::from_serde(&shape)
			.unwrap()
			.as_map()
			.unwrap()
			.keys()
			.cloned()
			.collect::<BTreeSet<_>>();
		let def = LexiconShape::schema();
		let LexiconKind::Object(object) = def.kind else {
			panic!("a shape is an object");
		};
		object
			.properties
			.into_keys()
			.chain(def.shape.unwrap().untyped.into_keys())
			.collect::<BTreeSet<_>>()
			.xpect_eq(written);
	}
}
