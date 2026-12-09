//! The shapes every generated control is built from: the label row a leaf
//! wears, the labeled group a composite's rows sit in, the lift of a constructed
//! widget into child position, and the child path a nested control binds.
//!
//! Neutral between the arms ([`scalar_field`](super::scalar_field),
//! [`composite_field`](super::composite_field),
//! [`dependent_field`](super::dependent_field)), so none of them reaches into
//! another for a shape they all share.
use crate::prelude::*;
use beet_core::prelude::*;

/// What a generated field wears around its control: the label naming it and
/// the help text describing it, either absent.
///
/// The two travel together because where the help goes is the arm's call: a
/// leaf's sits under its control, a group's under its legend, so the struct
/// row that read both off a [`NamedFieldSchema`] cannot place it alone.
#[derive(Debug, Default, Clone)]
pub(super) struct FieldCaption {
	/// The label, ie the field's label hint or its humanized key.
	pub label: Option<String>,
	/// The help text, ie the field's description.
	pub hint: Option<String>,
}

impl FieldCaption {
	/// A caption with a label and no help text.
	pub fn label(label: impl Into<String>) -> Self {
		Self {
			label: Some(label.into()),
			hint: None,
		}
	}

	/// What a named field wears: its label and its description.
	pub fn of(named: &NamedFieldSchema) -> Self {
		Self {
			label: Some(field_label(named)),
			hint: named.description.as_ref().map(|hint| hint.to_string()),
		}
	}
}

/// Wrap a control in a `<label>` row (the key above its value, per the form
/// rules) with its help text under it, or pass it through uncaptioned.
pub(super) fn labeled<M>(
	FieldCaption { label, hint }: FieldCaption,
	widget: impl IntoSnippet<M>,
) -> Snippet {
	let field = match label {
		Some(label) => rsx! { <label>{label}{widget}</label> }.any_snippet(),
		None => Snippet::from_bundle(widget.into_snippet()),
	};
	hinted(hint, field)
}

/// The label a named field wears: its own hint verbatim, else its key made
/// readable.
///
/// A key is an identifier and reads like one — a form that asks for
/// `allow_additional` and `min_items` is showing its wiring. The schema's own
/// `label` still wins untouched, since an author who named a field meant it.
///
/// Deliberately unmarked for `required`: a field is required by default, so the
/// conventional `*` would land on almost every label and distinguish nothing.
/// The one place it matters — a commit that would leave existing rows invalid —
/// names the field in the editor's error line.
pub(super) fn field_label(named: &NamedFieldSchema) -> String {
	named
		.label
		.as_ref()
		.map(|label| label.to_string())
		.unwrap_or_else(|| humanize(&named.key))
}

/// An identifier as a person reads it: `on_missing` becomes `On missing`.
///
/// Sentence case rather than title case, because a key is a phrase (`allow
/// additional`), not a heading, and capitalising every word reads as a menu.
pub(super) fn humanize(key: &str) -> String {
	let spaced = key.replace(['_', '-'], " ");
	let mut chars = spaced.chars();
	match chars.next() {
		Some(first) => first.to_uppercase().chain(chars).collect(),
		None => spaced,
	}
}

/// Pair a generated field with its help text, rendered under the control.
///
/// A description is the one thing a schema says *to the person filling the
/// form*. The pair rides its own tight column so the form's row gap separates
/// fields rather than a field from its own help.
fn hinted(hint: Option<String>, field: Snippet) -> Snippet {
	match hint {
		None => field,
		Some(hint) => rsx! {
			<div {hint_column()}>
				{field}
				<small {hint_style()}>{hint}</small>
			</div>
		}
		.any_snippet(),
	}
}

/// The field-plus-help column: tight, so the help sits against its control.
fn hint_column() -> impl Bundle {
	inline_class![
		(style::common_props::DisplayProp, style::Display::Flex),
		(
			style::common_props::FlexDirectionProp,
			style::Direction::Vertical
		),
		(
			style::common_props::AlignItemsProp,
			style::AlignItems::Stretch
		),
	]
}

/// Help text: the muted, smaller voice a hint speaks in, so it reads as
/// guidance rather than as another field.
fn hint_style() -> impl Bundle {
	inline_class![
		Declaration::token(
			style::common_props::ForegroundColor,
			style::material::colors::OnSurfaceVariant
		),
		Declaration::token(
			style::common_props::FontSize,
			style::material::typography::FontSizeBodySmall
		),
	]
}

/// Wrap a composite's rows in a labeled group, its help text under the
/// legend, or pass them through when there is no label (the form's own top
/// level, which is already the group).
///
/// A `<fieldset>` named by its `<legend>`, the element HTML gives a group of
/// controls, so the label is the group's accessible name rather than a heading
/// in the page's outline. Unboxed (the web's reset strips a fieldset's own
/// border), since a list's rows already sit in cards and a box per group
/// would nest one inside each; a page wanting its groups outlined styles
/// `fieldset` itself. A collapsible group is the document's call, which
/// `ToggleSchemaEditor` makes by authoring its own `<details>`.
pub(super) fn group<M>(
	FieldCaption { label, hint }: FieldCaption,
	rows: impl IntoSnippet<M>,
) -> Snippet {
	let Some(label) = label else {
		return hinted(hint, Snippet::from_bundle(rows.into_snippet()));
	};
	let hint = hint.map(|hint| {
		rsx! { <small {hint_style()}>{hint}</small> }.any_snippet()
	});
	rsx! {
		<fieldset {group_style()}>
			<legend {group_title_style()}>{label}</legend>
			{hint}
			{rows}
		</fieldset>
	}
	.any_snippet()
}

/// A group's box: as narrow as its container allows, since a fieldset is
/// min-content wide by default, which overflows a narrow screen.
fn group_style() -> impl Bundle {
	inline_class![(style::common_props::MinWidth, style::Length::Rem(0.))]
}

/// A group's legend reads as a label, at body size and the heading's weight.
fn group_title_style() -> impl Bundle {
	inline_class![
		Declaration::token(
			style::common_props::FontSize,
			style::material::typography::FontSizeBodyLarge
		),
		Declaration::token(
			style::common_props::LineHeight,
			style::material::typography::LineHeightBodyLarge
		),
		Declaration::token(
			style::common_props::FontWeightProp,
			style::material::typography::WeightMedium
		),
	]
}

/// What an empty collection shows in place of its rows.
///
/// An empty list otherwise renders as *nothing*: a heading, a gap, and an add
/// button floating in space, which reads as a broken widget rather than an
/// empty one. Muted and italic, because it is the absence of content and must
/// never be mistaken for a value.
pub(in crate::widgets) fn empty_note(text: impl Into<String>) -> Snippet {
	let text = text.into();
	rsx! { <div {empty_note_style()}>{text}</div> }.any_snippet()
}

/// The empty note's voice.
fn empty_note_style() -> impl Bundle {
	inline_class![
		Declaration::token(
			style::common_props::ForegroundColor,
			style::material::colors::OnSurfaceVariant
		),
		(style::common_props::FontStyleProp, style::FontStyle::Italic),
	]
}

/// Lift a constructed widget into a child-position [`Snippet`], the
/// struct-literal twin of an `rsx!` `<Widget/>` tag — reached for here because a
/// dispatched arm passes `Option`s straight into optional props, which a tag
/// cannot express.
pub(super) fn widget(template: impl BuildTemplate) -> Snippet {
	Snippet::from_bundle(template.into_snippet_bundle())
}

/// The `name` a generated control submits under: its path, absent at the
/// root, since an empty `name` is HTML's nameless control, which a browser's
/// form data skips and so the gather does too.
pub(super) fn control_name(field: &FieldRef) -> Option<String> {
	match field.field_path.is_empty() {
		true => None,
		false => Some(field.field_path.to_string()),
	}
}

/// A child position of `field`: the same document, one segment deeper.
pub(super) fn child_field(
	field: &FieldRef,
	segment: impl Into<FieldSegment>,
) -> FieldRef {
	FieldRef {
		document: field.document.clone(),
		field_path: field.field_path.with_pushed(segment),
		on_missing: default(),
	}
}
