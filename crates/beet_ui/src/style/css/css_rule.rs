use crate::prelude::*;
use crate::style::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::reflect::Typed;

/// A resolved CSS rule: a predicate (selector) paired with a set of
/// property/value declarations, ready to be serialized to CSS text.
#[derive(Default, Get, SetWith)]
pub struct CssRule {
	selector: Selector,
	declarations: HashMap<CssKey, CssValue>,
	/// Optional `@media` gate carried over from the source [`Rule`]; when set,
	/// serialization wraps this rule in `@media (…) { … }`.
	media: Option<MediaQuery>,
	/// Optional scheme gate carried over from the source [`Rule`]; when set,
	/// serialization wraps this rule in `@scope (.scheme) to (.other) { … }`.
	scheme: Option<ColorScheme>,
	/// Whether it is the copy of a scheme's rule ([`in_scheme`](Self::in_scheme))
	/// for a page naming no scheme, which wears the one the system prefers:
	/// serialization wraps it in `@media (prefers-color-scheme: ..)`, and a
	/// `:root` of neither scheme's class stands for the class.
	is_preferred: bool,
	/// The source [`Rule`]'s cascade origin: a user agent rule serializes in
	/// `@layer user-agent`, a direct one's declarations `!important`.
	origin: RuleOrigin,
}

impl CssRule {
	/// Build a [`CssRule`] from a [`Rule`] by resolving each token declaration.
	pub fn from_rule(token_map: &CssTokenMap, rule: &Rule) -> Result<Self> {
		let selector = rule.selector().clone();
		let mut declarations = HashMap::default();
		for (key, value) in rule.declarations().iter() {
			let css_rule = Self::resolve(token_map, key, value)?;
			declarations.extend(css_rule.into_declarations());
		}
		Self::default()
			.with_selector(selector)
			.with_declarations(declarations)
			.with_media(*rule.media())
			.with_scheme(*rule.scheme())
			.with_origin(*rule.origin())
			.xok()
	}

	/// The scheme it is of, the one gating it or whose class alone it selects.
	pub fn in_scheme(&self) -> Option<ColorScheme> {
		self.scheme.or_else(|| self.selector.as_scheme())
	}

	/// The copy of a scheme's rule for a page naming no scheme, `None` of one
	/// in no scheme.
	pub fn preferred(&self) -> Option<Self> {
		self.in_scheme()?;
		Self {
			selector: self.selector.clone(),
			declarations: self.declarations.clone(),
			media: self.media,
			scheme: self.scheme,
			is_preferred: true,
			origin: self.origin,
		}
		.xsome()
	}

	/// Consumes this rule, returning its declarations map.
	pub fn into_declarations(self) -> HashMap<CssKey, CssValue> {
		self.declarations
	}

	/// Adds one declaration, replacing any of the same key.
	pub fn with_declaration(mut self, key: CssKey, value: CssValue) -> Self {
		self.declarations.insert(key, value);
		self
	}

	/// Keeps only the declarations `keep` admits.
	pub fn retain_declarations(
		&mut self,
		keep: impl FnMut(&CssKey, &mut CssValue) -> bool,
	) {
		self.declarations.retain(keep);
	}

	pub fn merge_any(&mut self, other: CssRule) {
		self.selector = self.selector.clone().merge_any(other.selector);
		self.declarations.extend(other.declarations);
	}

	/// Resolves a single token entry to a [`CssRule`].
	///
	/// Tokens are looked up by key in the [`CssTokenMap`], and a token a
	/// document declares ([`DesignTokens::declared`]) is the variable its key
	/// names, written in the css form of its value's schema
	/// ([`CssTokenMap::variable_css`]).
	///
	/// # Errors
	/// Errors where no resolver is registered for `key`, and for a declared
	/// token of a schema with no css form, naming both.
	///
	/// [`DesignTokens::declared`]: crate::style::material::DesignTokens::declared
	pub fn resolve(
		css_map: &CssTokenMap,
		key: &TokenKey,
		value: &TokenValue,
	) -> Result<Self> {
		if crate::style::material::DesignTokens::is_declared(key) {
			let schema = value.schema();
			let write = css_map.variable_css(schema).ok_or_else(|| {
				bevyhow!(
					"the declared token `{key}` holds a `{schema}`, which has no css form"
				)
			})?;
			return write(key, value);
		}
		css_map.get(key)?.as_css_rule(value)
	}

	/// Builds a rule from a token key and a typed value, using the key as the
	/// CSS variable name and appending property suffixes when needed.
	pub fn from_key_value<
		V: 'static
			+ Send
			+ Sync
			+ DeserializeOwned
			+ Typed
			+ TypedTokenKey
			+ AsCssValues,
	>(
		key: &TokenKey,
		value: &TokenValue,
	) -> Result<Self> {
		let key = CssVariable::from_token_key(&key);
		let values = CssValue::from_token_value::<V>(value)?;
		let suffixes = V::suffixes();
		let declarations = if suffixes.len() <= 1 {
			// no need for suffix for zero or one props
			key.xinto::<CssKey>().xvec()
		} else {
			if suffixes.len() != values.len() {
				bevybail!(
					"Property count mismatch:\nkeys: {suffixes:#?}\nvalues:{values:#?}",
				);
			}
			suffixes
				.into_iter()
				.map(|suffix| {
					key.with_suffix(suffix.to_string()).xinto::<CssKey>()
				})
				.collect::<Vec<_>>()
		};
		Self::default()
			.with_declarations(declarations.into_iter().zip(values).collect())
			.xok()
	}

	/// Builds a rule with explicit CSS property keys and a typed value.
	#[cfg(feature = "serde")]
	pub fn from_props_value<
		V: 'static
			+ Send
			+ Sync
			+ DeserializeOwned
			+ Typed
			+ TypedTokenKey
			+ AsCssValues,
	>(
		keys: Vec<CssKey>,
		value: &TokenValue,
	) -> Result<Self> {
		let values = CssValue::from_token_value::<V>(value)?;
		if keys.len() != values.len() {
			bevybail!(
				"Property count mismatch:\nkeys: {keys:#?}\nvalues:{values:#?}",
			);
		}
		Self::default()
			.with_declarations(keys.into_iter().zip(values).collect())
			.xok()
	}

	/// Serialize this rule's selector to CSS.
	///
	/// A css selector list (`a, b`) is only valid at the top level, so a nested
	/// [`Selector::AnyOf`] is distributed rather than emitted inline:
	/// `AllOf([AnyOf([button, .btn]), :hover])` is `button:hover, .btn:hover`,
	/// never `button, .btn:hover`, which would match every button.
	///
	/// ## Panics
	///
	/// Panics on a selector containing [`Selector::Entity`], which is resolved
	/// at runtime against the entity and has no CSS text form. Callers filter
	/// those out with [`Selector::has_entity`] before serializing.
	pub fn selector_to_css(&self) -> String {
		Self::selector_alternatives(&self.selector).join(", ")
	}

	/// The selector's disjunctive normal form: a list of alternatives with no
	/// inner `AnyOf`. `AllOf` and the combinators take the cartesian product of
	/// their parts' alternatives, `Not` applies De Morgan (`:not(a):not(b)`).
	fn selector_alternatives(rule: &Selector) -> Vec<String> {
		match rule {
			Selector::Any => vec!["*".to_string()],
			Selector::Root => vec![":root".to_string()],
			Selector::Entity(_) => unimplemented!(
				"`Selector::Entity` has no CSS form, it is applied at runtime to the entity. Filter with `Selector::has_entity` before serializing"
			),
			Selector::AnyOf(rules) => {
				rules.iter().flat_map(Self::selector_alternatives).collect()
			}
			// concatenated with no separator, ie `.input:focus` or `div.btn`
			Selector::AllOf(rules) => {
				rules.iter().fold(vec![String::new()], |acc, rule| {
					Self::product(&acc, &Self::selector_alternatives(rule), "")
				})
			}
			Selector::Tag(tag) => vec![tag.to_string()],
			Selector::Class(class) => {
				vec![format!(".{}", Self::escape_identifier(class))]
			}
			Selector::State(state) => vec![Self::state_to_css(state)],
			Selector::Attribute { key, value } => vec![match value {
				Some(value) => format!("[{}=\"{}\"]", key, value),
				None => format!("[{}]", key),
			}],
			// not (a or b) is not(a) and not(b)
			Selector::Not(inner) => Self::selector_alternatives(inner)
				.iter()
				.map(|alt| format!(":not({alt})"))
				.collect::<String>()
				.xvec(),
			// the descendant combinator, ie `ancestor descendant` (space-joined).
			Selector::Descendant {
				ancestor,
				descendant,
			} => Self::product(
				&Self::selector_alternatives(ancestor),
				&Self::selector_alternatives(descendant),
				" ",
			),
			// the direct-child combinator, ie `parent > child`.
			Selector::Child { parent, child } => Self::product(
				&Self::selector_alternatives(parent),
				&Self::selector_alternatives(child),
				" > ",
			),
		}
	}

	/// Serialize an identifier per CSSOM, so a class like `hl-type.builtin`
	/// is one class (`.hl-type\.builtin`), not the compound `.hl-type.builtin`.
	fn escape_identifier(ident: &str) -> String {
		let mut out = String::with_capacity(ident.len());
		let first = ident.chars().next();
		for (index, ch) in ident.chars().enumerate() {
			let leading_digit = ch.is_ascii_digit()
				&& (index == 0 || (index == 1 && first == Some('-')));
			match ch {
				'\0' => out.push('\u{FFFD}'),
				_ if leading_digit || ch.is_ascii_control() => {
					out.push_str(&format!("\\{:x} ", ch as u32))
				}
				'-' if ident.len() == 1 => out.push_str("\\-"),
				'-' | '_' => out.push(ch),
				_ if ch.is_ascii_alphanumeric() || !ch.is_ascii() => {
					out.push(ch)
				}
				_ => {
					out.push('\\');
					out.push(ch);
				}
			}
		}
		out
	}

	/// Every `left` alternative joined to every `right` alternative.
	fn product(left: &[String], right: &[String], joiner: &str) -> Vec<String> {
		left.iter()
			.flat_map(|left| {
				right
					.iter()
					.map(move |right| format!("{left}{joiner}{right}"))
			})
			.collect()
	}

	/// `Focused` is `:focus-visible`, not `:focus`: a click leaves a button
	/// focused until the next click, so `:focus` would ring the hamburger for as
	/// long as the drawer stays open. `:focus-visible` rings on Tab (the case the
	/// ring exists for) and, per the browser's heuristic, always on a text field.
	fn state_to_css(state: &ElementState) -> String {
		match state {
			ElementState::Hovered => ":hover".to_string(),
			ElementState::Focused => ":focus-visible".to_string(),
			ElementState::Pressed => ":active".to_string(),
			ElementState::Selected => "[aria-selected=\"true\"]".to_string(),
			ElementState::TargetCurrent => ":target-current".to_string(),
			ElementState::Dragged => "[data-dragging=\"true\"]".to_string(),
			ElementState::Disabled => ":disabled".to_string(),
			ElementState::Custom(_) => state
				.data_attribute()
				.map(|attribute| format!("[{attribute}]"))
				.unwrap_or_default(),
		}
	}
}

/// Writes a token whose key is a css variable, ie a declared one, as a
/// [`CssRule`] declaring that variable: [`CssRule::from_key_value`] of one
/// value type.
pub type VariableCss = fn(&TokenKey, &TokenValue) -> Result<CssRule>;

/// Converts a token value to a [`CssRule`].
pub trait AsCssRule {
	fn as_css_rule(&self, value: &TokenValue) -> Result<CssRule>;
	/// The fixed css name the token's variable takes in every sheet, which no
	/// [`FormatVariables`] touches: that of the record field the token is
	/// ([`CssVariable::of_field`]). `None` for a token named by the format.
	fn fixed_name(&self) -> Option<CssVariable> { None }
	/// Whether a sheet declares the token's variable only where something in
	/// it reads the variable, ie a palette tone no fixed tone is, so a sheet
	/// carries the tones it uses and no other.
	fn on_demand(&self) -> bool { false }
	/// The schema of the token's value and the css form any variable of that
	/// schema is written in, so a token declared at runtime with no resolver
	/// of its own, ie a `<Token>`'s, writes as this one does.
	fn variable_css(&self) -> Option<(ValueSchema, VariableCss)> { None }
}

/// Maps token keys to their [`AsCssRule`] resolvers, the variables of
/// tokens carrying a [fixed name](AsCssRule::fixed_name) to it, and each
/// value schema a registered token holds to its [css form](VariableCss).
#[derive(Default, Resource)]
pub struct CssTokenMap {
	resolvers: HashMap<TokenKey, Arc<dyn 'static + Send + Sync + AsCssRule>>,
	/// Each fixed token's full variable name, and the fixed name it carries.
	fixed: HashMap<CssVariable, CssVariable>,
	/// The full variable name of each fixed name, for a variable a value
	/// writes by hand, ie `var(--org-beet-ui-themeTones-primary-43)`.
	by_fixed: HashMap<CssVariable, CssVariable>,
	/// The full variable names of the [on demand](AsCssRule::on_demand)
	/// tokens.
	on_demand: HashSet<CssVariable>,
	/// The css form of each value schema a registered token holds.
	variables: HashMap<ValueSchema, VariableCss>,
}

impl CssTokenMap {
	/// Registers a CSS resolver keyed on `T`'s def id.
	pub fn insert<T: 'static + Send + Sync + TypedTokenKey + AsCssRule>(
		self,
		token: T,
	) -> Self {
		self.insert_keyed(TokenKey::of::<T>(), token)
	}

	/// Registers `resolver` for the token keyed `key`, ie one of a family
	/// of tokens no type names one by one, a palette's every tone.
	pub fn insert_keyed(
		mut self,
		key: TokenKey,
		resolver: impl 'static + Send + Sync + AsCssRule,
	) -> Self {
		self.insert_resolver(key, Arc::new(resolver));
		self
	}

	/// [`insert_keyed`](Self::insert_keyed) for any resolver, one body for
	/// every token.
	fn insert_resolver(
		&mut self,
		key: TokenKey,
		resolver: Arc<dyn 'static + Send + Sync + AsCssRule>,
	) {
		let full = CssVariable::from_token_key(&key);
		if let Some(name) = resolver.fixed_name() {
			self.by_fixed.insert(name.clone(), full.clone());
			self.fixed.insert(full.clone(), name);
		}
		if resolver.on_demand() {
			self.on_demand.insert(full);
		}
		if let Some((schema, write)) = resolver.variable_css() {
			self.variables.insert(schema, write);
		}
		self.resolvers.insert(key, resolver);
	}

	pub fn get(
		&self,
		key: &TokenKey,
	) -> Result<&(dyn Send + Sync + AsCssRule)> {
		self.resolvers
			.get(key)
			.map(|arc| arc.as_ref())
			.ok_or_else(|| {
				bevyhow!("No CSS resolver registered for token key:\n{}", key)
			})
	}

	/// Every registered token's key.
	pub fn keys(&self) -> impl Iterator<Item = &TokenKey> {
		self.resolvers.keys()
	}

	/// The fixed name of the token whose full variable name is `full`, if it
	/// carries one.
	pub fn fixed_name(&self, full: &CssVariable) -> Option<&CssVariable> {
		self.fixed.get(full)
	}

	/// The full variable name of the token whose fixed name is `fixed`, if
	/// one carries it.
	pub fn full_name(&self, fixed: &CssVariable) -> Option<&CssVariable> {
		self.by_fixed.get(fixed)
	}

	/// Whether the token whose full variable name is `full` is declared only
	/// where a sheet reads it ([`AsCssRule::on_demand`]).
	pub fn is_on_demand(&self, full: &CssVariable) -> bool {
		self.on_demand.contains(full)
	}

	/// The css form a variable holding a value of `schema` is written in,
	/// `None` where no registered token holds one.
	pub fn variable_css(&self, schema: &ValueSchema) -> Option<VariableCss> {
		self.variables.get(schema).copied()
	}

	/// Refuses a map in which two tokens claim one fixed name, since a sheet
	/// could declare only one of them under it.
	pub fn validate_fixed_names(&self) -> Result {
		let mut claimed = HashMap::<&CssVariable, &CssVariable>::default();
		for (full, name) in &self.fixed {
			if let Some(prev) = claimed.insert(name, full) {
				bevybail!(
					"two tokens claim the css name `{name}`: `{prev}` and `{full}`"
				);
			}
		}
		Ok(())
	}

	pub fn extend(&mut self, other: Self) -> &mut Self {
		self.resolvers.extend(other.resolvers);
		self.fixed.extend(other.fixed);
		self.by_fixed.extend(other.by_fixed);
		self.on_demand.extend(other.on_demand);
		self.variables.extend(other.variables);
		self
	}

	pub fn with_extend(mut self, other: Self) -> Self {
		self.extend(other);
		self
	}
}

/// Generates a token type that resolves to named CSS properties.
///
/// ```rust
/// # use beet_ui::prelude::*;
/// # use beet_ui::prelude::style::*;
/// css_property!(ExampleOpacity, f32, "opacity");
/// ```
#[macro_export]
macro_rules! css_property {
 (
  $(#[$meta:meta])*
  $new_ty:ident,
  $schema_ty:ident,
  $($property:literal),+
 ) => {
  css_property!(
	 $(#[$meta])*
	 $new_ty,
	 $schema_ty,
	 Default::default(),
	 $($property),+
	);
 };
 (
  $(#[$meta:meta])*
  $new_ty:ident,
  $schema_ty:ident,
	$inherited:expr,
  $($property:literal),+
 ) => {
  $crate::token!(
   $(#[$meta])*
   $new_ty,
   $schema_ty,
   $inherited
  );
  impl $crate::prelude::style::AsCssRule for $new_ty {
   fn as_css_rule(
    &self,
    value: &$crate::prelude::TokenValue,
   ) -> ::bevy::prelude::Result<$crate::prelude::style::CssRule> {
    $crate::prelude::style::CssRule::from_props_value::<$schema_ty>(
    vec![$($crate::prelude::style::CssKey::static_property($property)),+],
    value
   )
   }
   fn variable_css(&self) -> Option<(
    $crate::prelude::ValueSchema,
    $crate::prelude::style::VariableCss,
   )> {
    Some((
     $crate::prelude::ValueSchema::type_ref::<$schema_ty>(),
     $crate::prelude::style::CssRule::from_key_value::<$schema_ty>,
    ))
   }
  }
 };
}

/// Like [`css_property!`] but also implements [`CanonicalToken`] for the value
/// type, so a [`Rule`] can set it via [`Rule::with_canonical`] without naming
/// the property token, eg `Rule::new().with_canonical(Display::None)`.
///
/// Use only when the value type maps to exactly one property (eg `Display` →
/// `display`); a multi-property value like `Color` (`color`, `background-color`,
/// …) has no canonical token and must use [`css_property!`].
///
/// [`CanonicalToken`]: crate::prelude::CanonicalToken
/// [`Rule::with_canonical`]: crate::prelude::Rule::with_canonical
#[macro_export]
macro_rules! canonical_property {
 (
  $(#[$meta:meta])*
  $new_ty:ident,
  $schema_ty:ident,
  $($rest:tt)+
 ) => {
  $crate::css_property!(
   $(#[$meta])*
   $new_ty,
   $schema_ty,
   $($rest)+
  );
  impl $crate::prelude::CanonicalToken for $schema_ty {
   type Token = $new_ty;
  }
 };
}

/// Generates a token type that resolves to a CSS variable declaration.
///
/// The variable is named by the sheet's
/// [`FormatVariables`](crate::style::FormatVariables) unless the token is a
/// field of a typed record, `record = Type, field = "path"`, when every sheet
/// declares it under the name that address gives it
/// ([`CssVariable::of_field`]), so a script or a drawn file written against
/// one build reads it on every other.
///
/// ```rust
/// # use beet_ui::prelude::*;
/// # use beet_ui::prelude::style::*;
/// # use beet_core::prelude::*;
/// #[derive(LexiconDef)]
/// #[lexicon_def(lexicon = "com.example.ui")]
/// struct Fade;
///
/// css_variable!(ExampleOpacityVar, f32);
/// css_variable!(FadeOpacity, f32, record = Fade, field = "opacity");
/// FadeOpacity
/// 	.fixed_name()
/// 	.unwrap()
/// 	.to_string()
/// 	.xpect_eq("--com-example-ui-fade-opacity");
/// ```
#[macro_export]
macro_rules! css_variable {
 (
  $(#[$meta:meta])*
  $new_ty:ident,
  $schema_ty:ident
 ) => {
  $crate::css_variable!(@token $(#[$meta])* $new_ty, $schema_ty, None);
 };
 (
  $(#[$meta:meta])*
  $new_ty:ident,
  $schema_ty:ident,
  record = $record:ty,
  field = $field:literal
 ) => {
  $crate::css_variable!(
   @token $(#[$meta])* $new_ty, $schema_ty,
   Some($crate::prelude::style::CssVariable::of_field::<$record>($field))
  );
 };
 (
  @token
  $(#[$meta:meta])*
  $new_ty:ident,
  $schema_ty:ident,
  $fixed:expr
 ) => {
  $crate::token!(
   $(#[$meta])*
   $new_ty,
   $schema_ty
  );
  impl $crate::prelude::style::AsCssRule for $new_ty {
   fn as_css_rule(
    &self,
    value: &$crate::prelude::TokenValue,
   ) -> ::bevy::prelude::Result<$crate::prelude::style::CssRule> {
    $crate::prelude::style::CssRule::from_key_value::<$schema_ty>(&$new_ty::token_key(), value)
   }
   fn fixed_name(&self) -> Option<$crate::prelude::style::CssVariable> { $fixed }
   fn variable_css(&self) -> Option<(
    $crate::prelude::ValueSchema,
    $crate::prelude::style::VariableCss,
   )> {
    Some((
     $crate::prelude::ValueSchema::type_ref::<$schema_ty>(),
     $crate::prelude::style::CssRule::from_key_value::<$schema_ty>,
    ))
   }
  }
 };
}

#[cfg(test)]
mod tests {
	use super::*;
	css_property!(
		#[allow(unused)]
		Foo,
		Color,
		"color"
	);
	css_variable!(
		#[allow(unused)]
		Bar,
		Color
	);

	#[beet_core::test]
	fn name() {
		Bar.xinto::<Token>()
			.key()
			.to_string()
			.xpect_eq("org.beet.ui#bar");
	}

	// the two combinators serialize with their css joiner: a space for
	// descendant, ` > ` for direct child.
	#[beet_core::test]
	fn combinator_selectors() {
		CssRule::default()
			.with_selector(Selector::child(
				Selector::tag("main"),
				Selector::Any,
			))
			.selector_to_css()
			.xpect_eq("main > *");
		CssRule::default()
			.with_selector(Selector::descendant(
				Selector::tag("main"),
				Selector::class("prose"),
			))
			.selector_to_css()
			.xpect_eq("main .prose");
	}

	// a class is one identifier: a `.` or leading digit in it is escaped rather
	// than read as a second class or an invalid selector
	#[beet_core::test]
	fn escapes_class_identifiers() {
		let css = |class: &str| {
			CssRule::default()
				.with_selector(Selector::class(class))
				.selector_to_css()
		};
		css("hl-type.builtin").xpect_eq(r".hl-type\.builtin");
		css("w-1/2").xpect_eq(r".w-1\/2");
		css("2xl").xpect_eq(r".\32 xl");
		css("-2").xpect_eq(r".-\32 ");
		css("plain_name-1").xpect_eq(".plain_name-1");
	}

	// a nested `AnyOf` distributes into a top-level list: `button, .btn:focus-visible`
	// would ring every button.
	#[beet_core::test]
	fn nested_any_of_distributes() {
		let buttons = Selector::tag("button").merge_any(Selector::class("btn"));
		let focused = Selector::state(ElementState::Focused);
		CssRule::default()
			.with_selector(Selector::AllOf(vec![
				buttons.clone(),
				focused.clone(),
			]))
			.selector_to_css()
			.xpect_eq("button:focus-visible, .btn:focus-visible");
		// both sides of a compound: the cartesian product
		CssRule::default()
			.with_selector(Selector::AllOf(vec![
				buttons.clone(),
				Selector::class("a").merge_any(Selector::class("b")),
			]))
			.selector_to_css()
			.xpect_eq("button.a, button.b, .btn.a, .btn.b");
		CssRule::default()
			.with_selector(Selector::child(buttons.clone(), Selector::Any))
			.selector_to_css()
			.xpect_eq("button > *, .btn > *");
		CssRule::default()
			.with_selector(Selector::descendant(
				Selector::tag("main"),
				buttons.clone(),
			))
			.selector_to_css()
			.xpect_eq("main button, main .btn");
		// de morgan: not (a or b) is not(a) and not(b)
		CssRule::default()
			.with_selector(Selector::AllOf(vec![
				Selector::class("x"),
				Selector::not(buttons),
			]))
			.selector_to_css()
			.xpect_eq(".x:not(button):not(.btn)");
	}
}
