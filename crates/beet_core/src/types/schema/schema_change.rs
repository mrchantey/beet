//! [`SchemaChange`]: what one schema accepts that another did not, and what
//! it no longer does.
//!
//! A caller passes a value one way, so the comparison asks of each value the
//! old schema accepted whether the new one does
//! ([`ValueSchema::changes_from`]). A record is stored, then read and written
//! by whoever holds either schema, so its rule is atproto's
//! ([`ValueSchema::record_breaks_from`]): what an old reader may refuse of a
//! new record is as fixed as what a new one may refuse of an old.
use crate::prelude::*;

/// One difference between two [`ValueSchema`]s, at a field.
///
/// ```
/// # use beet_core::prelude::*;
/// let fields = |fields: Vec<NamedFieldSchema>| {
/// 	ValueSchema::Struct(StructSchema { fields, ..default() })
/// };
/// let field = |key: &str| {
/// 	NamedFieldSchema::new(key, ValueSchema::String(default()))
/// };
/// let before = fields(vec![field("title")]);
/// let after = fields(vec![field("title"), field("year")]);
/// after.changes_from(&before)[0]
/// 	.to_string()
/// 	.xpect_eq("`year` added as required");
/// after.changes_from(&after).xpect_empty();
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaChange {
	/// The field, dotted through nested ones with `[]` for a list's items,
	/// ie `rows[].title`, empty for the value itself.
	pub field: SmolStr,
	/// What changed, ie `made required`.
	pub change: SmolStr,
	/// What it does to the values accepted.
	pub effect: SchemaEffect,
}

/// What a [`SchemaChange`] does to the values a schema accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaEffect {
	/// Some value accepted before is refused.
	Narrowed,
	/// Every value accepted before still is, and more are.
	Widened,
}

impl SchemaChange {
	/// Whether some value accepted before is refused.
	pub fn is_narrowed(&self) -> bool { self.effect == SchemaEffect::Narrowed }
}

impl core::fmt::Display for SchemaChange {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self.field.is_empty() {
			true => write!(f, "the value {}", self.change),
			false => write!(f, "`{}` {}", self.field, self.change),
		}
	}
}

impl ValueSchema {
	/// Each way this schema accepts other values than `before`, field by
	/// field, empty where both accept the same: a default, a label, a
	/// description, a write policy and a bound that adjusts a value rather
	/// than refusing it change nothing accepted.
	///
	/// Each side's document references resolve through its own resolver
	/// ([`changes_from_in`](Self::changes_from_in)), here none.
	pub fn changes_from(&self, before: &Self) -> Vec<SchemaChange> {
		self.changes_from_in(
			SchemaResolver::default(),
			before,
			SchemaResolver::default(),
		)
	}

	/// [`changes_from`](Self::changes_from), this schema's document
	/// references followed through `resolver` and `before`'s through
	/// `before_resolver`, one neither holds being any value. A named type is
	/// equal to itself, whatever shape it has.
	pub fn changes_from_in(
		&self,
		resolver: SchemaResolver<'_>,
		before: &Self,
		before_resolver: SchemaResolver<'_>,
	) -> Vec<SchemaChange> {
		Comparison {
			before: before_resolver,
			after: resolver,
			rule: ChangeRule::Passed,
			compared: default(),
			untyped: false,
			changes: default(),
		}
		.changes(before, self)
	}

	/// Each change from `before` that strands a record stored under it, or
	/// writes one its readers refuse, by atproto's rule, at any depth: a
	/// field's kind changed, a choice of words given a value among them, a
	/// bound changed, a choice dropped, a field added as required, a required
	/// one removed, and any made required, optional or nullable. Allowed and
	/// so not listed: a field added that is not required, one removed that
	/// was not, a choice gained, what a group is called, and a loosening of
	/// what the language has no word for ([`LexiconShape`]), a float's bound
	/// or a value within a map, which no reader of the lexicon alone checks.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let fields = |keys: &[&str]| {
	/// 	ValueSchema::Struct(StructSchema {
	/// 		fields: keys
	/// 			.iter()
	/// 			.map(|key| {
	/// 				NamedFieldSchema::new(*key, ValueSchema::String(default()))
	/// 			})
	/// 			.collect(),
	/// 		..default()
	/// 	})
	/// };
	/// fields(&[]).record_breaks_from(&fields(&["title"]))[0]
	/// 	.to_string()
	/// 	.xpect_eq("`title` was required and is removed");
	/// ```
	pub fn record_breaks_from(&self, before: &Self) -> Vec<SchemaChange> {
		self.breaks_by(ChangeRule::Stored, before)
	}

	/// The narrowing changes from `before` by `rule`.
	pub(crate) fn breaks_by(
		&self,
		rule: ChangeRule,
		before: &Self,
	) -> Vec<SchemaChange> {
		Comparison {
			before: default(),
			after: default(),
			rule,
			compared: default(),
			untyped: false,
			changes: default(),
		}
		.changes(before, self)
		.into_iter()
		.filter(SchemaChange::is_narrowed)
		.collect()
	}
}

/// What a [`Comparison`] asks of the two schemas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChangeRule {
	/// Which values passed under the old schema the new one takes.
	Passed,
	/// Which changes strand a stored record.
	Stored,
	/// [`Stored`](Self::Stored), the old schema read from a lexicon
	/// holding no [`LexiconShape`], so what that would say was never said.
	Unshaped,
}

/// One comparison under way.
struct Comparison<'a> {
	before: SchemaResolver<'a>,
	after: SchemaResolver<'a>,
	rule: ChangeRule,
	/// Each pair of documents compared or being compared, so a schema naming
	/// itself ends.
	compared: Vec<(DocPath, DocPath)>,
	/// Whether the values compared are ones no lexicon type describes, ie
	/// under a map's keys, so a reader of the lexicon alone checks none.
	untyped: bool,
	changes: Vec<SchemaChange>,
}

impl Comparison<'_> {
	/// Every change from `before` to `after`.
	fn changes(
		mut self,
		before: &ValueSchema,
		after: &ValueSchema,
	) -> Vec<SchemaChange> {
		self.compare("", before, after);
		self.changes
	}

	/// Whether the schemas describe stored records.
	fn is_stored(&self) -> bool { self.rule != ChangeRule::Passed }

	/// Whether the old schema leaves out what its lexicon has no word for.
	fn is_unshaped(&self) -> bool { self.rule == ChangeRule::Unshaped }

	fn push(
		&mut self,
		field: &str,
		effect: SchemaEffect,
		change: impl Into<SmolStr>,
	) {
		self.changes.push(SchemaChange {
			field: field.into(),
			change: change.into(),
			effect,
		});
	}

	fn narrowed(&mut self, field: &str, change: impl Into<SmolStr>) {
		self.push(field, SchemaEffect::Narrowed, change);
	}

	fn widened(&mut self, field: &str, change: impl Into<SmolStr>) {
		self.push(field, SchemaEffect::Widened, change);
	}

	/// Push a change taking more values, which for a stored record writes
	/// ones a reader of the old lexicon refuses, where that `states` it.
	fn loosened(
		&mut self,
		field: &str,
		states: bool,
		change: impl Into<SmolStr>,
	) {
		match self.is_stored() && states && !self.untyped {
			true => self.narrowed(field, change),
			false => self.widened(field, change),
		}
	}

	/// Compare within `before` and `after` as values no lexicon type
	/// describes.
	fn compare_untyped(
		&mut self,
		field: &str,
		before: &ValueSchema,
		after: &ValueSchema,
	) {
		let around = core::mem::replace(&mut self.untyped, true);
		self.compare(field, before, after);
		self.untyped = around;
	}

	/// Push each change from `before` to `after` at `field`.
	fn compare(
		&mut self,
		field: &str,
		before: &ValueSchema,
		after: &ValueSchema,
	) {
		use ValueSchema::*;
		// two documents compare once, by the schemas they hold
		if let (
			Ref(SchemaRef::Document(before)),
			Ref(SchemaRef::Document(after)),
		) = (before, after)
		{
			let pair = (before.clone(), after.clone());
			if self.compared.contains(&pair) {
				return;
			}
			self.compared.push(pair);
		}
		let before = &Self::follow(self.before, before);
		let after = &Self::follow(self.after, after);
		match (before, after) {
			(Any, Any) => {}
			// an `unknown` was any object, and a string any of its choices
			(Any, Struct(_) | Map(_) | Ref(SchemaRef::AtField(_)))
			| (String(_), Entity(_))
				if self.is_unshaped() => {}
			(Any, Enum(after))
				if self.is_unshaped()
					&& Self::holds(after) == (false, true) => {}
			(String(_), Enum(after))
				if self.is_unshaped()
					&& Self::holds(after) == (true, false) => {}
			(_, Any) if !self.is_stored() => {
				self.widened(field, "takes any value")
			}
			(Any, _) => self.narrowed(
				field,
				format!("took any value and is now {}", Self::kind(after)),
			),
			(Optional(before), Optional(after)) => {
				self.compare(field, before, after)
			}
			(Null, Optional(_)) => self.widened(field, "takes more than null"),
			(before, Optional(after)) => {
				self.loosened(field, true, "may be null");
				self.compare(field, before, after);
			}
			(Optional(_), Null) => self.narrowed(field, "takes only null"),
			(Optional(before), after) => {
				self.narrowed(field, "is no longer nullable");
				self.compare(field, before, after);
			}
			// a record writes a float in a form of its own
			(I64(_) | U64(_), F64(_)) if !self.is_stored() => {
				self.widened(
					field,
					format!("changed from {} to a number", Self::kind(before)),
				);
				self.compare_bounds(field, before, after);
			}
			(I64(_), I64(_)) | (U64(_), U64(_)) | (F64(_), F64(_)) => {
				self.compare_bounds(field, before, after)
			}
			// and either integer in one
			(I64(_) | U64(_), I64(_) | U64(_)) if self.is_stored() => {
				self.compare_bounds(field, before, after)
			}
			(String(before), String(after)) => {
				self.compare_strings(field, before, after)
			}
			// any name the enum took is a string
			(Enum(before), String(after))
				if after.constraints.is_empty()
					&& before
						.variants
						.iter()
						.all(|variant| variant.payload.is_none()) =>
			{
				self.widened(field, "takes any string")
			}
			(Bytes(_), Bytes(_)) if self.is_unshaped() => {}
			(Bytes(before), Bytes(after)) => {
				self.compare_most(
					field,
					true,
					"byte length",
					before.max_len,
					after.max_len,
				);
			}
			(Struct(before), Struct(after)) => {
				self.compare_structs(field, before, after)
			}
			(Tuple(before), Tuple(after)) => {
				self.compare_tuples(field, before, after)
			}
			(List(before), List(after)) => {
				self.compare_lists(field, before, after)
			}
			(Map(before), Map(after)) => {
				self.compare_maps(field, before, after)
			}
			(Enum(before), Enum(after)) => {
				self.compare_enums(field, before, after)
			}
			(Null, Null) | (Bool(_), Bool(_)) | (Entity(_), Entity(_)) => {}
			(Ref(before), Ref(after)) if before == after => {}
			(before, after) => self.narrowed(
				field,
				format!(
					"changed from {} to {}",
					Self::kind(before),
					Self::kind(after)
				),
			),
		}
	}

	/// `schema`, a document reference followed: one its resolver does not
	/// hold is any value. A named type stays its name.
	fn follow(
		resolver: SchemaResolver<'_>,
		schema: &ValueSchema,
	) -> ValueSchema {
		match schema {
			ValueSchema::Ref(reference @ SchemaRef::Document(_)) => resolver
				.follow(reference)
				.cloned()
				.unwrap_or(ValueSchema::Any),
			schema => schema.clone(),
		}
	}

	/// What `schema` is, as a sentence names it, ie `a string`.
	fn kind(schema: &ValueSchema) -> SmolStr {
		match schema {
			ValueSchema::Any => "any value".into(),
			ValueSchema::Null => "null".into(),
			ValueSchema::Bool(_) => "a boolean".into(),
			ValueSchema::I64(_) => "an integer".into(),
			ValueSchema::U64(_) => "an unsigned integer".into(),
			ValueSchema::F64(_) => "a number".into(),
			ValueSchema::String(_) => "a string".into(),
			ValueSchema::Bytes(_) => "bytes".into(),
			ValueSchema::Entity(_) => "an entity".into(),
			ValueSchema::Struct(_) => "an object".into(),
			ValueSchema::Tuple(_) => "a tuple".into(),
			ValueSchema::List(_) => "a list".into(),
			ValueSchema::Map(_) => "a map".into(),
			ValueSchema::Enum(_) => "a choice".into(),
			ValueSchema::Optional(inner) => {
				format!("{} or null", Self::kind(inner)).into()
			}
			ValueSchema::Ref(reference) => format!("`{reference}`").into(),
		}
	}

	/// The change of a least value, a higher one refusing more, one a lexicon
	/// `states` binding its readers either way.
	fn compare_least<T: PartialOrd + core::fmt::Display>(
		&mut self,
		field: &str,
		states: bool,
		what: &str,
		before: Option<T>,
		after: Option<T>,
	) {
		match (before, after) {
			(None, Some(after)) => self
				.narrowed(field, format!("took a minimum {what} of {after}")),
			(Some(before), Some(after)) if after > before => self.narrowed(
				field,
				format!("raised its minimum {what} from {before} to {after}"),
			),
			(Some(before), Some(after)) if after < before => self.loosened(
				field,
				states,
				format!("lowered its minimum {what} from {before} to {after}"),
			),
			(Some(_), None) => self.loosened(
				field,
				states,
				format!("dropped its minimum {what}"),
			),
			_ => {}
		}
	}

	/// The change of a greatest value, a lower one refusing more, one a
	/// lexicon `states` binding its readers either way.
	fn compare_most<T: PartialOrd + core::fmt::Display>(
		&mut self,
		field: &str,
		states: bool,
		what: &str,
		before: Option<T>,
		after: Option<T>,
	) {
		match (before, after) {
			(None, Some(after)) => self
				.narrowed(field, format!("took a maximum {what} of {after}")),
			(Some(before), Some(after)) if after < before => self.narrowed(
				field,
				format!("lowered its maximum {what} from {before} to {after}"),
			),
			(Some(before), Some(after)) if after > before => self.loosened(
				field,
				states,
				format!("raised its maximum {what} from {before} to {after}"),
			),
			(Some(_), None) => self.loosened(
				field,
				states,
				format!("dropped its maximum {what}"),
			),
			_ => {}
		}
	}

	/// The change of what a constraint accepts, `None` for all of it.
	fn compare_pattern<T: PartialEq + core::fmt::Display>(
		&mut self,
		field: &str,
		states: bool,
		what: &str,
		before: Option<T>,
		after: Option<T>,
	) {
		match (before, after) {
			(before, Some(after)) if before.as_ref() != Some(&after) => {
				self.narrowed(field, format!("took the {what} `{after}`"))
			}
			(Some(before), None) => self.loosened(
				field,
				states,
				format!("dropped the {what} `{before}`"),
			),
			_ => {}
		}
	}

	/// Two numbers' refusing bounds.
	fn compare_bounds(
		&mut self,
		field: &str,
		before: &ValueSchema,
		after: &ValueSchema,
	) {
		// a float is its own def, its bounds only ever in the shape
		let states = !matches!(after, ValueSchema::F64(_));
		if self.is_unshaped() && !states {
			return;
		}
		let bounds = |schema: &ValueSchema| {
			// a lexicon states a bound whether or not beet adjusts to it
			let mut bounds = match self.is_stored() && states {
				true => NumberBounds::of(schema),
				false => NumberBounds::refusing(schema),
			}
			.unwrap_or_default();
			if self.is_stored() && matches!(schema, ValueSchema::U64(_)) {
				bounds.min = bounds.min.or(Some(0.));
			}
			bounds
		};
		let before = bounds(before);
		let after = bounds(after);
		self.compare_least(field, states, "value", before.min, after.min);
		self.compare_most(field, states, "value", before.max, after.max);
		// every multiple of the old step is one of the new where the old is
		let divides = |step: f64, whole: f64| {
			let ratio = whole / step;
			(ratio - math_ext::round(ratio)).abs() < 1e-9
		};
		match (before.step, after.step) {
			(Some(before), Some(after)) if before == after => {}
			(Some(before), Some(after)) if divides(after, before) => self
				.widened(
					field,
					format!("loosened its step from {before} to {after}"),
				),
			(_, Some(_)) if self.is_unshaped() => {}
			(_, Some(after)) => {
				self.narrowed(field, format!("took a step of {after}"))
			}
			(Some(_), None) => self.widened(field, "dropped its step"),
			(None, None) => {}
		}
	}

	fn compare_strings(
		&mut self,
		field: &str,
		before: &StringSchema,
		after: &StringSchema,
	) {
		// a lexicon states a length whether or not beet adjusts to it
		let stored = self.is_stored();
		let binds = |behavior: &ConstraintBehavior| {
			stored || *behavior == ConstraintBehavior::Error
		};
		let least = |schema: &StringSchema| {
			schema
				.constraints
				.iter()
				.filter_map(|constraint| match constraint {
					StringConstraint::MinLength { value, behavior }
						if binds(behavior) =>
					{
						Some(*value)
					}
					_ => None,
				})
				.max()
				.filter(|least| *least > 0)
		};
		let most = |schema: &StringSchema| {
			schema
				.constraints
				.iter()
				.filter_map(|constraint| match constraint {
					StringConstraint::MaxLength { value, behavior }
						if binds(behavior) =>
					{
						Some(*value)
					}
					_ => None,
				})
				.min()
		};
		let graphemes = |schema: &StringSchema| {
			schema
				.constraints
				.iter()
				.filter_map(|constraint| match constraint {
					StringConstraint::MaxGraphemes(most) => Some(*most),
					_ => None,
				})
				.min()
		};
		let bytes = |schema: &StringSchema| {
			schema
				.constraints
				.iter()
				.filter_map(|constraint| match constraint {
					StringConstraint::MaxBytes(most) => Some(*most),
					_ => None,
				})
				.min()
		};
		let email = |schema: &StringSchema| {
			schema
				.constraints
				.contains(&StringConstraint::Email)
				.then_some("email")
		};
		if !self.is_unshaped() {
			self.compare_least(
				field,
				true,
				"length",
				least(before),
				least(after),
			);
			self.compare_most(field, true, "length", most(before), most(after));
			self.compare_pattern(
				field,
				false,
				"format",
				email(before),
				email(after),
			);
		}
		self.compare_pattern(
			field,
			true,
			"format",
			before.format(),
			after.format(),
		);
		self.compare_most(
			field,
			true,
			"length in graphemes",
			graphemes(before),
			graphemes(after),
		);
		self.compare_most(
			field,
			true,
			"length in bytes",
			bytes(before),
			bytes(after),
		);
	}

	fn compare_structs(
		&mut self,
		field: &str,
		before: &StructSchema,
		after: &StructSchema,
	) {
		let path = |key: &str| match field.is_empty() {
			true => key.to_string(),
			false => format!("{field}.{key}"),
		};
		let find = |schema: &'_ StructSchema, key: &str| {
			schema.fields.iter().find(|field| field.key == key).cloned()
		};
		let stored = self.is_stored();
		// a field that may be null is one a writer may leave out
		let required = |field: &NamedFieldSchema| {
			field.required
				&& !(stored && matches!(field.schema, ValueSchema::Optional(_)))
		};
		for old in &before.fields {
			let path = path(&old.key);
			let Some(new) = find(after, &old.key) else {
				if stored {
					if required(old) {
						self.narrowed(&path, "was required and is removed");
					}
					continue;
				}
				match after.allow_additional {
					true => self.widened(&path, "is no longer checked"),
					false => self.narrowed(&path, "removed"),
				}
				continue;
			};
			match (required(old), required(&new)) {
				(false, true) => self.narrowed(&path, "made required"),
				// one that may be null says so itself
				(true, false) if !new.required => {
					self.loosened(&path, true, "made optional")
				}
				_ => {}
			}
			self.compare(&path, &old.schema, &new.schema);
		}
		for new in &after.fields {
			if find(before, &new.key).is_none() {
				match (required(new), before.allow_additional) {
					(true, _) => {
						self.narrowed(&path(&new.key), "added as required")
					}
					_ if stored => {}
					// any value passed under the name was accepted
					(false, true) if new.schema != ValueSchema::Any => {
						self.narrowed(&path(&new.key), "is now checked")
					}
					(false, true) => {}
					(false, false) => self.widened(&path(&new.key), "added"),
				}
			}
		}
		// a record keeps a key its reader was not told of
		if stored {
			return;
		}
		match (before.allow_additional, after.allow_additional) {
			(true, false) => {
				self.narrowed(field, "no longer takes unknown fields")
			}
			(false, true) => self.widened(field, "takes unknown fields"),
			_ => {}
		}
	}

	fn compare_tuples(
		&mut self,
		field: &str,
		before: &TupleSchema,
		after: &TupleSchema,
	) {
		if before.fields.len() != after.fields.len() {
			return self.narrowed(
				field,
				format!(
					"changed from {} values to {}",
					before.fields.len(),
					after.fields.len()
				),
			);
		}
		for (i, (before, after)) in
			before.fields.iter().zip(&after.fields).enumerate()
		{
			self.compare_untyped(
				&format!("{field}[{i}]"),
				&before.schema,
				&after.schema,
			);
		}
	}

	fn compare_lists(
		&mut self,
		field: &str,
		before: &ListSchema,
		after: &ListSchema,
	) {
		self.compare(&format!("{field}[]"), &before.item, &after.item);
		if self.is_unshaped() {
			return;
		}
		let least =
			|schema: &ListSchema| schema.min_items.filter(|least| *least > 0);
		self.compare_least(
			field,
			true,
			"item count",
			least(before),
			least(after),
		);
		self.compare_most(
			field,
			true,
			"item count",
			before.max_items,
			after.max_items,
		);
		match (before.unique, after.unique) {
			(false, true) => {
				self.narrowed(field, "no longer takes one item twice")
			}
			(true, false) => self.widened(field, "takes one item twice"),
			_ => {}
		}
	}

	fn compare_maps(
		&mut self,
		field: &str,
		before: &MapSchema,
		after: &MapSchema,
	) {
		match (before, after) {
			(MapSchema::Keyed, MapSchema::Keyed) => {}
			(
				MapSchema::Uniform { value: before },
				MapSchema::Uniform { value: after },
			) => self.compare_untyped(&format!("{field}[]"), before, after),
			(MapSchema::Keyed, MapSchema::Uniform { value })
				if **value == ValueSchema::Any =>
			{
				self.widened(field, "takes any entry")
			}
			(MapSchema::Keyed, MapSchema::Uniform { .. }) => {
				self.narrowed(field, "holds one kind of entry")
			}
			(MapSchema::Uniform { .. }, MapSchema::Keyed) => {
				self.narrowed(field, "reads each entry by its key")
			}
		}
	}

	/// Whether some case of `schema` is a word, and whether some holds a
	/// value: what a lexicon types a choice by, a string, an object or
	/// neither.
	fn holds(schema: &EnumSchema) -> (bool, bool) {
		let any = |holds: bool| {
			schema
				.variants
				.iter()
				.any(|variant| variant.payload.is_some() == holds)
		};
		(any(false), any(true))
	}

	fn compare_enums(
		&mut self,
		field: &str,
		before: &EnumSchema,
		after: &EnumSchema,
	) {
		let find = |schema: &EnumSchema, name: &str| {
			schema
				.variants
				.iter()
				.find(|variant| variant.name == name)
				.cloned()
		};
		for old in &before.variants {
			let Some(new) = find(after, &old.name) else {
				self.narrowed(
					field,
					format!("dropped the choice `{}`", old.name),
				);
				continue;
			};
			match (&old.payload, &new.payload) {
				(Some(before), Some(after)) => {
					let path = match field.is_empty() {
						true => old.name.to_string(),
						false => format!("{field}.{}", old.name),
					};
					self.compare_untyped(&path, before, after)
				}
				(None, None) => {}
				(None, Some(_)) => self.narrowed(
					field,
					format!("gave the choice `{}` a value", old.name),
				),
				(Some(_), None) => self.narrowed(
					field,
					format!("took the value of the choice `{}`", old.name),
				),
			}
		}
		for new in &after.variants {
			if find(before, &new.name).is_none() {
				// a lexicon types a choice by what its cases hold
				let states = Self::holds(before) != Self::holds(after);
				self.loosened(
					field,
					states,
					format!("gained the choice `{}`", new.name),
				);
			}
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn string() -> ValueSchema { ValueSchema::String(default()) }
	fn int(min: Option<i64>, max: Option<i64>) -> ValueSchema {
		ValueSchema::I64(I64Schema::bounded(min, max, None))
	}
	fn step(step: f64) -> ValueSchema {
		ValueSchema::F64(F64Schema::bounded(None, None, Some(step)))
	}
	fn text(constraint: StringConstraint) -> ValueSchema {
		ValueSchema::String(StringSchema::default().with(constraint))
	}
	fn longest(value: usize, behavior: ConstraintBehavior) -> ValueSchema {
		text(StringConstraint::MaxLength { value, behavior })
	}
	fn choice(names: &[&str]) -> ValueSchema {
		ValueSchema::unit_enum("Choice", names.iter().copied())
	}
	fn list(
		item: ValueSchema,
		max: Option<usize>,
		unique: bool,
	) -> ValueSchema {
		ValueSchema::List(ListSchema {
			item: Box::new(item),
			max_items: max,
			unique,
			..default()
		})
	}
	fn object(fields: &[(&str, ValueSchema, bool)], open: bool) -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			allow_additional: open,
			fields: fields
				.iter()
				.map(|(key, schema, required)| {
					let field = NamedFieldSchema::new(*key, schema.clone());
					match required {
						true => field,
						false => field.optional(),
					}
				})
				.collect(),
			..default()
		})
	}
	fn optional(schema: ValueSchema) -> ValueSchema {
		ValueSchema::Optional(Box::new(schema))
	}

	async fn accepts(schema: &ValueSchema, value: &Value) -> bool {
		schema.validate(&mut value.clone()).await.is_empty()
	}

	/// Each pair, and a value telling them apart: one the old schema took
	/// and the new refuses is narrowed, one the new takes and the old
	/// refused is widened. Validation is the definition, so the comparison
	/// must agree with it both ways round.
	#[crate::test]
	async fn agrees_with_validation() {
		let mutate = ConstraintBehavior::Mutate;
		let error = ConstraintBehavior::Error;
		for (wider, narrower, value) in [
			(ValueSchema::Any, string(), value!(1)),
			(optional(string()), string(), Value::Null),
			(optional(string()), ValueSchema::Null, value!("text")),
			(ValueSchema::F64(default()), int(None, None), value!(1.5)),
			(int(None, None), int(Some(0), None), value!(-1)),
			(int(Some(0), None), int(Some(3), None), value!(1)),
			(int(None, Some(9)), int(None, Some(3)), value!(5)),
			(ValueSchema::F64(default()), step(0.5), value!(0.3)),
			(step(0.5), step(1.5), value!(0.5)),
			(string(), longest(2, error), value!("long")),
			(string(), text(StringConstraint::Email), value!("nobody")),
			(
				string(),
				ValueSchema::string_format(StringFormat::Did),
				value!("nobody"),
			),
			(string(), choice(&["low"]), value!("high")),
			(choice(&["low", "high"]), choice(&["low"]), value!("high")),
			(
				list(string(), None, false),
				list(string(), Some(1), false),
				value!(["one", "two"]),
			),
			(
				list(string(), None, false),
				list(string(), None, true),
				value!(["one", "one"]),
			),
			(
				list(optional(string()), None, false),
				list(string(), None, false),
				Value::List(vec![Value::Null].into()),
			),
			// a field optional rather than required
			(
				object(&[("title", string(), false)], false),
				object(&[("title", string(), true)], false),
				value!({}),
			),
			// a field held rather than not
			(
				object(&[("title", string(), false)], false),
				object(&[], false),
				value!({"title": "text"}),
			),
			// a required field gone
			(
				object(&[], true),
				object(&[("title", string(), true)], true),
				value!({}),
			),
			(object(&[], true), object(&[], false), value!({"other": 1})),
			// a field checked where any value was taken
			(
				object(&[], true),
				object(&[("title", string(), false)], true),
				value!({"title": 1}),
			),
		] {
			accepts(&wider, &value).await.xpect_true();
			accepts(&narrower, &value).await.xpect_false();
			let narrowed = narrower.changes_from(&wider);
			narrowed
				.iter()
				.all(SchemaChange::is_narrowed)
				.xpect_eq(true);
			narrowed.is_empty().xpect_false();
			let widened = wider.changes_from(&narrower);
			widened.iter().any(SchemaChange::is_narrowed).xpect_false();
			widened.is_empty().xpect_false();
			wider.changes_from(&wider).xpect_empty();
			narrower.changes_from(&narrower).xpect_empty();
		}
		// a bound that adjusts refuses nothing
		longest(2, mutate).changes_from(&string()).xpect_empty();
		string().changes_from(&longest(2, mutate)).xpect_empty();
	}

	/// Two types neither holding the other are narrowed both ways.
	#[crate::test]
	fn a_type_changed_is_narrowed_either_way() {
		for (one, other) in [
			(string(), int(None, None)),
			(int(None, None), ValueSchema::U64(default())),
			(choice(&["low"]), choice(&["high"])),
			(step(0.5), step(0.3)),
			(
				ValueSchema::reference(def_id!("com.example.paint#color")),
				string(),
			),
			(
				ValueSchema::reference(def_id!("com.example.paint#color")),
				ValueSchema::reference(def_id!("com.example.paint#hue")),
			),
		] {
			for (before, after) in [(&one, &other), (&other, &one)] {
				after
					.changes_from(before)
					.iter()
					.any(SchemaChange::is_narrowed)
					.xpect_true();
			}
		}
	}

	/// What only describes a field changes nothing it accepts.
	#[crate::test]
	fn a_description_and_a_default_change_nothing() {
		let field = NamedFieldSchema::new("title", string()).optional();
		let schema = |field: NamedFieldSchema| {
			ValueSchema::Struct(StructSchema {
				fields: vec![field],
				..default()
			})
		};
		schema(
			field
				.clone()
				.with_description("the title")
				.with_label("Title")
				.with_on_missing(OnMissing::Default(value!("untitled"))),
		)
		.changes_from(&schema(field))
		.xpect_empty();
	}

	#[crate::test]
	fn names_each_field() {
		let rows = |fields: &[(&str, ValueSchema, bool)]| {
			object(
				&[("rows", list(object(fields, false), None, false), true)],
				false,
			)
		};
		rows(&[("title", string(), true), ("due", string(), true)])
			.changes_from(&rows(&[
				("title", string(), false),
				("done", ValueSchema::Bool(default()), false),
			]))
			.iter()
			.map(ToString::to_string)
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"`rows[].title` made required".to_string(),
				"`rows[].done` removed".to_string(),
				"`rows[].due` added as required".to_string(),
			]);
	}

	/// Each side's documents are its own package's, so one moved to another
	/// path compares by what it holds, and one naming itself ends.
	#[crate::test]
	fn follows_each_sides_documents() {
		let registry = |path: FwdPath, year: bool| {
			let mut registry = SchemaRegistry::default();
			let mut fields = vec![(
				"children",
				list(ValueSchema::document(path.clone()), None, false),
				false,
			)];
			if year {
				fields.push(("year", int(None, None), true));
			}
			registry.insert_located(path, object(&fields, false));
			registry
		};
		let compare = |after: &SchemaRegistry| {
			let before = registry(fwd_path!("Card.bsx"), false);
			ValueSchema::document(fwd_path!("parts/Card.bsx"))
				.changes_from_in(
					SchemaResolver::default().with_schemas(after),
					&ValueSchema::document(fwd_path!("Card.bsx")),
					SchemaResolver::default().with_schemas(&before),
				)
				.iter()
				.map(ToString::to_string)
				.collect::<Vec<_>>()
		};
		compare(&registry(fwd_path!("parts/Card.bsx"), false)).xpect_empty();
		compare(&registry(fwd_path!("parts/Card.bsx"), true))
			.xpect_eq(vec!["`year` added as required".to_string()]);
	}

	/// What strands a stored record and what does not, however deep, where a
	/// caller's values would answer otherwise.
	#[crate::test]
	fn breaks_what_strands_a_record() {
		let fields = |fields: &[(&str, ValueSchema, bool)]| {
			ValueSchema::Struct(StructSchema {
				fields: fields
					.iter()
					.map(|(key, schema, required)| {
						let field = NamedFieldSchema::new(*key, schema.clone());
						match required {
							true => field,
							false => field.optional(),
						}
					})
					.collect(),
				..default()
			})
		};
		let nullable = |schema| ValueSchema::Optional(Box::new(schema));
		let group = |name: &str, max| match fields(&[(
			"tone",
			int(Some(0), Some(max)),
			true,
		)]) {
			ValueSchema::Struct(schema) => ValueSchema::Struct(StructSchema {
				name: Some(name.into()),
				..schema
			}),
			_ => unreachable!(),
		};
		let before = fields(&[
			("title", string(), true),
			("note", string(), false),
			("count", int(None, None), false),
			("framing", group("com.example.logo#framing", 9), true),
			("tone", choice(&["a", "b"]), true),
		]);
		fields(&[
			// moved, a group renamed, a choice gained, fields added and one
			// removed that was never required
			("framing", group("com.example.logo#frame", 9), true),
			("title", string(), true),
			("count", int(None, None), false),
			("tone", choice(&["b", "a", "c"]), true),
			("done", ValueSchema::Bool(default()), false),
			("due", nullable(string()), true),
		])
		.record_breaks_from(&before)
		.xpect_empty();
		fields(&[
			("note", string(), true),
			("count", step(1.), false),
			("framing", group("com.example.logo#framing", 8), true),
			("tone", choice(&["a"]), true),
			("due", string(), true),
		])
		.record_breaks_from(&before)
		.into_iter()
		.map(|change| change.to_string())
		.collect::<Vec<_>>()
		.xpect_eq(vec![
			"`title` was required and is removed".to_string(),
			"`note` made required".to_string(),
			"`count` changed from an integer to a number".to_string(),
			"`framing.tone` lowered its maximum value from 9 to 8".to_string(),
			"`tone` dropped the choice `b`".to_string(),
			"`due` added as required".to_string(),
		]);
	}

	/// A value a reader of the old lexicon refuses is as much a break as one
	/// the new schema does, but for what no lexicon states.
	#[crate::test]
	fn breaks_what_an_old_reader_refuses() {
		let mutate = ConstraintBehavior::Mutate;
		let error = ConstraintBehavior::Error;
		let map = |value| ValueSchema::Map(MapSchema::uniform(value));
		let valued = |names: &[&str], valued: &str| {
			let mut schema = match choice(names) {
				ValueSchema::Enum(schema) => schema,
				_ => unreachable!(),
			};
			schema.variants.push(VariantSchema {
				name: valued.into(),
				payload: Some(object(&[("size", string(), true)], false)),
			});
			ValueSchema::Enum(schema)
		};
		let breaks = |before: ValueSchema, after: ValueSchema| {
			object(&[("field", after, true)], false)
				.record_breaks_from(&object(&[("field", before, true)], false))
				.iter()
				.map(|change| change.change.to_string())
				.collect::<Vec<_>>()
				.join(", ")
		};
		for (before, after, expected) in [
			(string(), optional(string()), "may be null"),
			(
				list(string(), None, false),
				list(optional(string()), None, false),
				"may be null",
			),
			(
				int(None, Some(3)),
				int(None, Some(9)),
				"raised its maximum value from 3 to 9",
			),
			(
				longest(2, mutate),
				longest(9, mutate),
				"raised its maximum length from 2 to 9",
			),
			(
				list(string(), Some(1), false),
				list(string(), None, false),
				"dropped its maximum item count",
			),
			(
				ValueSchema::string_format(StringFormat::Did),
				string(),
				"dropped the format `did`",
			),
			// a string, then neither a string nor an object
			(
				choice(&["low"]),
				valued(&["low"], "own"),
				"gained the choice `own`",
			),
			(
				valued(&[], "own"),
				valued(&["low"], "own"),
				"gained the choice `low`",
			),
			// what no lexicon states of a value
			(choice(&["low"]), choice(&["low", "high"]), ""),
			(valued(&["low"], "own"), valued(&["low", "high"], "own"), ""),
			(step(0.5), ValueSchema::F64(default()), ""),
			(text(StringConstraint::Email), string(), ""),
			(map(int(None, Some(3))), map(int(None, Some(9))), ""),
			(map(string()), map(optional(string())), ""),
			(longest(2, error), longest(2, mutate), ""),
		] {
			breaks(before, after).xpect_eq(expected.to_string());
		}
		object(&[("title", string(), false)], false)
			.record_breaks_from(&object(&[("title", string(), true)], false))[0]
			.to_string()
			.xpect_eq("`title` made optional");
	}
}
