use crate::prelude::*;
use core::cell::OnceCell;

/// An element read whole, its attributes by name, from [`ElementQuery`]; a
/// renderer's walk visits each element as one.
#[derive(Clone)]
pub struct ElementView<'a> {
	/// The entity of this element.
	pub entity: Entity,
	/// The element component.
	pub element: &'a Element,
	/// Attributes for this element.
	pub attributes: Vec<AttributeView<'a>>,
	/// The interactive states the element is in, ie hovered.
	pub state: Option<&'a ElementStateMap>,
	/// Classes assigned to the element entity, checked alongside the
	/// `class` attribute by [`Self::contains_class`].
	pub classes: Option<&'a Classes>,
	/// The [`Value`] of the sole child entity when present, ie the text
	/// content of an element whose only child is a text node.
	pub inner_text: Option<(Entity, &'a Value)>,
	/// A form control's own [`Value`] when it has something in it: the text
	/// an `<input>`, `<textarea>` or `<select>` displays. Any other element's
	/// own `Value` is binding state, never content, and a control's null is
	/// nothing typed rather than the word "null".
	pub value: Option<&'a Value>,
	/// Every visible class name, split on first use so a view matched against
	/// many selectors splits its `class` attribute once.
	class_names: OnceCell<Vec<SmolStr>>,
}

impl<'a> ElementView<'a> {
	/// Create a new view from an element reference and its attributes.
	pub fn new(
		entity: Entity,
		element: &'a Element,
		attributes: Vec<AttributeView<'a>>,
		state: Option<&'a ElementStateMap>,
		classes: Option<&'a Classes>,
		inner_text: Option<(Entity, &'a Value)>,
		value: Option<&'a Value>,
	) -> Self {
		Self {
			entity,
			element,
			attributes,
			state,
			classes,
			inner_text,
			value,
			class_names: OnceCell::new(),
		}
	}

	/// This view as the typed view `T`, an error for another tag.
	pub fn try_as<T: TypedElementView<'a>>(
		self,
	) -> Result<T, FromElementError> {
		if self.element.tag() == T::TAG {
			T::from_element_view_unchecked(self)
		} else {
			Err(FromElementError::tag_mismatch(T::TAG, self.element.tag()))
		}
	}

	/// The tag name of this element, ie `div`, `span`, `p`.
	pub fn tag(&self) -> &str { self.element.tag() }

	/// Whether this is a checkbox, an `<input type="checkbox">`.
	pub fn is_checkbox(&self) -> bool {
		self.tag() == "input" && self.attribute_string("type") == "checkbox"
	}

	/// Whether this checkbox is checked, as the DOM's model has it: its own
	/// [`Value`] when it holds a bool, the live state, else its `checked`
	/// attribute, the authored default. Every renderer reads a box through
	/// this, so an unticked value overrides an authored `checked`.
	pub fn checked(&self) -> bool {
		match self.value {
			Some(Value::Bool(checked)) => *checked,
			_ => self.attribute("checked").is_some(),
		}
	}

	/// Whether this is a checkbox ([`Self::is_checkbox`]), and if so whether
	/// it is [`checked`](Self::checked).
	pub fn checkbox(&self) -> Option<bool> {
		self.is_checkbox().then(|| self.checked())
	}

	/// The value its inline `style` declares for the CSS `property`, ie
	/// `#FF0000` for `color` in `style="color: #FF0000"`, the last
	/// declaration winning as in CSS.
	pub fn style_property(&self, property: &str) -> Option<SmolStr> {
		let style = self.attribute_string("style");
		style
			.split(';')
			.filter_map(|declaration| declaration.split_once(':'))
			.filter(|(name, _)| name.trim().eq_ignore_ascii_case(property))
			.map(|(_, value)| value.trim())
			.filter(|value| !value.is_empty())
			.last()
			.map(SmolStr::new)
	}

	/// Whether a person may type here, as its `contenteditable` says:
	/// `Some(false)` for `false`, `Some(true)` for an empty value, `true` or
	/// `plaintext-only`, and `None` when absent or unrecognised, which
	/// inherits its parent's.
	pub fn content_editable(&self) -> Option<bool> {
		match self.attribute("contenteditable")?.value {
			Value::Null => Some(true),
			Value::Bool(editable) => Some(*editable),
			Value::Str(value) => match value.as_str() {
				"" | "true" | "plaintext-only" => Some(true),
				"false" => Some(false),
				_ => None,
			},
			_ => None,
		}
	}

	/// The columns a table cell spans, as its `colspan` says: 1 when absent,
	/// zero or unparseable, and at most 1000, as HTML's table model reads it.
	pub fn colspan(&self) -> u32 { self.positive("colspan", 1000) }

	/// The rows a table cell spans, as its `rowspan` says: 1 when absent,
	/// zero or unparseable, and at most 65534, as HTML's table model reads
	/// it.
	pub fn rowspan(&self) -> u32 { self.positive("rowspan", 65534) }

	/// The columns a `col` or `colgroup` is, as its `span` says: 1 when
	/// absent, zero or unparseable, and at most 1000, as HTML's table model
	/// reads it.
	pub fn columns(&self) -> u32 { self.positive("span", 1000) }

	/// The attribute `key` as a count of at least 1 and at most `most`.
	fn positive(&self, key: &str, most: u32) -> u32 {
		self.attribute_string(key)
			.trim()
			.parse::<u32>()
			.ok()
			.filter(|span| *span > 0)
			.unwrap_or(1)
			.min(most)
	}

	/// The first attribute named `key`.
	pub fn attribute<'b>(&'b self, key: &str) -> Option<&'b AttributeView<'a>> {
		self.attributes
			.iter()
			.find(|attr| attr.attribute.as_str() == key)
	}

	/// The event handler attributes, those named `on*`.
	pub fn events(&self) -> impl Iterator<Item = &AttributeView<'a>> {
		self.attributes
			.iter()
			.filter(|attr| attr.attribute.is_event())
	}

	/// Whether the element is in the interactive `state`.
	pub fn contains_state(&self, state: &ElementState) -> bool {
		self.state.map(|s| s.contains(state)).unwrap_or(false)
	}

	/// Whether any visible class is `class`, see [`Self::class_names`].
	pub fn contains_class(&self, class: &str) -> bool {
		self.class_names().iter().any(|name| name == class)
	}

	/// `true` if any visible class matches the given [`ClassName`]. Prefer this
	/// over [`Self::contains_class`] when asserting against the shared
	/// class-name constants.
	pub fn contains_class_name(&self, class: &ClassName) -> bool {
		self.contains_class(&class.as_selector())
	}

	/// Iterate every class name visible to selector matching, see
	/// [`Self::class_names`].
	pub fn iter_classes(&self) -> impl Iterator<Item = SmolStr> + '_ {
		self.class_names().iter().cloned()
	}

	/// Every class name visible to selector matching, combining the `class`
	/// attribute (a space-separated string *or* a list of strings, eg
	/// `class=["color-box", "primary"]`) with names stored in the [`Classes`]
	/// component, collected once per view.
	pub fn class_names(&self) -> &[SmolStr] {
		self.class_names.get_or_init(|| {
			let mut names = self
				.attribute("class")
				.map(|attr| class_attr_names(attr.value))
				.unwrap_or_default();
			if let Some(classes) = self.classes {
				names.extend(classes.iter().map(ClassName::as_selector));
			}
			names
		})
	}

	/// The one `class` attribute a sink writes: every visible class name
	/// ([`Self::iter_classes`]) sorted and deduplicated, or `None` when there
	/// are none, so the served page and the painted one agree.
	pub fn class_attribute(&self) -> Option<String> {
		Self::join_classes(self.iter_classes())
	}

	/// Join class `names` into one attribute value, sorted and deduplicated,
	/// or `None` when there are none.
	pub fn join_classes(
		names: impl IntoIterator<Item = SmolStr>,
	) -> Option<String> {
		let mut classes: Vec<SmolStr> = names.into_iter().collect();
		classes.sort();
		classes.dedup();
		(!classes.is_empty()).then(|| classes.join(" "))
	}

	/// The attribute `key` as a [`String`], empty where absent.
	pub fn attribute_string(&self, key: &str) -> String {
		self.attribute(key)
			.map(|attr| attr.value.to_string())
			.unwrap_or_default()
	}

	/// An `<option>`'s submission value: its `value` attribute, falling back
	/// to its label text like a browser.
	pub fn option_value(&self) -> String {
		let value = self.attribute_string("value");
		match value.is_empty() {
			true => self.option_label(),
			false => value,
		}
	}

	/// An `<option>`'s visible label: its inner text, falling back to its
	/// `value` attribute.
	pub fn option_label(&self) -> String {
		self.inner_text
			.and_then(|(_, value)| value.as_str().ok())
			.map(|label| label.to_string())
			.unwrap_or_else(|| self.attribute_string("value"))
	}
}

/// A view of one tag's elements, its attributes read as typed fields.
pub trait TypedElementView<'a>: Sized {
	/// The tag this view reads.
	const TAG: &'static str;
	/// The view of `el`, whose tag is already [`Self::TAG`].
	fn from_element_view_unchecked(
		el: ElementView<'a>,
	) -> Result<Self, FromElementError>;
}

/// An `<ol>`, its `start` read.
pub struct OrderedListView<'a> {
	/// The list element.
	pub element: ElementView<'a>,
	/// Extract the `start` attribute as a `usize` for ordered lists.
	/// Defaults to `1` when absent or not numeric.
	pub start: usize,
}

impl<'a> TypedElementView<'a> for OrderedListView<'a> {
	/// The HTML tag this view corresponds to, used for type checking
	/// by [`ElementView::try_as`]
	const TAG: &'static str = "ol";
	fn from_element_view_unchecked(
		element: ElementView<'a>,
	) -> Result<Self, FromElementError> {
		let start = element
			.attribute("start")
			.and_then(|attr| match attr.value {
				Value::Uint(num) => Some(*num as usize),
				Value::Int(num) => Some(*num as usize),
				// as markup writes it, ie a markdown list from `2.`
				Value::Str(text) => text.trim().parse().ok(),
				_ => None,
			})
			.unwrap_or(1);
		Ok(Self { element, start })
	}
}

#[derive(Debug, thiserror::Error)]
/// Why an [`ElementView`] is not a [`TypedElementView`].
pub enum FromElementError {
	/// The element's tag is another.
	#[error("expected element with tag '{expected}', but found '{found}'")]
	TagMismatch {
		/// The tag the view reads.
		expected: &'static str,
		/// The element's tag.
		found: String,
	},
}

impl FromElementError {
	/// A [`Self::TagMismatch`].
	pub fn tag_mismatch(expected: &'static str, found: &str) -> Self {
		Self::TagMismatch {
			expected,
			found: found.to_string(),
		}
	}
}

/// An `<a>`, its `href` read.
pub struct LinkView<'a> {
	/// The link element.
	pub element: ElementView<'a>,
	/// Its `href`, empty where absent.
	pub href: &'a str,
}

impl<'a> TypedElementView<'a> for LinkView<'a> {
	const TAG: &'static str = "a";
	fn from_element_view_unchecked(
		element: ElementView<'a>,
	) -> Result<Self, FromElementError> {
		let href = element
			.attribute("href")
			.and_then(|attr| attr.value.as_str().ok())
			.unwrap_or("");

		Ok(Self { element, href })
	}
}

#[derive(Clone)]
/// One attribute of an [`ElementView`].
pub struct AttributeView<'a> {
	/// The entity of this attribute.
	pub entity: Entity,
	/// The attribute component.
	pub attribute: &'a Attribute,
	/// The value for this attribute.
	pub value: &'a Value,
}

impl<'a> AttributeView<'a> {
	/// The attribute's name.
	pub fn key(&self) -> &str { &self.attribute }
}

/// The class names a `class` attribute carries: a space-separated string
/// (`class="a b"`) splits on whitespace, while a list value
/// (`class=["color-box", "primary"]`, eg from embedded markup) yields each
/// string item. Any other value kind contributes nothing.
fn class_attr_names(value: &Value) -> Vec<SmolStr> {
	match value {
		Value::List(items) => items
			.iter()
			.filter_map(|item| item.as_str().ok())
			.map(SmolStr::from)
			.collect(),
		_ => value
			.as_str()
			.ok()
			.map(|text| text.split_whitespace().map(SmolStr::from).collect())
			.unwrap_or_default(),
	}
}
