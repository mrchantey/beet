//! [`SvgRasterMarkup`], an `<svg>` written as a rasterizer reads it.
use crate::prelude::*;
use crate::style::properties::*;
use crate::style::*;
use beet_core::prelude::*;
use bevy::math::StableInterpolate;

/// An `<svg>` and its tree written as a standalone file a rasterizer reads,
/// which reads no css: each element's looks written in from the cascade as
/// presentation attributes, each tone variable and color mix resolved to hex from the
/// tones its user wears, in svg's namespace, and sized from its view where it sets
/// no width or height. The terminal draws an inline `<svg>` from it, typed
/// shapes and raw markup alike.
#[derive(SystemParam)]
pub struct SvgRasterMarkup<'w, 's> {
	writer: XmlWriter<'w, 's>,
	looks: SvgLooks<'w, 's>,
	elements: ElementQuery<'w, 's>,
}

impl SvgRasterMarkup<'_, '_> {
	/// The css width an `<svg>` sizing itself by its view alone is drawn at,
	/// wide enough to fill a line, as the web fills its column.
	const DEFAULT_WIDTH: f32 = 640.;

	/// `entity`'s `<svg>` and its tree as a rasterizer reads it, `None` for
	/// an entity that is no `<svg>`.
	pub fn write(&self, entity: Entity) -> Option<String> {
		let element = self.elements.get(entity).ok()?;
		(element.tag() == "svg").then_some(())?;
		let memo = core::cell::RefCell::new(CascadeMemo::default());
		let markup = self.writer.write_with(entity, &|node| {
			self.looks.attributes(
				node,
				node == entity,
				SvgPaints::Hex,
				&mut memo.borrow_mut(),
			)
		});
		self.resolve(entity, &Self::standalone(&element, markup))
			.xsome()
	}

	/// `entity`'s attributes as [`Self::write`] writes its element: its own,
	/// each look its cascade declares written over its own of that name, and
	/// every paint in the form `paints` asks. The `root` of a picture also
	/// takes the face the page gives it. An element's text and children are
	/// its own to read.
	pub fn attributes(
		&self,
		entity: Entity,
		root: bool,
		paints: SvgPaints,
	) -> Vec<(SmolStr, String)> {
		let Ok(element) = self.elements.get(entity) else {
			return Vec::new();
		};
		let looks = self.looks.attributes(
			entity,
			root,
			paints,
			&mut CascadeMemo::default(),
		);
		let own = element
			.attributes
			.iter()
			.filter(|own| !looks.iter().any(|(key, _)| key == own.key()))
			.map(|own| {
				let value = match own.value.is_null() {
					true => String::new(),
					false => own.value.to_string(),
				};
				(SmolStr::new(own.key()), value)
			})
			.collect::<Vec<_>>();
		own.into_iter()
			.chain(looks)
			.map(|(key, value)| match paints {
				SvgPaints::Hex => (key, self.resolve(entity, &value)),
				SvgPaints::ToneVariables => (key, value),
			})
			.collect()
	}

	/// `text` with each tone variable and color mix resolved to hex from the
	/// tones `entity`'s user wears, each to its fallback where none applies.
	fn resolve(&self, entity: Entity, text: &str) -> String {
		match self.looks.tones.tones(entity) {
			Some(tones) => tones.resolve_variables(text),
			None => Paint::resolve_text(text, &|_| None),
		}
	}

	/// `markup`, the tree of the `<svg>` `element` written whole, as a file:
	/// in svg's namespace, and sized from its view where it sets no width or
	/// height.
	fn standalone(element: &ElementView, markup: String) -> String {
		let mut root = String::new();
		if element.attribute("xmlns").is_none() {
			root.push_str(r#" xmlns="http://www.w3.org/2000/svg""#);
		}
		let view = element
			.attribute_string("viewBox")
			.split(|ch: char| ch.is_whitespace() || ch == ',')
			.filter_map(|number| number.parse::<f32>().ok())
			.collect::<Vec<_>>();
		let unsized_ = element.attribute("width").is_none()
			&& element.attribute("height").is_none();
		if let ([.., width, height], true) = (view.as_slice(), unsized_)
			&& *width > 0.
		{
			let scale = Self::DEFAULT_WIDTH / width;
			root.push_str(&format!(
				r#" width="{}" height="{}""#,
				Self::DEFAULT_WIDTH,
				height * scale
			));
		}
		match markup.strip_prefix("<svg") {
			Some(rest) => format!("<svg{root}{rest}"),
			None => markup,
		}
	}
}

/// How [`SvgRasterMarkup::attributes`] writes a paint.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SvgPaints {
	/// Plain hex, or `none`, every token, tone variable and color mix
	/// resolved from the tones its user wears, as a rasterizer reads it.
	#[default]
	Hex,
	/// Each paint that follows a palette tone, through any alias, written as
	/// that tone's variable with its hex as the fallback, ie
	/// `var(--org-beet-ui-themeTones-primary-40, #006C4F)`, and a mix of two
	/// as their `color-mix`, so a page's theme reaches it wherever the svg
	/// sits inline, while anything else stays plain hex. A tone's variable is
	/// the one name no build changes ([`ThemeTones::variable`]).
	ToneVariables,
}

/// The looks the style system gives each element of an svg, written as the
/// presentation attributes a rasterizer reads, since a raster reads no sheet,
/// state or variable: each property the element's own cascade declares, a
/// rule's, a class's or its [`InlineTokens`]'s, with every paint resolved to
/// plain hex from the tones its user wears ([`UserTonesQuery`]). What an
/// element inherits it reads from
/// its parent as svg does, so only what it declares is written, and the root
/// takes the face the page gives it, as an inline svg's text inherits it.
#[derive(SystemParam)]
struct SvgLooks<'w, 's> {
	rules: RuleSetQuery<'w, 's>,
	css_map: Res<'w, CssTokenMap>,
	tones: UserTonesQuery<'w, 's>,
}

impl SvgLooks<'_, '_> {
	/// The properties an svg element's looks are drawn by.
	fn tokens() -> [Token; 15] {
		[
			FillProp.into(),
			FillOpacityProp.into(),
			FillRuleProp.into(),
			StrokeProp.into(),
			StrokeWidthProp.into(),
			StrokeCapProp.into(),
			StrokeJoinProp.into(),
			StrokeDashProp.into(),
			StrokeDashOffsetProp.into(),
			StrokeOpacityProp.into(),
			OpacityProp.into(),
			TextAnchorProp.into(),
			FontSize.into(),
			FontFamilyProp.into(),
			FontWeightProp.into(),
		]
	}

	/// The properties the root of a standalone raster takes from the page
	/// it sits in. A size is no part of it, the page's measured in pixels
	/// where the picture's are units of its plane.
	fn inherited_tokens() -> [Token; 2] {
		[FontFamilyProp.into(), FontWeightProp.into()]
	}

	/// `entity`'s declared looks as attributes, each paint as `paints` asks,
	/// and as the `root` of a raster its inherited face, `memo` shared across
	/// one tree.
	fn attributes(
		&self,
		entity: Entity,
		root: bool,
		paints: SvgPaints,
		memo: &mut CascadeMemo,
	) -> Vec<(SmolStr, String)> {
		let mut attributes = Vec::new();
		for token in Self::tokens() {
			let inherited = root && Self::inherited_tokens().contains(&token);
			if !inherited && self.rules.cascade(entity, &token, memo).is_none()
			{
				continue;
			}
			let Some(value) = self.rules.resolve_untyped(entity, &token, memo)
			else {
				continue;
			};
			// a paint is plain hex, or `none`, by the time a raster reads it
			let value = match token.schema().assert_eq_ty::<Paint>() {
				Ok(_) => value
					.into_serde::<Paint>()
					.ok()
					.and_then(|paint| match paints {
						SvgPaints::Hex => self.paint(entity, &paint, memo),
						SvgPaints::ToneVariables => {
							self.tone_paint(entity, &paint, memo)
						}
					})
					.and_then(|paint| Value::from_serde(&paint).ok()),
				Err(_) => Some(value),
			};
			attributes.extend(
				value
					.and_then(|value| self.declarations(&token, value))
					.into_iter()
					.flatten(),
			);
		}
		attributes
	}

	/// `paint` as a color or none, its tokens resolved for `entity` and its
	/// variables from the tones its user wears, `None` where it resolves to
	/// nothing.
	fn paint(
		&self,
		entity: Entity,
		paint: &Paint,
		memo: &mut CascadeMemo,
	) -> Option<Paint> {
		let tones = self.tones.tones(entity);
		let memo = core::cell::RefCell::new(memo);
		paint.resolve(
			&|token: &Token| {
				self.rules
					.resolve_untyped(entity, token, &mut memo.borrow_mut())?
					.into_registered::<Color>()
					.ok()
					.map(|color| color.to_srgba())
			},
			&|name: &str| tones?.variable_color(name),
		)
	}

	/// `paint` as [`SvgPaints::ToneVariables`] writes it: each token
	/// following a palette tone that tone's variable with its hex as the
	/// fallback, a mix of two their mix, and anything else as
	/// [`Self::paint`] resolves it.
	fn tone_paint(
		&self,
		entity: Entity,
		paint: &Paint,
		memo: &mut CascadeMemo,
	) -> Option<Paint> {
		match paint {
			Paint::Token(token) => self.tone_token(entity, entity, token, memo),
			Paint::Variable { name, .. }
				if self
					.tones
					.tones(entity)
					.and_then(|tones| tones.variable_color(name))
					.is_some() =>
			{
				Paint::Variable {
					name: name.clone(),
					fallback: Some(Box::new(self.paint(entity, paint, memo)?)),
				}
				.xsome()
			}
			Paint::Mix { from, to, share } => {
				let (from, to) = (
					self.tone_paint(entity, from, memo)?,
					self.tone_paint(entity, to, memo)?,
				);
				match (&from, &to) {
					(Paint::Color(_), Paint::Color(_)) => {
						from.interpolate_stable(&to, **share)
					}
					_ => Paint::Mix {
						from: Box::new(from),
						to: Box::new(to),
						share: *share,
					},
				}
				.xsome()
			}
			_ => self.paint(entity, paint, memo),
		}
	}

	/// `token` for `entity`, its alias chain walked from `at`, the entity
	/// declaring the hop before: the variable of the palette tone it reaches
	/// with that tone's hex as the fallback, else its plain color.
	fn tone_token(
		&self,
		entity: Entity,
		at: Entity,
		token: &Token,
		memo: &mut CascadeMemo,
	) -> Option<Paint> {
		let resolved = self.paint(entity, &Paint::Token(token.clone()), memo);
		if let Some((palette, tone)) = ThemeTones::tone_of(token.key()) {
			return Paint::Variable {
				name: ThemeTones::variable(palette, tone).to_string().into(),
				fallback: Some(Box::new(resolved?)),
			}
			.xsome();
		}
		match self.rules.declaration(at, token, memo)? {
			(at, TokenValue::Token(next)) => {
				self.tone_token(entity, at, &next, memo)
			}
			(_, TokenValue::Value(_)) => resolved,
		}
	}

	/// The css declarations `value` writes for `token`, each property and
	/// its value.
	fn declarations(
		&self,
		token: &Token,
		value: Value,
	) -> Option<Vec<(SmolStr, String)>> {
		let value = TokenValue::Value(TypedValue::from_value(
			value,
			token.schema().clone(),
		));
		CssRule::resolve(&self.css_map, token.key(), &value)
			.ok()?
			.into_declarations()
			.into_iter()
			.map(|(key, value)| (key.to_string().into(), value.to_string()))
			.collect::<Vec<_>>()
			.xsome()
	}
}
