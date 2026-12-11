//! The text form of an [`InlineStyle`]'s declarations, what `bx:style`
//! rewrites to:
//!
//! ```html
//! <div bx:style="display=Flex flex-direction=Column align-items=Center
//!                max-width=Rem(40.0) margin-inline=Auto" />
//! ```
//!
//! Its value is space-separated `prop=value` pairs in the BSX enum-value
//! grammar, through the same declaration surface as `<Rule>`
//! ([`parse_declarations`]), so a value parses identically to the typed
//! `Rule::with_value`.
use crate::prelude::*;
use crate::style::parse_declarations;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;

impl InlineStyle {
	/// The inline style `source` declares, ie `display=Flex`.
	///
	/// # Errors
	/// Errors on an unknown property or a value its type refuses.
	pub fn parse(source: &str) -> Result<Self> {
		Self {
			declarations: Declarations::parse(source)?,
		}
		.xok()
	}
}

impl Declarations {
	/// The declarations `source` writes, ie `display=Flex max-width=Rem(40.0)`.
	///
	/// # Errors
	/// Errors on an unknown property or a value its type refuses.
	pub fn parse(source: &str) -> Result<Self> {
		let pairs = Self::pairs(source)?;
		let borrowed = pairs.iter().map(|(key, value)| (key.as_str(), value));
		parse_declarations("bx:style", borrowed)?
			.into_iter()
			.map(|(token, value)| (token.key().clone(), value))
			.collect::<BTreeMap<_, _>>()
			.xmap(Self)
			.xok()
	}

	/// Teaches every authoring seam that declarations are written as text,
	/// `{InlineStyle{declarations:"display=Flex"}}`.
	pub(crate) fn register_text() {
		LiteralParser::register::<Self>(
			LiteralParser::new(|value: &Value| match value {
				Value::Str(text) => Self::parse(text).map(Some),
				_ => Ok(None),
			})
			.with_hint("declarations, ie `display=Flex max-width=Rem(40.0)`"),
		);
	}

	/// Split `source` into `(kebab-prop-name, value)` pairs, parsing each
	/// value through the BSX value grammar ([`ValueExpr::parse_str`]) so
	/// `Flex` and `Rem(40.0)` reflect exactly as in the typed API. A
	/// `"$token:Name"` binding is kept as a string for
	/// [`parse_declarations`] to recognise.
	fn pairs(source: &str) -> Result<Vec<(SmolStr, AttrValue)>> {
		source
			.split_whitespace()
			.map(|pair| {
				let (key, raw) = pair.split_once('=').ok_or_else(|| {
					bevyhow!(
						"`bx:style`: `{pair}` must be a `prop=value` pair, \
						 ie `display=Flex`"
					)
				})?;
				let value = match raw.strip_prefix(Paint::TOKEN_PREFIX) {
					Some(_) => AttrValue::Str(raw.into()),
					None => AttrValue::Expr(ValueExpr::parse_str(raw)?),
				};
				Ok((SmolStr::from(key), value))
			})
			.collect()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::style;
	use crate::style::material::MaterialStylePlugin;
	use crate::style::*;
	use beet_core::prelude::*;
	use beet_scene::prelude::*;

	/// Spawn `markup` (a single element carrying `bx:style`) into a Material
	/// world, answering the built element.
	fn inline_style_world(markup: &str) -> (World, Entity) {
		let mut world =
			(MaterialStylePlugin::default(), StylePlugin).into_world();
		let body = BsxParser::body(&world, markup).unwrap();
		let element = world.spawn_template(body).unwrap().id();
		world.flush();
		(world, element)
	}

	/// The value `element`'s own style declares for `token`.
	fn declared<T>(world: &World, element: Entity, token: T) -> T::Value
	where
		T: TypedToken + Into<Token>,
		T::Value: bevy::reflect::Typed + serde::de::DeserializeOwned,
	{
		let style = world.entity(element).get::<InlineStyle>().unwrap();
		match style.get(&token.into()).unwrap() {
			TokenValue::Value(value) => value.into_typed::<T::Value>().unwrap(),
			TokenValue::Token(token) => panic!("a token, {token}"),
		}
	}

	/// Spawn `markdown` under a fresh root, answering the root.
	#[cfg(feature = "markdown")]
	fn markdown_world(markdown: &str) -> (World, Entity) {
		let mut world =
			(ParsePlugin, MaterialStylePlugin::default()).into_world();
		let root = world.spawn_empty().id();
		ParseContext::new(
			&mut world.entity_mut(root),
			&MediaBytes::new_markdown(markdown),
		)
		.parse()
		.unwrap();
		world.flush();
		(world, root)
	}

	/// The declarations are stored on the element, parsed, and mint no class
	/// or rule.
	#[beet_core::test]
	fn stores_parsed_declarations() {
		let (world, element) = inline_style_world(
			r#"<div bx:style="display=Flex flex-direction=Vertical align-items=Center max-width=Rem(40.0)"/>"#,
		);
		declared(&world, element, style::properties::DisplayProp)
			.xpect_eq(style::Display::Flex);
		declared(&world, element, style::properties::FlexDirectionProp)
			.xpect_eq(style::Direction::Vertical);
		declared(&world, element, style::properties::AlignItemsProp)
			.xpect_eq(style::AlignItems::Center);
		declared(&world, element, style::properties::MaxWidth)
			.xpect_eq(style::Length::Rem(40.0));
		world.entity(element).contains::<Classes>().xpect_false();
		world
			.global()
			.get::<RuleSet>()
			.unwrap()
			.rules()
			.any(|rule| *rule.origin() == RuleOrigin::Direct)
			.xpect_false();
	}

	/// A `bx:style` directive on a block element embedded in **markdown**
	/// lowers as in `.bsx`. Regression for the markdown path silently
	/// dropping the directive (the hero stayed unstyled on the landing page).
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	fn lowers_in_markdown() {
		let (world, root) = markdown_world(
			"<div bx:style=\"display=Flex max-width=Rem(40.0)\">inner</div>",
		);
		let div = world.entity(root).get::<Children>().unwrap()[0];
		declared(&world, div, style::properties::MaxWidth)
			.xpect_eq(style::Length::Rem(40.0));
	}

	/// Two distinct directives embedded in **markdown** each keep their own.
	/// Regression for the span collision, where a markdown fragment's span is
	/// relative to its own html block and the second directive was dropped.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	fn keeps_two_apart_in_markdown() {
		let (world, root) = markdown_world(
			"<div bx:style=\"max-width=Rem(10.0)\">a</div>\n\n\
			 <div bx:style=\"max-width=Rem(20.0)\">b</div>",
		);
		let kids = world.entity(root).get::<Children>().unwrap();
		declared(&world, kids[0], style::properties::MaxWidth)
			.xpect_eq(style::Length::Rem(10.0));
		declared(&world, kids[1], style::properties::MaxWidth)
			.xpect_eq(style::Length::Rem(20.0));
	}

	/// Two elements declaring alike each store their declarations and share
	/// one class the page's sheet mints once, and the terminal resolves both
	/// alike.
	#[cfg(feature = "template")]
	#[beet_core::test]
	fn two_alike_share_one_class() {
		let (mut world, root) = inline_style_world(
			r#"<div><p bx:style="max-width=Rem(20.0)"/><p bx:style="max-width=Rem(20.0)"/></div>"#,
		);
		let paragraphs = world.entity(root).get::<Children>().unwrap().to_vec();
		let class = |world: &World, entity: Entity| {
			world.entity(entity).get::<InlineStyle>().unwrap().class()
		};
		let shared = class(&world, paragraphs[0]);
		class(&world, paragraphs[1]).xpect_eq(shared.clone());
		crate::widgets::test_ext::render_world(&mut world, root)
			.matches(&format!("class=\"{}\"", shared.as_selector()))
			.count()
			.xpect_eq(2);
		world
			.with_state::<StyleQuery, _>(|style| {
				style.build_css(root, &CssBuilder::page(false))
			})
			.unwrap()
			.matches(&format!(".{} ", shared.as_selector()))
			.count()
			.xpect_eq(1);
		world.entity_mut(root).insert(FlexBuffer::new(40));
		world.run_schedule(PostParseTree);
		for paragraph in paragraphs {
			world
				.entity(paragraph)
				.get::<BoxStyle>()
				.unwrap()
				.max_width
				.xpect_eq(Some(style::Length::Rem(20.0)));
		}
	}

	#[beet_core::test]
	fn unknown_prop_errors() {
		InlineStyle::parse("not-a-prop=Flex")
			.unwrap_err()
			.to_string()
			.xpect_contains("not a known style property");
	}

	/// A paint binds a design token as the paint of it.
	#[beet_core::test]
	fn binds_a_token_in_a_paint() {
		let style = InlineStyle::parse("fill=$token:Primary").unwrap();
		match style.get(&style::properties::FillProp.into()).unwrap() {
			TokenValue::Value(value) => value.into_typed::<Paint>().unwrap(),
			TokenValue::Token(_) => panic!("a paint holds its token"),
		}
		.to_string()
		.xpect_eq("$token:Primary");
	}

	/// An element's own declaration outranks every rule, a direct one
	/// included, and a change to it re-resolves the element.
	#[beet_core::test]
	fn outranks_every_rule() {
		let (mut world, _) = inline_style_world(
			r#"<Fragment>
	<Rule tag="div" max-width=Rem(10.0)/>
	<div bx:style="max-width=Rem(20.0)"/>
</Fragment>"#,
		);
		let div = world
			.query_filtered::<Entity, With<InlineStyle>>()
			.single(&world)
			.unwrap();
		world
			.global_mut()
			.get_mut::<RuleSet>()
			.unwrap()
			.insert_rule(
				Rule::tag("div").with_origin(RuleOrigin::Direct).with_value(
					style::properties::MaxWidth,
					style::Length::Rem(30.0),
				),
			);
		let resolve = |world: &mut World| {
			world.with_state::<RuleSetQuery, _>(|rules| {
				rules.resolve(
					div,
					style::properties::MaxWidth,
					&mut CascadeMemo::default(),
				)
			})
		};
		resolve(&mut world).xpect_eq(Some(style::Length::Rem(20.0)));
		world
			.get_mut::<InlineStyle>(div)
			.unwrap()
			.insert_value(style::properties::MaxWidth, style::Length::Rem(25.0))
			.unwrap();
		resolve(&mut world).xpect_eq(Some(style::Length::Rem(25.0)));
	}

	/// The component is plain data, so a saved element keeps it and a load
	/// holds the same declarations.
	#[cfg(feature = "json")]
	#[beet_core::test]
	fn survives_a_save_and_a_load() {
		let (mut world, element) =
			inline_style_world(r#"<div bx:style="max-width=Rem(12.0)"/>"#);
		let bytes = TemplateSaver::new()
			.save_roots(&mut world, MediaType::Json, [element])
			.unwrap();
		bytes
			.as_utf8()
			.unwrap()
			.xref()
			.xpect_contains(DefId::of::<InlineStyle>().as_str());
		let mut loaded = MaterialStylePlugin::world();
		let element = TemplateLoader::new(&mut loaded).load(&bytes).unwrap()[0];
		loaded.flush();
		declared(&loaded, element, style::properties::MaxWidth)
			.xpect_eq(style::Length::Rem(12.0));
	}
}
