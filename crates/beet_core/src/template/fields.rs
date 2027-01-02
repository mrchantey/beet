//! The field components, each one part of a document's schema and an entity
//! of its own in the document declaring it, rendering nothing and running
//! nothing.
//!
//! A document's whole tree of fields is hoisted at compile into its
//! [`DocumentSchema`], one root [`ValueSchema`]: named top-level fields fold
//! into a struct in declaration order, and one unnamed top-level field is the
//! root itself, of any kind. The body reads the value with `$prop:name`, or
//! whole with a bare `$prop`.
//!
//! The component is the kind, so a field's attributes are only the ones its
//! kind takes, typed as it is: a [`U8Field`]'s `max` is a `u8`.
//!
//! ```html
//! <StringField name="title" required description="The card's heading"/>
//! <U32Field name="count" min=1 max=12 default=3/>
//! <EnumField name="tone" variants=["plain", "loud"]/>
//! <GroupField name="stem" label="Stem">
//! 	<F64Field name="height" min=0 max=1 step=0.01 default=0.55/>
//! </GroupField>
//! <ListField name="tags">
//! 	<StringField/>
//! </ListField>
//! <EnumField name="shape" variants=["none"]>
//! 	<EnumVariant name="circle"><F64Field name="radius" default=1/></EnumVariant>
//! </EnumField>
//! ```
//!
//! ## Every field has a value
//!
//! A field always holds a value: the `default` its author wrote, else its
//! kind's zero ([`ValueSchema::default_value_in`]), 0 or its `min`, the
//! empty string, false, an enum's first variant, an empty list or map, a
//! group's fields' own defaults, the schema of the document a
//! [`DocumentField`] names, and null for a `nullable` field. An instance omitting
//! a field reads that value, so a new field never strands what was written
//! before it. `required` says an instance must pass the field, checked against what
//! the instance wrote, and never against stored data.
//!
//! ## In a collection
//!
//! A [`Collection`]'s named fields are its record's schema, and each takes
//! the grant saying who may set it, its collection's `set` where unwritten. A
//! [`CounterField`] is set by no one, its grants `increment` and `decrement`,
//! so a count is only ever moved. An entry leaving out an [`EnumField`] or a
//! number would be saved as its first word or 0 and read as an answer, so
//! each there is `required` or names its `default`. A document whose fields a collection takes
//! (its `fields`) writes them the same way, and a grant anywhere else is refused.
//!
//! ```html
//! <Collection name="org.beet.beetmania.recipe" owner="package" set="author">
//! 	<StringField name="title"/>
//! 	<StringField name="note" set="members"/>
//! 	<CounterField name="likes" increment="signed-in"/>
//! </Collection>
//! ```
use crate::prelude::*;

/// The parts every field component shares, then its kind's own.
macro_rules! field_component {
	(
		$(#[$meta:meta])*
		$name:ident { $($(#[$field_meta:meta])* $field:ident: $ty:ty),* $(,)? }
	) => {
		$(#[$meta])*
		#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
		#[reflect(Component, Default)]
		#[cfg_attr(feature = "serde", reflect(SceneMeta))]
		pub struct $name {
			/// The key, snake case; absent for the root field, a
			/// collection's item or a newtype payload.
			pub name: Option<SmolStr>,
			/// The form's label in place of the key.
			pub label: Option<SmolStr>,
			/// What it is for.
			pub description: Option<SmolStr>,
			/// An instance must pass it, where any other reads its default.
			#[reflect(default)]
			pub required: bool,
			/// It may hold null, its zero.
			#[reflect(default)]
			pub nullable: bool,
			/// When a control's edit of it lands.
			pub write: Option<WritePolicy>,
			/// Who may set it, in a [`Collection`] or a document one takes its
			/// fields from, the collection's `set` where unwritten; refused
			/// anywhere else.
			pub set: Option<SmolStr>,
			$($(#[$field_meta])* pub $field: $ty,)*
		}

		impl $name {
			/// The parts every field shares.
			// read through `DeclaresField`, whose fold needs serde
			#[cfg_attr(not(feature = "serde"), allow(dead_code))]
			fn common(&self) -> FieldCommon {
				FieldCommon {
					name: self.name.clone(),
					label: self.label.clone(),
					description: self.description.clone(),
					required: self.required,
					nullable: self.nullable,
					write: self.write,
					set: self.set.clone(),
					counter: None,
				}
			}
		}
	};
}

/// A number field, its bounds and default typed as its width.
macro_rules! number_field {
	($(#[$meta:meta])* $name:ident: $t:ty => $schema:expr) => {
		field_component! {
			$(#[$meta])*
			$name {
				/// The value an instance omitting it reads, its zero where unwritten.
				default: Option<$t>,
				/// The least it may be.
				min: Option<$t>,
				/// The most it may be.
				max: Option<$t>,
				/// The step it takes, counted from zero.
				step: Option<$t>,
			}
		}

		impl DeclaresField for $name {
			fn decl(&self) -> FieldDecl {
				FieldDecl {
					common: self.common(),
					kind: FieldKind::Scalar {
						schema: ($schema)(self),
						default: self.default.map(Value::from),
					},
				}
			}
		}
	};
}

/// An unsigned width, its range bounding the schema where narrower than a
/// `u64`.
macro_rules! unsigned_field {
	($(#[$meta:meta])* $name:ident: $t:ty) => {
		number_field! {
			$(#[$meta])*
			$name: $t => |field: &$name| {
				let width = (<$t>::MAX as u64 != u64::MAX)
					.then_some(<$t>::MAX as u64);
				ValueSchema::U64(U64Schema::bounded(
					field.min.map(|min| min as u64),
					field.max.map(|max| max as u64).or(width),
					field.step.map(|step| step as u64),
				))
			}
		}
	};
}

/// A signed width, its range bounding the schema where narrower than an
/// `i64`.
macro_rules! signed_field {
	($(#[$meta:meta])* $name:ident: $t:ty) => {
		number_field! {
			$(#[$meta])*
			$name: $t => |field: &$name| {
				let narrow = <$t>::MAX as i64 != i64::MAX;
				ValueSchema::I64(I64Schema::bounded(
					field.min.map(|min| min as i64)
						.or(narrow.then_some(<$t>::MIN as i64)),
					field.max.map(|max| max as i64)
						.or(narrow.then_some(<$t>::MAX as i64)),
					field.step.map(|step| step as i64),
				))
			}
		}
	};
}

unsigned_field! {
	/// A whole number from 0 to 255.
	U8Field: u8
}
unsigned_field! {
	/// A whole number from 0 to 65,535.
	U16Field: u16
}
unsigned_field! {
	/// A whole number from 0 to 4,294,967,295.
	U32Field: u32
}
unsigned_field! {
	/// A whole number from 0.
	U64Field: u64
}
signed_field! {
	/// A whole number from -128 to 127.
	I8Field: i8
}
signed_field! {
	/// A whole number from -32,768 to 32,767.
	I16Field: i16
}
signed_field! {
	/// A whole number within an `i32`.
	I32Field: i32
}
signed_field! {
	/// A whole number within an `i64`.
	I64Field: i64
}
number_field! {
	/// A number with a fraction.
	F64Field: f64 => |field: &F64Field| {
		ValueSchema::F64(F64Schema::bounded(field.min, field.max, field.step))
	}
}

field_component! {
	/// A counter, a whole number a [`Collection`]'s record changes by
	/// `increment` and `decrement` alone, so two concurrent changes both hold
	/// where two sets would lose one. It takes no `set`, and an ungranted
	/// verb is `nobody`'s.
	CounterField {
		/// The value an instance omitting it reads, 0 where unwritten.
		default: Option<i64>,
		/// Who may add to it.
		increment: Option<SmolStr>,
		/// Who may take from it.
		decrement: Option<SmolStr>,
	}
}

impl DeclaresField for CounterField {
	fn decl(&self) -> FieldDecl {
		FieldDecl {
			common: FieldCommon {
				counter: Some(CounterGrants {
					increment: self.increment.clone(),
					decrement: self.decrement.clone(),
				}),
				..self.common()
			},
			kind: FieldKind::Scalar {
				schema: ValueSchema::I64(default()),
				default: self.default.map(Value::from),
			},
		}
	}
}

field_component! {
	/// Text.
	StringField {
		/// The value an instance omitting it reads, its zero where unwritten.
		default: Option<SmolStr>,
	}
}

impl DeclaresField for StringField {
	fn decl(&self) -> FieldDecl {
		FieldDecl {
			common: self.common(),
			kind: FieldKind::Scalar {
				schema: ValueSchema::String(default()),
				default: self.default.clone().map(Value::Str),
			},
		}
	}
}

field_component! {
	/// True or false.
	BoolField {
		/// The value an instance omitting it reads, false where unwritten.
		default: Option<bool>,
	}
}

impl DeclaresField for BoolField {
	fn decl(&self) -> FieldDecl {
		FieldDecl {
			common: self.common(),
			kind: FieldKind::Scalar {
				schema: ValueSchema::Bool(default()),
				default: self.default.map(Value::Bool),
			},
		}
	}
}

field_component! {
	/// Any value at all, its zero null.
	AnyField {
		/// The value an instance omitting it reads.
		default: Option<Value>,
	}
}

impl DeclaresField for AnyField {
	fn decl(&self) -> FieldDecl {
		FieldDecl {
			common: self.common(),
			kind: FieldKind::Scalar {
				schema: ValueSchema::Any,
				default: self.default.clone(),
			},
		}
	}
}

field_component! {
	/// One of named cases: the unit `variants` first, then each
	/// [`EnumVariant`] child, a case carrying fields.
	EnumField {
		/// The cases holding nothing, their value the bare name.
		variants: Vec<SmolStr>,
		/// The case an instance omitting it reads, its payload its fields'
		/// defaults; the first case where unwritten.
		default: Option<SmolStr>,
	}
}

impl DeclaresField for EnumField {
	fn decl(&self) -> FieldDecl {
		FieldDecl {
			common: self.common(),
			kind: FieldKind::Enum {
				variants: self.variants.clone(),
				default: self.default.clone(),
			},
		}
	}
}

field_component! {
	/// Named child fields, its default theirs.
	GroupField {}
}

impl DeclaresField for GroupField {
	fn decl(&self) -> FieldDecl {
		FieldDecl {
			common: self.common(),
			kind: FieldKind::Group,
		}
	}
}

field_component! {
	/// A list of its one unnamed child field, the item.
	ListField {
		/// The value an instance omitting it reads, empty where unwritten.
		default: Option<Value>,
	}
}

impl DeclaresField for ListField {
	fn decl(&self) -> FieldDecl {
		FieldDecl {
			common: self.common(),
			kind: FieldKind::List {
				default: self.default.clone(),
			},
		}
	}
}

field_component! {
	/// A map of string keys to its one unnamed child field, the item.
	MapField {
		/// The value an instance omitting it reads, empty where unwritten.
		default: Option<Value>,
	}
}

impl DeclaresField for MapField {
	fn decl(&self) -> FieldDecl {
		FieldDecl {
			common: self.common(),
			kind: FieldKind::Map {
				default: self.default.clone(),
			},
		}
	}
}

field_component! {
	/// Another document's root schema, a reference the compiler finds by its
	/// type.
	DocumentField {
		/// The document whose schema it takes.
		document: Option<DocPath>,
		/// The value an instance omitting it reads, the document's own defaults
		/// where unwritten.
		default: Option<Value>,
	}
}

impl DeclaresField for DocumentField {
	fn decl(&self) -> FieldDecl {
		FieldDecl {
			common: self.common(),
			kind: FieldKind::Document {
				document: self.document.clone(),
				default: self.default.clone(),
			},
		}
	}
}

field_component! {
	/// A schema by def id, ie `org.beet.core#color`: a reflected Rust type's,
	/// which its `::` path names too, or a shape another package publishes
	/// ([`SchemaDef`]), read from its lexicon as the package compiles.
	SchemaField {
		/// The schema's name.
		schema: SmolStr,
		/// The value an instance omitting it reads, written as the type spells it
		/// (a color's hex); the schema's zero where unwritten.
		default: Option<Value>,
	}
}

impl DeclaresField for SchemaField {
	fn decl(&self) -> FieldDecl {
		FieldDecl {
			common: self.common(),
			kind: FieldKind::Schema {
				schema: self.schema.clone(),
				default: self.default.clone(),
			},
		}
	}
}

/// One case of an [`EnumField`] carrying fields, a child of it: named child
/// fields a struct payload, one unnamed child field a newtype payload. A case
/// holding nothing is one of the enum's `variants`.
///
/// ```html
/// <EnumField name="shape" variants=["none"]>
/// 	<EnumVariant name="circle"><F64Field name="radius" default=1/></EnumVariant>
/// </EnumField>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(feature = "serde", reflect(SceneMeta))]
pub struct EnumVariant {
	/// The case's name, the value's tag.
	pub name: SmolStr,
}

/// A component declaring one field of its document's schema.
// read by the field fold, which needs serde
#[cfg_attr(not(feature = "serde"), allow(dead_code))]
pub(crate) trait DeclaresField {
	/// The field as the hoist folds it.
	fn decl(&self) -> FieldDecl;
}

/// The parts every field component shares.
// read by the field fold, which needs serde
#[cfg_attr(not(feature = "serde"), allow(dead_code))]
#[derive(Debug, Clone)]
pub(crate) struct FieldCommon {
	pub name: Option<SmolStr>,
	pub label: Option<SmolStr>,
	pub description: Option<SmolStr>,
	pub required: bool,
	pub nullable: bool,
	pub write: Option<WritePolicy>,
	/// Who may set it, in a collection.
	pub set: Option<SmolStr>,
	/// A [`CounterField`]'s own verbs, `None` for any other field.
	pub counter: Option<CounterGrants>,
}

/// A [`CounterField`]'s verbs as authored.
// read by the field fold, which needs serde
#[cfg_attr(not(feature = "serde"), allow(dead_code))]
#[derive(Debug, Clone)]
pub(crate) struct CounterGrants {
	pub increment: Option<SmolStr>,
	pub decrement: Option<SmolStr>,
}

/// One field component, read as the hoist folds it.
// read by the field fold, which needs serde
#[cfg_attr(not(feature = "serde"), allow(dead_code))]
#[derive(Debug, Clone)]
pub(crate) struct FieldDecl {
	pub common: FieldCommon,
	pub kind: FieldKind,
}

/// What a field's component says of its kind.
// read by the field fold, which needs serde
#[cfg_attr(not(feature = "serde"), allow(dead_code))]
#[derive(Debug, Clone)]
pub(crate) enum FieldKind {
	/// A kind its component lowers whole, bounds included.
	Scalar {
		schema: ValueSchema,
		default: Option<Value>,
	},
	Enum {
		variants: Vec<SmolStr>,
		default: Option<SmolStr>,
	},
	Group,
	List {
		default: Option<Value>,
	},
	Map {
		default: Option<Value>,
	},
	Document {
		document: Option<DocPath>,
		default: Option<Value>,
	},
	Schema {
		schema: SmolStr,
		default: Option<Value>,
	},
}

/// Every field component, in the order [`FieldDecl::read`] tries them.
macro_rules! field_components {
	($func:ident) => {
		$func! {
			U8Field,
			U16Field,
			U32Field,
			U64Field,
			I8Field,
			I16Field,
			I32Field,
			I64Field,
			CounterField,
			F64Field,
			StringField,
			BoolField,
			AnyField,
			EnumField,
			GroupField,
			ListField,
			MapField,
			DocumentField,
			SchemaField
		}
	};
}
#[allow(unused_imports)]
pub(crate) use field_components;

// read by the field fold, which needs serde
#[cfg_attr(not(feature = "serde"), allow(dead_code))]
impl FieldDecl {
	/// The field `entity` declares, if it holds a field component.
	pub fn read(entity: EntityRef) -> Option<Self> {
		macro_rules! read {
			($($component:ty),*) => {
				$(if let Some(field) = entity.get::<$component>() {
					return Some(field.decl());
				})*
			};
		}
		field_components!(read);
		None
	}

	/// Whether `entity` holds a field component.
	pub fn is_field(entity: EntityRef) -> bool {
		macro_rules! any {
			($($component:ty),*) => {
				false $(|| entity.contains::<$component>())*
			};
		}
		let any = field_components!(any);
		any
	}

	/// The tag a field's component is written as.
	pub fn tag(entity: EntityRef) -> Option<&'static str> {
		macro_rules! tag {
			($($component:ident),*) => {
				$(if entity.contains::<$component>() {
					return Some(stringify!($component));
				})*
			};
		}
		field_components!(tag);
		None
	}
}

/// Every field component and [`EnumVariant`], registered by
/// `app.install(FieldTypes)`.
pub struct FieldTypes;

impl Installer for FieldTypes {
	fn install(self, app: &mut App) {
		macro_rules! register {
			($($component:ty),*) => {
				$(app.register_type::<$component>();)*
			};
		}
		field_components!(register);
		app.register_type::<EnumVariant>();
	}
}
