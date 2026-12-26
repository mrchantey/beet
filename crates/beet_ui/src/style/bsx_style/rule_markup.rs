//! The `<Rule>` markup tag, a named style [`Rule`] declared at runtime, and
//! the reader of `<Token>`
//! ([`DeclaredToken`](crate::prelude::DeclaredToken)), which shares its
//! selectors, its gates and its lifecycle, an owned rule in its nearest
//! scope's [`RuleSet`].
//!
//! `<Rule>` is the no-code analogue of a typed `Rule` registered in Rust. A site
//! declares its named rules in markup (eg a `styles.bsx` it includes) and they
//! land in the live [`RuleSet`] at build time, resolving on both the web and
//! terminal targets like any other rule. The tag renders nothing: it is a
//! [`DeclaredRule`], read off the whole element ([`FromElement`]) since its
//! attributes are declarations rather than fields, so the rule is data a scene
//! holds and lives exactly as long as that scene.
//!
//! ```html
//! <Rule class="design-row"
//!       display=Flex flex-wrap=Wrap align-items=Center
//!       column-gap=Rem(1.0) row-gap=Rem(1.0) />
//! <Rule class=["color-box", "primary"]
//!       background-color="$token:Primary" color="$token:OnPrimary" />
//! ```
//!
//! The selector comes from `class`/`tag`/`state`, narrowed to an element
//! under an ancestor of the classes `within` names, its gates from `media` and
//! `scheme` (`light`/`dark`, [`Rule::scheme`]); every other attribute
//! is a declaration whose key is a kebab property name
//! [`TokenNames::property`] and whose value is the BSX
//! enum form (`Flex`, `Rem(1.0)`), parsed identically to the typed
//! `Rule::with_value`. A `"$token:Name"` value is a token-to-token binding
//! (`Rule::with_token`) to a color role, a typography ref, a shape, a
//! palette tone or a token a document declares ([`DesignTokens`]), the
//! markup form of `color_scheme_rules`.
use crate::prelude::*;
use crate::style::TokenNames;
use beet_core::prelude::*;
use beet_scene::prelude::*;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;
use bevy::reflect::TypeRegistry;

/// A style rule declared by a markup `<Rule>` element and owned by that entity:
/// inserting it adds the rule to the [`RuleSet`] keyed by owner, and replacing or
/// despawning it removes the rule again. So a torn-down scene (a live-reload
/// rebuild) or a despawned per-request layout takes its rules with it, rather
/// than appending a stale copy on every build.
///
/// Reflected under the name it is authored by, `<Rule>`.
#[derive(Debug, Clone, Component, Reflect, Serialize, Deserialize)]
#[reflect(Component, FromElement, Serialize, Deserialize)]
#[reflect(opaque)]
#[type_path = "beet_ui"]
#[type_name = "Rule"]
#[component(on_insert = DeclaredRule::on_insert(), on_discard = DeclaredRule::on_discard())]
pub struct DeclaredRule(pub Rule);

impl FromElement for DeclaredRule {
	fn from_element(element: &BsxElement) -> Result<Self> {
		parse_rule(element).map(Self)
	}
}

impl DeclaredRule {
	fn on_insert() -> impl FnOnce(DeferredWorld, HookContext) {
		|mut world, cx| {
			if let Some(rule) = world
				.get::<DeclaredRule>(cx.entity)
				.map(|rule| rule.0.clone())
			{
				RuleSet::declare_owned(&mut world, cx.entity, rule);
			}
		}
	}

	fn on_discard() -> impl FnOnce(DeferredWorld, HookContext) {
		|mut world, cx| RuleSet::discard_owned::<Self>(&mut world, cx.entity)
	}
}

/// `<Token name value type/>` and `<Rule>`'s selector attributes,
/// selecting every element with none. Its literal is held in its serde
/// shape, typed as the token is inserted, where the type registry is in
/// reach.
impl FromElement for DeclaredToken {
	const BOUND_ATTRIBUTES: &'static [&'static str] = &["value"];

	fn from_element(el: &BsxElement) -> Result<Self> {
		const CONTEXT: &str = "<Token>";
		if !el.children.is_empty() {
			bevybail!(
				"`{CONTEXT}` declares a design token and cannot have children"
			);
		}
		if let Some(attr) = el.plain_attributes().find(|attr| {
			!is_selector_attr(&attr.key)
				&& !matches!(attr.key.as_str(), "name" | "value" | "type")
		}) {
			bevybail!(
				"`{CONTEXT}` takes `name`, `value`, `type`, `class`, `tag`, `state`, `within`, `media` and `scheme`, not `{}`",
				attr.key
			);
		}
		let required = |key: &str| {
			attr(el, key).ok_or_else(|| bevyhow!("`{CONTEXT}` needs `{key}`"))
		};
		let name = string_value(CONTEXT, required("name")?, "name")?;
		let value = required("value")?;
		let value = match (token_reference(value), value) {
			(Some(target), _) => DeclaredTokenValue::Alias(target.into()),
			(None, AttrValue::Expr(ValueExpr::Binding(_))) => {
				DeclaredTokenValue::Bound
			}
			(None, _) => attr_literal(CONTEXT, "value", value)?
				.xmap(|literal| {
					LiteralValues::new(
						&TypeRegistry::empty(),
						&DefIds::default(),
					)
					.literal_to_held(&literal)
				})
				.xmap(DeclaredTokenValue::Literal),
		};
		let mut token = DeclaredToken::new(name, value).with_selector(
			parse_selector(CONTEXT, el)?.unwrap_or(Selector::Any),
		);
		if let Some(r#type) = attr(el, "type") {
			token = token.with_type(type_name(CONTEXT, r#type)?);
		}
		if let Some(media) = parse_media(CONTEXT, el)? {
			token = token.with_media(media);
		}
		if let Some(scheme) = parse_scheme(CONTEXT, el)? {
			token = token.with_scheme(scheme);
		}
		token.xok()
	}
}

/// Build a [`Rule`] from a `<Rule>` element's attributes: the selector from
/// `class`/`tag`/`state`/`media`, one declaration per remaining attribute.
fn parse_rule(el: &BsxElement) -> Result<Rule> {
	const CONTEXT: &str = "<Rule>";
	if !el.children.is_empty() {
		bevybail!("`{CONTEXT}` declares a style rule and cannot have children");
	}
	let selector = parse_selector(CONTEXT, el)?.ok_or_else(|| {
		bevyhow!(
			"`{CONTEXT}` needs a selector, ie `class=`, `tag=`, or `state=`"
		)
	})?;
	let mut rule = Rule::new().with_selector(selector);
	if let Some(media) = parse_media(CONTEXT, el)? {
		rule = rule.with_media(media);
	}
	if let Some(scheme) = parse_scheme(CONTEXT, el)? {
		rule = rule.with_scheme(scheme);
	}
	let declarations = el
		.plain_attributes()
		.filter(|attr| !is_selector_attr(&attr.key))
		.map(|attr| (attr.key.as_str(), &attr.value));
	apply_declarations(rule, "<Rule>", declarations)
}

/// Apply a sequence of `(kebab-prop-name, value)` declarations onto `rule`,
/// each read by [`parse_declarations`], keeping the `<Rule>` tag in lockstep
/// with the typed `Rule::with_value` API.
///
/// `context` names the caller for error messages, eg `<Rule>`.
pub(crate) fn apply_declarations<'a>(
	mut rule: Rule,
	context: &str,
	declarations: impl IntoIterator<Item = (&'a str, &'a AttrValue)>,
) -> Result<Rule> {
	for (token, value) in parse_declarations(context, declarations)? {
		rule.insert(token, value)?;
	}
	Ok(rule)
}

/// Each `(kebab-prop-name, value)` attribute as its property token and
/// value, the body of the `<Rule>` tag, each read by [`parse_declaration`].
///
/// `context` names the caller for error messages, eg `<Rule>`.
pub(crate) fn parse_declarations<'a>(
	context: &str,
	declarations: impl IntoIterator<Item = (&'a str, &'a AttrValue)>,
) -> Result<Vec<(Token, TokenValue)>> {
	declarations
		.into_iter()
		.map(|(key, value)| {
			parse_declaration(context, key, &attr_literal(context, key, value)?)
		})
		.collect()
}

/// A declaration of the token named `key` as its token and value, shared
/// by a `<Rule>`'s attributes and an element's own [`InlineTokens`]. The
/// name resolves through [`TokenNames::property`] and the value is either a
/// `$token:Name` reference to a token ([`TokenResolver::bind`]) or a literal
/// parsed against the token's value type.
///
/// `context` names the caller for error messages, eg `<Rule>`.
///
/// [`TokenResolver::bind`]: crate::style::TokenResolver::bind
pub(crate) fn parse_declaration(
	context: &str,
	key: &str,
	literal: &DataLiteral,
) -> Result<(Token, TokenValue)> {
	let resolver = TokenNames::property(key).ok_or_else(|| {
		bevyhow!("`{context}`: `{key}` is no token this build names")
	})?;
	let value = match literal.as_token() {
		Some(name) => resolver.bind(name).map_err(|err| {
			bevyhow!("`{context}`: `{key}=$token:{name}`: {err}")
		})?,
		None => resolver.parse(literal)?,
	};
	(resolver.token.clone(), value).xok()
}

/// The selector attributes, which name the rule's target rather than a
/// declaration.
fn is_selector_attr(key: &str) -> bool {
	matches!(
		key,
		"class" | "tag" | "state" | "within" | "media" | "scheme"
	)
}

/// The [`Selector`] `class`/`tag`/`state` name, `None` where none is
/// given. Multiple of these compound into an [`Selector::AllOf`] (eg
/// `class="color-box" + class child`), and a `class=["a", "b"]` list is
/// itself an `AllOf` of class selectors. `within` names the classes of an
/// ancestor the element sits in, a [`Selector::descendant`], ie
/// `within="record-published" class="row-delete"`. `context` names the tag
/// for error messages, ie `<Rule>`.
fn parse_selector(context: &str, el: &BsxElement) -> Result<Option<Selector>> {
	let selector = parse_own_selector(context, el)?;
	let Some(value) = attr(el, "within") else {
		return Ok(selector);
	};
	let Some(selector) = selector else {
		bevybail!(
			"`{context}` `within` narrows a selector, so it needs `class=`, `tag=` or `state=` beside it"
		);
	};
	let mut ancestor = class_selectors(context, value)?;
	let ancestor = match ancestor.len() {
		1 => ancestor.remove(0),
		_ => Selector::AllOf(ancestor),
	};
	Ok(Some(Selector::descendant(ancestor, selector)))
}

/// The selector of the element itself, see [`parse_selector`].
fn parse_own_selector(
	context: &str,
	el: &BsxElement,
) -> Result<Option<Selector>> {
	let mut parts = Vec::new();
	if let Some(value) = attr(el, "class") {
		parts.extend(class_selectors(context, value)?);
	}
	if let Some(value) = attr(el, "tag") {
		parts.push(Selector::tag(string_value(context, value, "tag")?));
	}
	if let Some(value) = attr(el, "state") {
		parts.push(Selector::state(parse_state(&string_value(
			context, value, "state",
		)?)?));
	}
	match parts.len() {
		0 => Ok(None),
		1 => Ok(Some(parts.remove(0))),
		_ => Ok(Some(Selector::AllOf(parts))),
	}
}

/// The class selectors named by a `class` attribute: a single class, or every
/// class of a `["a", "b"]` list.
fn class_selectors(context: &str, value: &AttrValue) -> Result<Vec<Selector>> {
	match value {
		AttrValue::Str(class) => {
			Ok(vec![Selector::class(ClassName::string(class.as_str()))])
		}
		AttrValue::Expr(ValueExpr::Literal(DataLiteral::Scalar(
			Value::Str(class),
		))) => Ok(vec![Selector::class(ClassName::string(class.as_str()))]),
		AttrValue::Expr(ValueExpr::Literal(DataLiteral::List(items))) => items
			.iter()
			.map(|item| match item {
				DataLiteral::Scalar(Value::Str(class)) => {
					Ok(Selector::class(ClassName::string(class.as_str())))
				}
				_ => {
					bevybail!("`{context}` `class` list items must be strings")
				}
			})
			.collect(),
		_ => {
			bevybail!(
				"`{context}` `class` must be a string or a list of strings"
			)
		}
	}
}

/// Parse the `state` attribute value to an [`ElementState`], the markup form of
/// a `:hover`/`:focus`/… pseudo-class selector.
fn parse_state(state: &str) -> Result<ElementState> {
	match state {
		"hover" | "hovered" => Ok(ElementState::Hovered),
		"focus" | "focused" => Ok(ElementState::Focused),
		"active" | "pressed" => Ok(ElementState::Pressed),
		"dragged" => Ok(ElementState::Dragged),
		"disabled" => Ok(ElementState::Disabled),
		"selected" => Ok(ElementState::Selected),
		"target-current" | "in-view" => Ok(ElementState::InView),
		other => Ok(ElementState::Custom(other.into())),
	}
}

/// Parse the optional `media` attribute to a [`MediaQuery`] gate: one of the
/// keyword queries, or a width gate like `max-width: 1024px` (evaluated by the
/// browser via CSS and by the charcell cascade against its surface).
fn parse_media(context: &str, el: &BsxElement) -> Result<Option<MediaQuery>> {
	let Some(value) = attr(el, "media") else {
		return Ok(None);
	};
	let media = string_value(context, value, "media")?;
	match media.as_str() {
		"terminal" => Ok(Some(MediaQuery::Terminal)),
		"painted" => Ok(Some(MediaQuery::Painted)),
		"screen" => Ok(Some(MediaQuery::Screen)),
		"print" => Ok(Some(MediaQuery::Print)),
		"reduced-motion" => Ok(Some(MediaQuery::ReducedMotion)),
		other => match parse_max_width(other) {
			Some(media) => Ok(Some(media)),
			None => bevybail!(
				"`{context}` `media=\"{other}\"` is not a known media query (terminal/painted/screen/print/reduced-motion, or `max-width: 1024px`)"
			),
		},
	}
}

/// Parse the `scheme` gate, `light` or `dark` ([`Rule::scheme`]).
fn parse_scheme(context: &str, el: &BsxElement) -> Result<Option<ColorScheme>> {
	let Some(value) = attr(el, "scheme") else {
		return Ok(None);
	};
	let scheme = string_value(context, value, "scheme")?;
	match ColorScheme::parse(&scheme) {
		Some(scheme) => Ok(Some(scheme)),
		None => bevybail!(
			"`{context}` `scheme=\"{scheme}\"` is not a color scheme (light/dark)"
		),
	}
}

/// Parse a width-gated media value, `max-width: 1024px`, to
/// [`MediaQuery::MaxWidth`]. CSS-style parens and the `px` suffix are optional.
fn parse_max_width(value: &str) -> Option<MediaQuery> {
	let value = value.trim().trim_start_matches('(').trim_end_matches(')');
	let (key, px) = value.split_once(':')?;
	if key.trim() != "max-width" {
		return None;
	}
	px.trim()
		.trim_end_matches("px")
		.trim()
		.parse::<u32>()
		.ok()
		.map(MediaQuery::MaxWidth)
}

/// The token name a `$token:Name` attribute value references, quoted or
/// not.
fn token_reference(value: &AttrValue) -> Option<&str> {
	match value {
		AttrValue::Str(text) => text.strip_prefix(DataLiteral::TOKEN_PREFIX),
		AttrValue::Expr(ValueExpr::Literal(literal)) => literal.as_token(),
		_ => None,
	}
}

/// The literal of a declaration attribute, for parsing against the property's
/// value type. A bare flag, spread, or `@`/`$` binding is not a style value.
fn attr_literal(
	context: &str,
	key: &str,
	value: &AttrValue,
) -> Result<DataLiteral> {
	match value {
		AttrValue::Str(string) => {
			Ok(DataLiteral::Scalar(Value::Str(string.into())))
		}
		AttrValue::Expr(ValueExpr::Literal(literal)) => Ok(literal.clone()),
		_ => bevybail!(
			"`{context}`: `{key}` must be a literal style value, ie `Flex` or `Rem(1.0)`"
		),
	}
}

/// The first attribute named `key`, if present.
fn attr<'a>(el: &'a BsxElement, key: &str) -> Option<&'a AttrValue> {
	el.attributes
		.iter()
		.find(|attr| attr.key == key)
		.map(|attr| &attr.value)
}

/// The string value of an attribute expected to be a plain string.
fn string_value(
	context: &str,
	value: &AttrValue,
	key: &str,
) -> Result<SmolStr> {
	match value {
		AttrValue::Str(string) => Ok(string.into()),
		AttrValue::Expr(ValueExpr::Literal(DataLiteral::Scalar(
			Value::Str(string),
		))) => Ok(string.clone()),
		_ => bevybail!("`{context}` `{key}` must be a string"),
	}
}

/// The type a `type` attribute names, a string or a bare name, ie
/// `type=Length`.
fn type_name(context: &str, value: &AttrValue) -> Result<SmolStr> {
	match value {
		AttrValue::Expr(ValueExpr::Literal(DataLiteral::Enum(named)))
			if matches!(named.fields, NamedFields::Unit) =>
		{
			Ok(named.name.clone())
		}
		value => string_value(context, value, "type"),
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::style;
	use crate::style::material::MaterialStylePlugin;
	use crate::style::material::typography;

	/// Build a `<Rule>` markup string and return the single rule it inserted into
	/// the live [`RuleSet`] of a Material world.
	fn rule_from(markup: &str) -> Rule {
		let mut world = MaterialStylePlugin::world();
		let before = world.global().get::<RuleSet>().unwrap().rules().count();
		let body = BsxParser::body(&world, markup).unwrap();
		world.spawn_template(body).unwrap();
		world
			.global()
			.get::<RuleSet>()
			.unwrap()
			.rules()
			.nth(before)
			.cloned()
			.unwrap()
	}

	/// A `<Rule>` lives exactly as long as the scene declaring it: rebuilding the
	/// same document (a live-reload teardown + rebuild) replaces its rules
	/// rather than appending a second copy, and despawning it removes them.
	#[beet_core::test]
	fn rules_follow_their_declaring_scene() {
		let mut world = MaterialStylePlugin::world();
		let before = world.global().get::<RuleSet>().unwrap().rules().count();
		let markup = r#"<Rule class="probe" display=Flex/>"#;
		let spawn = |world: &mut World| {
			let body = BsxParser::body(world, markup).unwrap();
			world.spawn_template(body).unwrap().id()
		};
		let first = spawn(&mut world);
		world
			.global()
			.get::<RuleSet>()
			.unwrap()
			.rules()
			.count()
			.xpect_eq(before + 1);
		// a rebuild: the old scene goes, the new one declares the rule again
		world.entity_mut(first).despawn();
		world
			.global()
			.get::<RuleSet>()
			.unwrap()
			.rules()
			.count()
			.xpect_eq(before);
		let second = spawn(&mut world);
		world
			.global()
			.get::<RuleSet>()
			.unwrap()
			.rules()
			.count()
			.xpect_eq(before + 1);
		world.entity_mut(second).despawn();
		world
			.global()
			.get::<RuleSet>()
			.unwrap()
			.rules()
			.count()
			.xpect_eq(before);
	}

	/// A `<Rule>` inserted again on its entity replaces its rule in place,
	/// rather than the replaced one's removal taking the new one with it.
	#[beet_core::test]
	fn reinserting_replaces_the_rule() {
		let mut world = MaterialStylePlugin::world();
		let count = |world: &World| {
			world.global().get::<RuleSet>().unwrap().rules().count()
		};
		let before = count(&world);
		let rule = |class: &str| {
			DeclaredRule(Rule::new().with_selector(Selector::class(class)))
		};
		let entity = world.spawn(rule("first")).id();
		world.flush();
		world.entity_mut(entity).insert(rule("second"));
		world.flush();
		count(&world).xpect_eq(before + 1);
		world
			.global()
			.get::<RuleSet>()
			.unwrap()
			.rules()
			.last()
			.unwrap()
			.selector()
			.clone()
			.xpect_eq(Selector::class("second"));
	}

	/// The data [`Rule`] shares the `<Rule>` tag's short path once registered,
	/// as `bevy/reflect_auto_register` does in the CLI: the tag still resolves
	/// to the component rather than going unregistered.
	#[beet_core::test]
	fn tag_resolves_beside_the_data_rule() {
		let mut world = MaterialStylePlugin::world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Rule>();
		let before = world.global().get::<RuleSet>().unwrap().rules().count();
		let body =
			BsxParser::body(&world, r#"<Rule class="probe" display=Flex/>"#)
				.unwrap();
		world.spawn_template(body).unwrap();
		world
			.global()
			.get::<RuleSet>()
			.unwrap()
			.rules()
			.count()
			.xpect_eq(before + 1);
	}

	#[beet_core::test]
	fn design_row_matches_typed() {
		let rule = rule_from(
			r#"<Rule class="design-row" display=Flex flex-wrap=Wrap align-items=Center column-gap=Rem(1.0) row-gap=Rem(1.0)/>"#,
		);
		// same selector as `design_row_rule`
		rule.selector()
			.clone()
			.xpect_eq(Selector::class("design-row"));
		// representative declarations equal the typed `with_value` forms
		rule.get_typed::<style::Display>(
			&style::properties::DisplayProp.into(),
		)
		.unwrap()
		.xpect_eq(style::Display::Flex);
		rule.get_typed::<style::Length>(
			&style::properties::ColumnGapProp.into(),
		)
		.unwrap()
		.xpect_eq(style::Length::Rem(1.0));
		rule.get_typed::<style::Length>(&style::properties::RowGapProp.into())
			.unwrap()
			.xpect_eq(style::Length::Rem(1.0));
	}

	/// The flex factors and basis parse to the typed values the cascade maps
	/// into `LayoutStyle`, a bare integer factor included.
	#[beet_core::test]
	fn flex_props_match_typed() {
		let rule = rule_from(
			r#"<Rule class="item" flex-grow=1 flex-shrink=0.5 flex-basis=Rem(10.0)/>"#,
		);
		rule.get_typed::<f32>(&style::properties::FlexGrowProp.into())
			.unwrap()
			.xpect_eq(1.);
		rule.get_typed::<f32>(&style::properties::FlexShrinkProp.into())
			.unwrap()
			.xpect_eq(0.5);
		rule.get_typed::<style::Length>(
			&style::properties::FlexBasisProp.into(),
		)
		.unwrap()
		.xpect_eq(style::Length::Rem(10.0));
	}

	// the width forms all resolve to `MaxWidth`; keywords stay themselves
	#[beet_core::test]
	fn media_parses_max_width() {
		rule_from(
			r#"<Rule class="a" media="max-width: 1024px" display=None/>"#,
		)
		.media()
		.xpect_eq(Some(MediaQuery::MaxWidth(1024)));
		rule_from(
			r#"<Rule class="b" media="(max-width: 800px)" display=None/>"#,
		)
		.media()
		.xpect_eq(Some(MediaQuery::MaxWidth(800)));
		rule_from(r#"<Rule class="c" media="max-width:640" display=None/>"#)
			.media()
			.xpect_eq(Some(MediaQuery::MaxWidth(640)));
		rule_from(r#"<Rule class="d" media="terminal" display=None/>"#)
			.media()
			.xpect_eq(Some(MediaQuery::Terminal));
	}

	#[beet_core::test]
	fn scheme_parses() {
		rule_from(r#"<Rule class="a" scheme="dark" display=None/>"#)
			.scheme()
			.xpect_eq(Some(ColorScheme::Dark));
	}

	#[beet_core::test]
	fn within_narrows_to_a_descendant() {
		rule_from(
			r#"<Rule within="record-published" class="row-delete" display=None/>"#,
		)
		.selector()
		.clone()
		.xpect_eq(Selector::descendant(
			Selector::class("record-published"),
			Selector::class("row-delete"),
		));
	}

	#[beet_core::test]
	fn token_binding_resolves() {
		let rule = rule_from(
			r#"<Rule class=["color-box", "primary"] background-color="$token:Primary"/>"#,
		);
		rule.selector().clone().xpect_eq(Selector::AllOf(vec![
			Selector::class("color-box"),
			Selector::class("primary"),
		]));
		// the declaration is a token-to-token binding to the Primary role
		matches!(
			rule.get(&style::properties::BackgroundColor.into()),
			Ok(Some(TokenValue::Token(_)))
		)
		.xpect_true();
	}

	/// A typography ref binds like a color role, so a rule may wear the
	/// theme's monospace family.
	#[beet_core::test]
	fn typography_token_binding_resolves() {
		let rule = rule_from(
			r#"<Rule class="mono" font-family="$token:TypefaceMono"/>"#,
		);
		rule.get(&style::properties::FontFamilyProp.into())
			.unwrap()
			.unwrap()
			.clone()
			.xpect_eq(TokenValue::Token(typography::TypefaceMono.into()));
	}
}
