//! The literal an element's own [`InlineTokens`] are authored as, what
//! `bx:token:<name>` rewrites to:
//!
//! ```html
//! <div bx:token:display=Flex bx:token:max-width=Rem(40.0)/>
//! <div {InlineTokens{display:Flex, max-width:Rem(40.0)}}/>
//! ```
//!
//! Each field is a token by the name [`TokenNames`] installs and its value
//! in the BSX value grammar, read through the same declaration surface as
//! `<Rule>` ([`parse_declaration`]), so a value parses identically to the
//! typed `Rule::with_value`.
use crate::prelude::*;
use crate::style::parse_declaration;
use beet_core::prelude::*;

impl InlineTokens {
	/// The tokens the literal `source` declares, ie `{display:Flex}`.
	///
	/// # Errors
	/// Errors on a malformed literal, a name no token holds or a value its
	/// type refuses.
	pub fn parse(source: &str) -> Result<Self> {
		let ValueExpr::Literal(literal) = ValueExpr::parse_str(source)? else {
			bevybail!("`{source}` declares no tokens, ie `{{display:Flex}}`");
		};
		Self::from_literal(&literal)?.ok_or_else(|| {
			bevyhow!("`{source}` declares no tokens, ie `{{display:Flex}}`")
		})
	}

	/// The tokens `literal` declares, its every field a token by name, ie
	/// `{display:Flex}`, `None` for the stored form, `{declarations:..}`,
	/// which builds structurally.
	///
	/// # Errors
	/// Errors on a name no token holds or a value its type refuses.
	pub fn from_literal(literal: &DataLiteral) -> Result<Option<Self>> {
		let fields = match literal {
			DataLiteral::Struct(fields) => fields,
			DataLiteral::Enum(NamedLiteral {
				fields: NamedFields::Struct(fields),
				..
			}) => fields,
			DataLiteral::Enum(NamedLiteral {
				fields: NamedFields::Unit,
				..
			}) => return Self::default().xsome().xok(),
			_ => return Ok(None),
		};
		if let [(name, _)] = fields.as_slice()
			&& name == "declarations"
		{
			return Ok(None);
		}
		let mut tokens = Self::default();
		for (name, literal) in fields {
			let (token, value) = parse_declaration("bx:token", name, literal)?;
			tokens.declarations.insert(token.key().clone(), value);
		}
		tokens.xsome().xok()
	}

	/// Teaches every authoring seam that inline tokens are written by
	/// name, `{InlineTokens{display:Flex}}`.
	pub(crate) fn register_literal() {
		LiteralParser::register::<Self>(
			LiteralParser::new(|_: &Value| Ok(None::<Self>))
				.with_literal(Self::from_literal)
				.with_hint("tokens by name, ie `{display:Flex}`"),
		);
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

	/// Spawn `markup` (a single element carrying `bx:token`) into a Material
	/// world, answering the built element.
	fn inline_tokens_world(markup: &str) -> (World, Entity) {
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
		let style = world.entity(element).get::<InlineTokens>().unwrap();
		match style.get(&token.into()).unwrap() {
			TokenValue::Value(value) => value.into_typed::<T::Value>().unwrap(),
			TokenValue::Token(token) => panic!("a token, {token}"),
		}
	}

	/// Spawn `markdown` under a fresh root, answering the root.
	#[cfg(feature = "markdown")]
	fn mdx_world(mdx: &str) -> (World, Entity) {
		let mut world =
			(ParsePlugin, MaterialStylePlugin::default()).into_world();
		let root = world.spawn_empty().id();
		ParseContext::new(
			&mut world.entity_mut(root),
			&MediaBytes::new_str(MediaType::Mdx, mdx),
		)
		.parse()
		.unwrap();
		world.flush();
		(world, root)
	}

	/// An intent is declared as a style property is, its binding an alias to
	/// a board's binding token or the controls themselves.
	#[beet_core::test]
	fn declares_an_intent() {
		let mut world =
			(MaterialStylePlugin::default(), StylePlugin, IntentPlugin)
				.into_world();
		let body = BsxParser::body(
			&world,
			r#"<div>
				<button bx:token:activate=$token:PrimaryInput bx:token:display=Flex/>
				<button bx:token:activate="Shift+Enter"/>
				<button bx:token:activate=["ButtonA","Space"]/>
			</div>"#,
		)
		.unwrap();
		let root = world.spawn_template(body).unwrap().id();
		world.flush();
		let buttons = world
			.entity(root)
			.get::<Children>()
			.unwrap()
			.iter()
			.collect::<Vec<_>>();
		let activate = |world: &World, entity: Entity| {
			world
				.entity(entity)
				.get::<InlineTokens>()
				.unwrap()
				.get(&Activate.into())
				.unwrap()
				.clone()
		};
		activate(&world, buttons[0]).xpect_eq(TokenValue::token(PrimaryInput));
		declared(&world, buttons[1], Activate)
			.xpect_eq(Binding::parse("Shift+Enter").unwrap());
		declared(&world, buttons[2], Activate)
			.xpect_eq(Binding::parse("ButtonA, Space").unwrap());
	}

	/// The declarations are stored on the element, parsed, and mint no class
	/// or rule.
	#[beet_core::test]
	fn stores_parsed_declarations() {
		let (world, element) = inline_tokens_world(
			r#"<div bx:token:display=Flex bx:token:flex-direction=Vertical bx:token:align-items=Center bx:token:max-width=Rem(40.0)/>"#,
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

	/// A `bx:token` directive on a block element embedded in **mdx** lowers
	/// as in `.bsx`. Regression for the markdown path silently dropping the
	/// directive (the hero stayed unstyled on the landing page).
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	fn lowers_in_mdx() {
		let (world, root) = mdx_world(
			"<div bx:token:display=Flex bx:token:max-width=Rem(40.0)>inner</div>",
		);
		let div = world.entity(root).get::<Children>().unwrap()[0];
		declared(&world, div, style::properties::MaxWidth)
			.xpect_eq(style::Length::Rem(40.0));
	}

	/// Two distinct directives embedded in **mdx** each keep their own.
	/// Regression for the span collision, where a markdown fragment's span is
	/// relative to its own html block and the second directive was dropped.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	fn keeps_two_apart_in_mdx() {
		let (world, root) = mdx_world(
			"<div bx:token:max-width=Rem(10.0)>a</div>\n\n\
			 <div bx:token:max-width=Rem(20.0)>b</div>",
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
		let (mut world, root) = inline_tokens_world(
			r#"<div><p bx:token:max-width=Rem(20.0)/><p bx:token:max-width=Rem(20.0)/></div>"#,
		);
		let paragraphs = world.entity(root).get::<Children>().unwrap().to_vec();
		let class = |world: &World, entity: Entity| {
			world.entity(entity).get::<InlineTokens>().unwrap().class()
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
		let world = (MaterialStylePlugin::default(), StylePlugin).into_world();
		BsxParser::body(&world, r#"<div bx:token:not-a-prop=Flex/>"#)
			.unwrap_err()
			.to_string()
			.xpect_contains("no token this build names");
	}

	/// A paint binds a design token as the paint of it.
	#[beet_core::test]
	fn binds_a_token_in_a_paint() {
		// a token is named once a world installs the style system
		let _world = MaterialStylePlugin::world();
		let ValueExpr::Literal(literal) =
			ValueExpr::parse_str("{fill:$token:Primary}").unwrap()
		else {
			panic!("a literal");
		};
		let style = InlineTokens::from_literal(&literal).unwrap().unwrap();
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
		let (mut world, _) = inline_tokens_world(
			r#"<Entity>
	<Rule tag="div" max-width=Rem(10.0)/>
	<div bx:token:max-width=Rem(20.0)/>
</Entity>"#,
		);
		let div = world
			.query_filtered::<Entity, With<InlineTokens>>()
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
			.get_mut::<InlineTokens>(div)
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
			inline_tokens_world(r#"<div bx:token:max-width=Rem(12.0)/>"#);
		let bytes = TemplateSaver::new()
			.save_roots(&mut world, MediaType::Json, [element])
			.unwrap();
		bytes
			.as_utf8()
			.unwrap()
			.xref()
			.xpect_contains(DefId::of::<InlineTokens>().as_str());
		let mut loaded = MaterialStylePlugin::world();
		let element = TemplateLoader::new(&mut loaded).load(&bytes).unwrap()[0];
		loaded.flush();
		declared(&loaded, element, style::properties::MaxWidth)
			.xpect_eq(style::Length::Rem(12.0));
	}
}
