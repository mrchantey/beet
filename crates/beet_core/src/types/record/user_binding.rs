//! The user's own fields as a binding: what they set of the nearest component
//! of a type, mirrored into a co-located [`Value`].
//!
//! A component holds one value, whoever set it: a page whose author wrote
//! `<Theme scheme="Dark"/>` and one whose user chose dark hold the same
//! `Theme`. A [`UserFieldRef`] tells the two apart, null wherever the user
//! set nothing, so a control can show their choice rather than its effect.
//!
//! What fills it knows where a user's fields are kept (beet_ui's `UserPlace`),
//! as what answers an [`EditUserField`] does.
use crate::prelude::*;

/// Binds this entity's [`Value`] to what the user set of `field` of the
/// nearest `component`, one way: the `$user:Theme.scheme` binding.
///
/// Null where they set nothing, whatever the component itself holds, and on a
/// server, which has no user's store.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
#[cfg_attr(feature = "serde", reflect(NeedsRuntime))]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct UserFieldRef {
	/// The component's def id.
	pub component: DefId,
	/// The field of it.
	pub field: FieldPath,
	/// What the [`Value`] holds in place of the field's own.
	#[reflect(default)]
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "ShownAs::is_empty")
	)]
	pub shown: ShownAs,
}

/// The user sets it after the page is served, wherever it is.
#[cfg(feature = "serde")]
impl NeedsRuntime for UserFieldRef {
	fn need(&self) -> RuntimeNeed { RuntimeNeed::thin(BootPolicy::Immediate) }
}

impl UserFieldRef {
	/// Bind to what the user set of `field` of the nearest `component`.
	pub fn new<M>(component: DefId, field: impl IntoFieldPath<M>) -> Self {
		Self {
			component,
			field: field.into_field_path(),
			shown: default(),
		}
	}

	/// Show the field as `shown` says.
	pub fn with_shown(mut self, shown: ShownAs) -> Self {
		self.shown = shown;
		self
	}

	/// What this binding's [`Value`] holds where the user set `fields` of the
	/// component, `pin` standing for them where the page has one.
	pub fn read(&self, fields: &Value, pin: Option<&UserFieldPin>) -> Value {
		match pin {
			Some(pin) => pin.value.clone(),
			None => fields.field_ref(&self.field).cloned().unwrap_or_default(),
		}
		.xmap(|value| self.shown.of(value))
	}

	/// The attribute `name` bound to this, rendered as for a user who set
	/// nothing until it is read.
	pub fn into_attribute(
		self,
		name: impl Into<SmolStr>,
		pin: Option<UserFieldPin>,
	) -> impl Bundle {
		Attribute::bundle_with(
			name,
			self.read(&Value::Null, pin.as_ref()),
			(self, OnSpawn::insert_option(pin)),
		)
	}
}

/// What the page's address holds a field at, ie the scheme of
/// `?color-scheme=dark`: the co-located [`UserFieldRef`] shows it in place of
/// what the user set, until they set the field and so give it up.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct UserFieldPin {
	/// The param of the address, which leaves it as the pin is given up.
	pub param: SmolStr,
	/// The field's value.
	pub value: Value,
}

/// What a value is shown as in place of itself, by its text, ie the class
/// `dark-scheme` for `Dark`, `null` the text of one that is not set. A value it
/// does not list is shown as it is.
///
/// ```
/// # use beet_core::prelude::*;
/// let shown = ShownAs::new([("Dark", "dark-scheme")]).unset("follows-os");
/// shown.of(Value::str("Dark")).xpect_eq(Value::str("dark-scheme"));
/// shown.of(Value::Null).xpect_eq(Value::str("follows-os"));
/// shown.of(Value::str("Light")).xpect_eq(Value::str("Light"));
/// ```
#[derive(Debug, Default, Clone, PartialEq, Reflect)]
#[reflect(Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(transparent))]
pub struct ShownAs(Map);

impl ShownAs {
	/// Show each value of the text on the left as what is on the right.
	pub fn new<Text: Into<SmolStr>, Shown: Into<Value>>(
		shown: impl IntoIterator<Item = (Text, Shown)>,
	) -> Self {
		Self(Map::new(
			shown
				.into_iter()
				.map(|(text, shown)| (text.into(), shown.into())),
		))
	}

	/// Show one that is not set as `shown`.
	pub fn unset(mut self, shown: impl Into<Value>) -> Self {
		self.0
			.insert(Value::Null.to_string(), shown.into());
		self
	}

	/// Whether every value is shown as it is.
	pub fn is_empty(&self) -> bool { self.0.is_empty() }

	/// Each text beside what it is shown as.
	pub fn as_map(&self) -> &Map { &self.0 }

	/// What `value` is shown as.
	pub fn of(&self, value: Value) -> Value {
		self.0.get(&value.to_string()).cloned().unwrap_or(value)
	}
}
