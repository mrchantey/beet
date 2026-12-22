//! [`DeclaredToken`], `<Token>`, a token's value or alias declared in a
//! document.
use crate::prelude::*;
use crate::style::Paint;
use crate::style::material::*;
use beet_core::prelude::*;
#[cfg(feature = "scene")]
use beet_scene::prelude::*;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;
use bevy::reflect::ReflectFromReflect;
use bevy::reflect::TypeRegistration;
use bevy::reflect::TypeRegistry;
use bevy::reflect::Typed;

/// A token's value declared in a document, `<Token>`, as a `<Rule>`
/// declares a property's: an alias of another token, or a literal of the
/// token's schema. It is bound by its name wherever a token is
/// ([`DesignTokens::bind`]): a `<Rule>`, a `bx:token`, an [`InlineTokens`]
/// and a [`Paint`].
///
/// ```html
/// <Token name="LogoBottom" value="$token:Primary24"/>
/// <Token name="LogoBottom" value="$token:Primary45" scheme="dark"/>
/// <Token name="LogoCorner" type=Length value=Px(8.0)/>
/// <Token class="light-scheme" name="Primary" value="$token:Primary40"/>
/// <Rule class="logo-part" fill="$token:LogoBottom"/>
/// ```
///
/// - **An alias**, `value="$token:Primary24"`, is followed through the
///   cascade, so it follows whatever changes that token: the web writes it
///   as `var(..)` of that token's variable, which a visitor's theme
///   overrides in the browser with no world, and the terminal and a raster
///   resolve it in scope. Any other `value` is a literal, constant, parsed
///   as its schema's literal is in a `<Rule>`.
/// - **A binding**, `value=$prop:tone`, is read as it is written, an alias
///   where it holds `$token:..` text and a literal otherwise, and declared
///   again each time its source changes, declaring nothing while it holds
///   null: `<Token name="LogoBottom" value=$prop:parts.bottom.light scheme="light"/>`.
/// - **Its schema** is its key's where Rust names the token, ie `Primary`,
///   else the aliased token's, or for a literal the reflected type `type`
///   names, ie `type=Length`. A literal for a new name with no `type`, a
///   value of another schema than its token's, and two declarations of one
///   name holding different schemas are refused, each naming what it names.
/// - **It is scoped and selected as a `<Rule>` is**, taking its `class`,
///   `tag`, `state`, `media` and `scheme`, and selecting every element with
///   none: it lands as an owned rule in its nearest scope's [`RuleSet`] and
///   goes with its entity. Of two declaring one name the later wins, as
///   between rules, and declaring a token Rust names is one more rule for
///   its key, shadowing none.
/// - **A new name is keyed** `org.beet.ui.declared#LogoBottom`
///   ([`DesignTokens::declared`]), its variable named from that key by the
///   sheet's [`FormatVariables`](crate::style::FormatVariables) like every
///   other, and a binding naming one no scope it reads declares is refused
///   by name ([`Self::check_bindings`]).
#[derive(
	Debug, Clone, PartialEq, Component, Reflect, Serialize, Deserialize, SetWith,
)]
#[reflect(Component, Serialize, Deserialize)]
#[cfg_attr(feature = "scene", reflect(FromElement))]
#[reflect(opaque)]
#[type_path = "beet_ui"]
#[type_name = "Token"]
#[component(on_insert = DeclaredToken::on_insert(), on_discard = DeclaredToken::on_discard())]
pub struct DeclaredToken {
	/// The name it is bound by, ie `LogoBottom`, or a name Rust names, ie
	/// `Primary`.
	#[set_with(skip)]
	name: SmolStr,
	/// Its value, an alias or a literal.
	#[set_with(skip)]
	value: DeclaredTokenValue,
	/// The reflected type a literal is, by its short or full type path, ie
	/// `Length`.
	#[set_with(unwrap_option)]
	r#type: Option<SmolStr>,
	/// The elements it applies to, every one by default.
	selector: Selector,
	/// The `@media` gate, as a [`Rule`]'s.
	#[set_with(unwrap_option)]
	media: Option<MediaQuery>,
	/// The scheme it is declared for, both where `None`.
	#[set_with(unwrap_option)]
	scheme: Option<ColorScheme>,
}

/// The value a [`DeclaredToken`] declares.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DeclaredTokenValue {
	/// Another token by the name or key it is bound by, ie `Primary24`,
	/// followed through the cascade.
	Alias(SmolStr),
	/// A literal as markup authors it, in its serde shape, typed as it is
	/// inserted by its token's schema or [`DeclaredToken::type`].
	Literal(Value),
	/// A typed value, as code builds one.
	Value(TypedValue),
	/// Whatever its `value` attribute's binding holds now, an [`Alias`] of
	/// `$token:..` text, else a [`Literal`].
	///
	/// [`Alias`]: Self::Alias
	/// [`Literal`]: Self::Literal
	Bound,
}

impl DeclaredToken {
	/// The token `name` declared as an alias of the token `target` binds,
	/// ie `Primary24`, in both schemes and for every element.
	pub fn alias(name: impl Into<SmolStr>, target: impl Into<SmolStr>) -> Self {
		Self::new(name, DeclaredTokenValue::Alias(target.into()))
	}

	/// The token `name` declared as the constant `value`, its schema
	/// `value`'s type.
	///
	/// # Errors
	/// Errors where `value` does not serialize.
	pub fn value(
		name: impl Into<SmolStr>,
		value: impl Typed + Serialize,
	) -> Result<Self> {
		Self::new(name, DeclaredTokenValue::Value(TypedValue::new(value)?))
			.xok()
	}

	/// The token `name` declared as `value`.
	pub fn new(name: impl Into<SmolStr>, value: DeclaredTokenValue) -> Self {
		Self {
			name: name.into(),
			value,
			r#type: None,
			selector: Selector::Any,
			media: None,
			scheme: None,
		}
	}

	/// The name it is bound by.
	pub fn name(&self) -> &str { &self.name }

	/// The token it declares and its value, typed: its key a token Rust
	/// names or a declared one's, its schema as [`DeclaredToken`] describes,
	/// resolved for `entity` in `world`.
	///
	/// # Errors
	/// Errors for each refusal [`DeclaredToken`] lists.
	pub fn declaration(
		&self,
		world: &World,
		entity: Entity,
	) -> Result<(Token, TokenValue)> {
		match self.value {
			DeclaredTokenValue::Bound => self
				.bound(world, entity)
				.ok_or_else(|| {
					bevyhow!(
						"`<Token name=\"{}\">`'s bound value holds nothing yet",
						self.name
					)
				})?
				.declaration(world, entity),
			_ => self.declared(world, entity),
		}
	}

	/// This with its bound value as it stands on `entity`, `None` where the
	/// value is no binding's or the binding holds null.
	fn bound(&self, world: &World, entity: Entity) -> Option<Self> {
		let value = match Self::bound_value(world, entity)? {
			Value::Null => return None,
			Value::Str(text) => match text.strip_prefix(Paint::TOKEN_PREFIX) {
				Some(target) => DeclaredTokenValue::Alias(target.into()),
				None => DeclaredTokenValue::Literal(Value::Str(text.clone())),
			},
			other => DeclaredTokenValue::Literal(other.clone()),
		};
		Self {
			value,
			..self.clone()
		}
		.xsome()
	}

	/// The value of `entity`'s `value` attribute, where a binding values it.
	fn bound_value(world: &World, entity: Entity) -> Option<&Value> {
		world
			.get::<Attributes>(entity)?
			.iter()
			.find(|attribute| {
				world
					.get::<Attribute>(*attribute)
					.is_some_and(|attribute| attribute.as_str() == "value")
			})
			.and_then(|attribute| world.get::<Value>(attribute))
	}

	/// [`Self::declaration`] of a value that is no binding's.
	fn declared(
		&self,
		world: &World,
		entity: Entity,
	) -> Result<(Token, TokenValue)> {
		let named = DesignTokens::named(&self.name).transpose()?;
		let registry = world.resource::<AppTypeRegistry>().read();
		let typed = self
			.r#type
			.as_deref()
			.map(|path| Self::reflected(&registry, path))
			.transpose()?;
		// the schema the value must hold, where its key or `type` states one
		let expected = named
			.as_ref()
			.map(|token| token.schema().clone())
			.or_else(|| typed.as_ref().map(|(schema, _)| schema.clone()));
		let value = match &self.value {
			DeclaredTokenValue::Alias(target) => self
				.alias_target(world, entity, target, expected.as_ref())?
				.xmap(TokenValue::Token),
			DeclaredTokenValue::Literal(literal) => {
				let schema = expected.as_ref().ok_or_else(|| {
					bevyhow!(
						"`<Token name=\"{}\">` declares a new name with a literal, so it takes `type`, ie `type=Length`",
						self.name
					)
				})?;
				let registration = match &typed {
					Some((_, registration)) => *registration,
					None => Self::registration_of(world, &registry, schema)?,
				};
				Self::literal(&registry, registration, literal)?
					.xmap(|value| TypedValue::from_value(value, schema.clone()))
					.xmap(TokenValue::Value)
			}
			DeclaredTokenValue::Value(value) => {
				TokenValue::Value(value.clone())
			}
			DeclaredTokenValue::Bound => {
				bevybail!(
					"`<Token name=\"{}\">`'s bound value is read before it is declared",
					self.name
				)
			}
		};
		let schema = value.schema().clone();
		if let Some(expected) = expected
			&& expected != schema
		{
			bevybail!(
				"`<Token name=\"{}\">` holds a {expected}, and its value is a {schema}",
				self.name
			);
		}
		let token = match named {
			Some(token) => token,
			None => DesignTokens::declared(&self.name, schema)?,
		};
		(token, value).xok()
	}

	/// The rule declaring it for `entity`: its selector and gates, and its
	/// token's one declaration, `None` while a binding values it with null.
	fn rule(&self, world: &World, entity: Entity) -> Result<Option<Rule>> {
		let token = match self.value {
			DeclaredTokenValue::Bound => match self.bound(world, entity) {
				Some(token) => token,
				None => return Ok(None),
			},
			_ => self.clone(),
		};
		let (token, value) = token.declared(world, entity)?;
		let mut rule = Rule::new().with_selector(self.selector.clone());
		rule.insert(token, value)?;
		if let Some(media) = self.media {
			rule = rule.with_media(media);
		}
		match self.scheme {
			Some(scheme) => rule.with_scheme(scheme),
			None => rule,
		}
		.xsome()
		.xok()
	}

	/// The token an alias names: one Rust names keeps its own schema, a
	/// declared one holds `expected`, else what the declaration of it in
	/// scope before this one holds.
	fn alias_target(
		&self,
		world: &World,
		entity: Entity,
		target: &str,
		expected: Option<&ValueSchema>,
	) -> Result<Token> {
		if let Some(token) = DesignTokens::named(target) {
			return token;
		}
		let key = DesignTokens::declared_key(target)?;
		let schema = match expected {
			Some(schema) => schema.clone(),
			None => Self::schema_in_scope(world, entity, &key).ok_or_else(|| {
				bevyhow!(
					"`<Token name=\"{}\" value=\"$token:{target}\">`: no token `{target}` is declared before it in its scope, so declare it first or give `type`",
					self.name
				)
			})?,
		};
		Token::new(key, schema).xok()
	}

	/// The schema the nearest declaration of `key` in the rule sets
	/// `entity` resolves through holds.
	fn schema_in_scope(
		world: &World,
		entity: Entity,
		key: &TokenKey,
	) -> Option<ValueSchema> {
		AncestorQuery::world_lineage(world, entity)
			.into_iter()
			.filter_map(|scope| world.get::<RuleSet>(scope))
			.find_map(|rule_set| {
				rule_set.iter().find_map(|rule| {
					rule.declarations()
						.get(key)
						.map(|value| value.schema().clone())
				})
			})
	}

	/// The schema of the reflected type `path` names and its registration.
	///
	/// # Errors
	/// Errors where `path` names no registered type, more than one, or one
	/// with no literal form.
	fn reflected<'a>(
		registry: &'a TypeRegistry,
		path: &str,
	) -> Result<(ValueSchema, &'a TypeRegistration)> {
		let registration = registry
			.get_with_short_type_path(path)
			.or_else(|| registry.get_with_type_path(path))
			.ok_or_else(|| match registry.is_ambiguous(path) {
				true => bevyhow!(
					"`type={path}` names more than one reflected type: write its full path"
				),
				false => bevyhow!("`type={path}` names no reflected type"),
			})?;
		if registration.data::<ReflectFromReflect>().is_none() {
			bevybail!("`type={path}` names a type with no literal form");
		}
		let def =
			DefId::computed(registration.type_info().type_path_table(), None)?
				.ok_or_else(|| {
					bevyhow!("`type={path}` names a type with no def id")
				})?;
		(ValueSchema::Ref(SchemaRef::Def(def)), registration).xok()
	}

	/// The registration of the type `schema` names, a token Rust names.
	fn registration_of<'a>(
		world: &World,
		registry: &'a TypeRegistry,
		schema: &ValueSchema,
	) -> Result<&'a TypeRegistration> {
		let ValueSchema::Ref(SchemaRef::Def(def)) = schema else {
			bevybail!("{schema} names no reflected type");
		};
		world
			.get_resource::<DefIds>()
			.cloned()
			.unwrap_or_default()
			.find(registry, def)?
			.ok_or_else(|| bevyhow!("{schema} names no registered type"))
	}

	/// `literal` as the value `registration`'s type serializes as, ie
	/// `{"Px": 8}` as `Length::Px(8.0)`.
	///
	/// # Errors
	/// Errors where the type refuses it.
	fn literal(
		registry: &TypeRegistry,
		registration: &TypeRegistration,
		literal: &Value,
	) -> Result<Value> {
		let path = registration.type_info().type_path();
		let refused = || bevyhow!("`{literal}` is no `{path}`");
		let reflected = reflect_value_ext::value_to_reflect(
			literal,
			Some(registration.type_id()),
			registry,
		)?
		.ok_or_else(refused)?;
		let concrete = registration
			.data::<ReflectFromReflect>()
			.and_then(|from| from.from_reflect(reflected.as_ref()))
			.ok_or_else(refused)?;
		reflect_value_ext::reflect_to_value(
			concrete.as_partial_reflect(),
			registry,
		)
		.ok_or_else(|| bevyhow!("`{path}` does not serialize"))
	}

	fn on_insert() -> impl FnOnce(DeferredWorld, HookContext) {
		|mut world, cx| {
			let rule = world
				.get::<Self>(cx.entity)
				.map(|token| token.rule(&world, cx.entity));
			let entity = cx.entity;
			match rule {
				Some(Ok(Some(rule))) => {
					RuleSet::declare_owned(&mut world, entity, rule)
				}
				// a binding holding null declares nothing, nor what it held
				Some(Ok(None)) => {
					world.commands().queue(move |world: &mut World| {
						RuleSet::remove_owned_anywhere(world, entity)
					});
				}
				Some(Err(err)) => {
					world.commands().handle_command_error::<Self>(err)
				}
				None => {}
			}
		}
	}

	/// System: declares again each token whose bound value changed since
	/// its last run, inserting it again so its hook reads the new value.
	pub(crate) fn declare_bound(
		changed: Query<(&Attribute, &AttributeOf), Changed<Value>>,
		tokens: Query<&DeclaredToken>,
		mut commands: Commands,
	) {
		for (_, owner) in changed
			.iter()
			.filter(|(attribute, _)| attribute.as_str() == "value")
		{
			let owner = owner.get();
			if let Ok(token) = tokens.get(owner)
				&& token.value == DeclaredTokenValue::Bound
			{
				commands.entity(owner).try_insert(token.clone());
			}
		}
	}

	fn on_discard() -> impl FnOnce(DeferredWorld, HookContext) {
		|mut world, cx| RuleSet::discard_owned::<Self>(&mut world, cx.entity)
	}

	/// System: refuses two declarations of one name holding different
	/// schemas, naming both entities, once any declaration has changed.
	pub(crate) fn check_declarations(
		changed: Query<(), Changed<DeclaredToken>>,
		tokens: Query<(Entity, &DeclaredToken)>,
		rule_sets: Query<&RuleSet>,
	) -> Result {
		if changed.is_empty() {
			return Ok(());
		}
		let mut held = HashMap::<TokenKey, (Entity, ValueSchema)>::default();
		for (entity, token) in tokens.iter() {
			let declared = rule_sets
				.iter()
				.flat_map(|rule_set| rule_set.owned(entity))
				.flat_map(|rule| rule.iter());
			for (key, value) in declared {
				match held.get(key) {
					Some((other, schema)) if schema != value.schema() => {
						bevybail!(
							"`{}` is declared holding a {schema} by {other} and a {} by {entity}",
							token.name,
							value.schema()
						)
					}
					Some(_) => {}
					None => {
						held.insert(
							key.clone(),
							(entity, value.schema().clone()),
						);
					}
				}
			}
		}
		Ok(())
	}

	/// System: refuses a binding to a declared token that no scope it reads
	/// declares, or declares holding another schema than the binding reads,
	/// naming it, among the [`InlineTokens`] and rule sets changed since its
	/// last run. A token whose bound value has yet to arrive declares
	/// nothing yet, so a binding its scope reads waits for it rather than
	/// being refused.
	pub fn check_bindings(
		rules: RuleSetQuery,
		styles: Query<(Entity, &InlineTokens), Changed<InlineTokens>>,
		rule_sets: Query<(Entity, &RuleSet), Changed<RuleSet>>,
		tokens: Query<(Entity, &DeclaredToken)>,
		all_rule_sets: Query<&RuleSet>,
		scopes: AncestorQuery<Entity, With<RuleSet>>,
	) -> Result {
		let mut memo = CascadeMemo::default();
		// each bound token declaring nothing yet, by its name and scope,
		// gathered only once a binding would be refused
		let mut arriving = None::<Vec<(SmolStr, Entity)>>;
		let bound = styles
			.iter()
			.flat_map(|(entity, style)| {
				style
					.declarations
					.values()
					.map(move |value| (entity, value))
			})
			.chain(rule_sets.iter().flat_map(|(entity, rule_set)| {
				rule_set
					.iter()
					.flat_map(|rule| rule.declarations().values())
					.map(move |value| (entity, value))
			}));
		let mut refused = Vec::new();
		for (entity, value) in bound {
			for token in Self::declared_bindings(value) {
				let name = token.key().name();
				let schemas =
					rules.declared_schemas(entity, token.key(), &mut memo);
				if schemas.is_empty() {
					let arriving = arriving.get_or_insert_with(|| {
						tokens
							.iter()
							.filter(|(_, token)| {
								token.value == DeclaredTokenValue::Bound
							})
							.filter(|(entity, _)| {
								all_rule_sets.iter().all(|rule_set| {
									rule_set.owned(*entity).next().is_none()
								})
							})
							.map(|(entity, token)| {
								let scope = scopes
									.get(entity)
									.unwrap_or(scopes.global_entity());
								(token.name.clone(), scope)
							})
							.collect()
					});
					if arriving.iter().any(|(arriving, scope)| {
						arriving.as_str() == name
							&& rules.reads_scope(entity, *scope, &mut memo)
					}) {
						continue;
					}
					refused.push(format!(
						"`$token:{name}` names no design token: no `<Token name=\"{name}\"/>` is declared in the scope of {entity}"
					));
				} else if !schemas.contains(token.schema()) {
					refused.push(format!(
						"`$token:{name}` is bound where a {} is read, in the scope of {entity}, and is declared holding a {}",
						token.schema(),
						schemas[0]
					));
				}
			}
		}
		match refused.is_empty() {
			true => Ok(()),
			false => bevybail!("{}", refused.join("\n")),
		}
	}

	/// Each declared token `value` binds, itself or in its paint.
	fn declared_bindings(value: &TokenValue) -> Vec<Token> {
		match value {
			TokenValue::Token(token) => vec![token.clone()],
			TokenValue::Value(value) => value
				.into_typed::<Paint>()
				.map(|paint| paint.tokens().into_iter().cloned().collect())
				.unwrap_or_default(),
		}
		.into_iter()
		.filter(|token| DesignTokens::is_declared(token.key()))
		.collect()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::style::material::*;
	use crate::style::properties::*;
	use crate::style::*;
	use beet_core::prelude::*;

	/// A world wearing the material tones, errors recorded rather than
	/// raised.
	fn world() -> World {
		let mut world = MaterialStylePlugin::world();
		RaisedErrors::record(&mut world);
		world
	}

	/// An element of `classes` under `parent`.
	fn div(
		world: &mut World,
		parent: Option<Entity>,
		classes: &[&str],
	) -> Entity {
		let mut entity = world.spawn((
			Element::new("div"),
			Classes::new(classes.iter().copied()),
		));
		if let Some(parent) = parent {
			entity.insert(ChildOf(parent));
		}
		entity.id()
	}

	/// The value the terminal's cascade resolves `token` to for `entity`.
	fn resolved<T: DeserializeOwned>(
		world: &mut World,
		entity: Entity,
		token: impl Into<Token>,
	) -> Option<T> {
		world.run_schedule(PostParseTree);
		let token = token.into();
		world.with_state::<RuleSetQuery, _>(|rules| {
			rules
				.resolve_untyped(entity, &token, &mut CascadeMemo::default())?
				.into_serde::<T>()
				.ok()
		})
	}

	/// The color the declared token `name` resolves to for `entity`.
	fn declared_color(
		world: &mut World,
		entity: Entity,
		name: &str,
	) -> Option<Color> {
		let token =
			DesignTokens::declared(name, ValueSchema::type_ref::<Color>())
				.unwrap();
		resolved(world, entity, token)
	}

	/// The sheet `entity`'s page bakes.
	fn css(world: &mut World, entity: Entity) -> String {
		world
			.with_state::<StyleQuery, _>(|style| {
				style.build_css(entity, &CssBuilder::page(false))
			})
			.unwrap()
	}

	/// `tone` of `palette` in the theme `entity` is under.
	fn tone(
		world: &World,
		entity: Entity,
		palette: ThemePalette,
		tone: u8,
	) -> Color {
		ThemeTones::of(world, entity).unwrap().tone(palette, tone)
	}

	/// Every error raised so far, one per line.
	fn errors() -> String {
		RaisedErrors::take()
			.into_iter()
			.map(|fault| fault.to_string())
			.collect::<Vec<_>>()
			.join("\n")
	}

	/// The `div` of `class` in `world`.
	#[cfg(feature = "scene")]
	fn find(world: &mut World, class: &str) -> Entity {
		world.with_state::<(Query<Entity, With<Element>>, ElementQuery), _>(
			|(entities, elements)| {
				entities
					.iter()
					.find(|entity| {
						elements
							.get(*entity)
							.is_ok_and(|view| view.contains_class(class))
					})
					.unwrap()
			},
		)
	}

	/// The root `markup` spawns in `world`.
	#[cfg(feature = "scene")]
	fn spawn(world: &mut World, markup: &str) -> Entity {
		use beet_scene::prelude::*;
		let body = BsxParser::body(world, markup).unwrap();
		world.spawn_template(body).unwrap().id()
	}

	/// An alias of a tone is written on the web as `var(..)` of the tone's
	/// variable, which the sheet declares though no fixed tone is it, and the
	/// terminal resolves the tone, in each scheme its own.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn aliases_a_tone_in_both_schemes() {
		let mut world = world();
		let root = spawn(
			&mut world,
			r#"
			<Token name="LogoBottom" value="$token:Primary24"/>
			<Token name="LogoBottom" value="$token:Primary45" scheme="dark"/>
			<Rule class="leaf" background-color="$token:LogoBottom"/>
			<div class="light-scheme"><div class="leaf light"/></div>
			<div class="dark-scheme"><div class="leaf dark"/></div>"#,
		);
		let (light, dark) =
			(find(&mut world, "light"), find(&mut world, "dark"));
		let (bottom, dark_bottom) = (
			tone(&world, root, ThemePalette::Primary, 24),
			tone(&world, root, ThemePalette::Primary, 45),
		);
		css(&mut world, root)
			.xpect_contains(
				"--declared-logo-bottom: var(--org-beet-ui-themeTones-primary-24);",
			)
			.xpect_contains(
				"--declared-logo-bottom: var(--org-beet-ui-themeTones-primary-45);",
			)
			.xpect_contains(format!(
				"--org-beet-ui-themeTones-primary-24: {};",
				bottom.as_css_value().unwrap()
			))
			.xpect_contains(format!(
				"--org-beet-ui-themeTones-primary-45: {};",
				dark_bottom.as_css_value().unwrap()
			))
			.xpect_contains("background-color: var(--declared-logo-bottom);");
		resolved::<Color>(&mut world, light, BackgroundColor)
			.xpect_eq(Some(bottom));
		resolved::<Color>(&mut world, dark, BackgroundColor)
			.xpect_eq(Some(dark_bottom));
		errors().xpect_eq("");
	}

	/// A value bound to a record's field declares the token in each scheme,
	/// on the web and on the terminal, and declares it again as the field
	/// changes.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn declares_a_bound_value() {
		let mut world = (MaterialStylePlugin, RecordPlugin).into_world();
		RaisedErrors::record(&mut world);
		let record = world
			.spawn(Record::inline(value!({
				"light": "$token:Primary24",
				"dark": "$token:Primary45"
			})))
			.id();
		let root = spawn(
			&mut world,
			r#"
			<Token name="LogoBottom" value=$record:light scheme="light"/>
			<Token name="LogoBottom" value=$record:dark scheme="dark"/>
			<Rule class="leaf" background-color="$token:LogoBottom"/>
			<div class="light-scheme"><div class="leaf light"/></div>
			<div class="dark-scheme"><div class="leaf dark"/></div>"#,
		);
		world.entity_mut(root).insert(ChildOf(record));
		let settle = |world: &mut World| {
			for _ in 0..2 {
				world.update_local();
			}
		};
		settle(&mut world);
		let (light, dark) =
			(find(&mut world, "light"), find(&mut world, "dark"));
		let tone = |world: &World, number| {
			tone(world, root, ThemePalette::Primary, number)
		};
		css(&mut world, root)
			.xpect_contains(
				"--declared-logo-bottom: var(--org-beet-ui-themeTones-primary-24);",
			)
			.xpect_contains(
				"--declared-logo-bottom: var(--org-beet-ui-themeTones-primary-45);",
			);
		resolved::<Color>(&mut world, light, BackgroundColor)
			.xpect_eq(Some(tone(&world, 24)));
		resolved::<Color>(&mut world, dark, BackgroundColor)
			.xpect_eq(Some(tone(&world, 45)));
		// the design changes the tone the light scheme wears
		world.get_mut::<Record>(record).unwrap().value = value!({
			"light": "$token:Primary30",
			"dark": "$token:Primary45"
		});
		settle(&mut world);
		css(&mut world, root)
			.xpect_contains(
				"--declared-logo-bottom: var(--org-beet-ui-themeTones-primary-30);",
			)
			.xnot()
			.xpect_contains("primary-24);");
		resolved::<Color>(&mut world, light, BackgroundColor)
			.xpect_eq(Some(tone(&world, 30)));
		errors().xpect_eq("");
	}

	/// A token whose bound value has yet to arrive declares nothing, and a
	/// binding to it in its scope is not refused meanwhile, as a record
	/// still arriving leaves it: it declares once the value lands.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn a_bound_value_still_arriving_is_not_refused() {
		let mut world = (MaterialStylePlugin, RecordPlugin).into_world();
		RaisedErrors::record(&mut world);
		let record = world.spawn(Record::inline(value!({}))).id();
		let root = spawn(
			&mut world,
			r#"
			<Token name="LogoBottom" value=$record:light/>
			<Rule class="leaf" background-color="$token:LogoBottom"/>
			<div class="leaf"/>"#,
		);
		world.entity_mut(root).insert(ChildOf(record));
		let settle = |world: &mut World| {
			for _ in 0..2 {
				world.update_local();
			}
		};
		settle(&mut world);
		errors().xpect_eq("");
		world.get_mut::<Record>(record).unwrap().value =
			value!({ "light": "$token:Primary24" });
		settle(&mut world);
		css(&mut world, root).xpect_contains(
			"--declared-logo-bottom: var(--org-beet-ui-themeTones-primary-24);",
		);
		errors().xpect_eq("");
	}

	/// A literal of a schema other than color, a `Length` of `type`, bound
	/// by a property on both targets.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn declares_a_length_literal() {
		let mut world = world();
		let root = spawn(
			&mut world,
			r#"
			<Token name="LogoCorner" type=Length value=Px(8.0)/>
			<Rule class="leaf" width="$token:LogoCorner"/>
			<div class="leaf"/>"#,
		);
		let leaf = find(&mut world, "leaf");
		css(&mut world, root)
			.xpect_contains("--declared-logo-corner: 8px;")
			.xpect_contains("width: var(--declared-logo-corner);");
		resolved::<Length>(&mut world, leaf, Width)
			.xpect_eq(Some(Length::Px(8.)));
		errors().xpect_eq("");
	}

	/// A token selected by class applies under that class alone, and in code
	/// as in markup.
	#[beet_core::test]
	fn selects_by_class() {
		let mut world = world();
		world.spawn(
			DeclaredToken::alias("LogoBottom", "Primary24")
				.with_selector(Selector::class("brand")),
		);
		let brand = div(&mut world, None, &["brand"]);
		let leaf = div(&mut world, Some(brand), &[]);
		let plain = div(&mut world, None, &[]);
		let bottom = tone(&world, brand, ThemePalette::Primary, 24);
		declared_color(&mut world, leaf, "LogoBottom").xpect_eq(Some(bottom));
		declared_color(&mut world, plain, "LogoBottom").xpect_none();
		css(&mut world, brand).xpect_contains(
			".brand {\n  --declared-logo-bottom: var(--org-beet-ui-themeTones-primary-24);\n}",
		);
	}

	/// A token applies under the scope declaring it alone, and goes with its
	/// entity.
	#[beet_core::test]
	fn scopes_to_its_subtree() {
		let mut world = world();
		let declaring = world.spawn(RuleSet::default()).id();
		let token = world
			.spawn((
				DeclaredToken::alias("LogoBottom", "Primary24"),
				ChildOf(declaring),
			))
			.id();
		let inside = div(&mut world, Some(declaring), &[]);
		let outside = div(&mut world, None, &[]);
		let bottom = tone(&world, declaring, ThemePalette::Primary, 24);
		declared_color(&mut world, inside, "LogoBottom").xpect_eq(Some(bottom));
		declared_color(&mut world, outside, "LogoBottom").xpect_none();
		world.entity_mut(token).despawn();
		declared_color(&mut world, inside, "LogoBottom").xpect_none();
	}

	/// A token Rust names declared in a subtree is one more rule for its key,
	/// read in it and not outside it.
	#[beet_core::test]
	fn redeclares_a_token_rust_names() {
		let mut world = world();
		let declaring = world.spawn(RuleSet::default()).id();
		world.spawn((
			DeclaredToken::alias("Primary", "Primary24"),
			ChildOf(declaring),
		));
		let inside = div(&mut world, Some(declaring), &[]);
		let outside = div(&mut world, None, &[]);
		resolved::<Color>(&mut world, inside, colors::Primary)
			.xpect_eq(Some(tone(&world, inside, ThemePalette::Primary, 24)));
		resolved::<Color>(&mut world, outside, colors::Primary)
			.xpect_eq(Some(tone(&world, outside, ThemePalette::Primary, 40)));
		errors().xpect_eq("");
	}

	/// Any tone of any palette is named, the fixed ones and those between
	/// them, and the web sheet declares the fixed tones and the others it
	/// reads, and no other.
	#[beet_core::test]
	fn names_any_tone() {
		let mut world = world();
		let color = ValueSchema::type_ref::<Color>();
		let leaf = div(&mut world, None, &[]);
		for (name, palette, at) in [
			("Primary24", ThemePalette::Primary, 24),
			("NeutralLight8", ThemePalette::NeutralLight, 8),
		] {
			let token = DesignTokens::bind(name, &color).unwrap();
			resolved::<Color>(&mut world, leaf, token)
				.xpect_eq(Some(tone(&world, leaf, palette, at)));
		}
		DesignTokens::bind("NeutralLight8", &color)
			.unwrap()
			.xpect_eq(tones::NeutralLight8.into());
		let declared = |css: &str| {
			css.matches("--org-beet-ui-themeTones-").count()
				- css.matches("var(--org-beet-ui-themeTones-").count()
		};
		let root = world.global().id();
		declared(&css(&mut world, root))
			.xpect_eq(ThemeTones::fixed_tokens().len());
		world.spawn(DeclaredToken::alias("LogoBottom", "Primary24"));
		declared(&css(&mut world, root))
			.xpect_eq(ThemeTones::fixed_tokens().len() + 1);
	}

	/// A tone past 100 is refused as it is bound, and a palette that is none
	/// as no scope declares it.
	#[beet_core::test]
	fn refuses_a_tone_that_is_none() {
		let mut world = world();
		let color = ValueSchema::type_ref::<Color>();
		DesignTokens::bind("Primary101", &color)
			.unwrap_err()
			.to_string()
			.xpect_contains("`Primary101` names tone 101 of primary");
		world.spawn((
			Element::new("div"),
			InlineTokens::default()
				.with(
					BackgroundColor,
					TokenValue::Token(
						DesignTokens::bind("Sky24", &color).unwrap(),
					),
				)
				.unwrap(),
		));
		world.run_schedule(PostParseTree);
		errors().xpect_contains("`$token:Sky24` names no design token");
	}

	/// Each refusal names what it names: a binding to a name no scope
	/// declares, a literal for a new name with no type, a type naming no
	/// reflected type and one with no literal form, a value of another
	/// schema than its token's, and two declarations of one name holding
	/// different schemas.
	#[beet_core::test]
	fn refuses_by_name() {
		/// A reflected type with no literal form.
		#[derive(Reflect)]
		#[reflect(from_reflect = false)]
		struct NoLiteral;

		let mut world = world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<NoLiteral>();
		let mut refused = |token: DeclaredToken| {
			world.spawn(token);
			world.flush();
			errors()
		};
		refused(DeclaredToken::new(
			"LogoCorner",
			DeclaredTokenValue::Literal(value!({ "Px": 8.0 })),
		))
		.xpect_contains("`<Token name=\"LogoCorner\">` declares a new name with a literal, so it takes `type`");
		refused(
			DeclaredToken::new(
				"LogoCorner",
				DeclaredTokenValue::Literal(value!(8.0)),
			)
			.with_type("Lenth"),
		)
		.xpect_contains("`type=Lenth` names no reflected type");
		refused(
			DeclaredToken::new(
				"LogoCorner",
				DeclaredTokenValue::Literal(value!(8.0)),
			)
			.with_type("NoLiteral"),
		)
		.xpect_contains("`type=NoLiteral` names a type with no literal form");
		refused(DeclaredToken::alias("Primary", "ShapeMedium"))
			.xpect_contains("`<Token name=\"Primary\">` holds a")
			.xpect_contains("and its value is a");
		refused(DeclaredToken::alias("logo-bottom", "Primary24"))
			.xpect_contains("`logo-bottom` is no token name");

		let first = world
			.spawn(DeclaredToken::value("LogoCorner", Length::Px(8.)).unwrap())
			.id();
		let second = world
			.spawn(DeclaredToken::value("LogoCorner", 8.0f32).unwrap())
			.id();
		world.run_schedule(PostParseTree);
		errors()
			.xpect_contains("`LogoCorner` is declared holding a")
			.xpect_contains(format!("by {first}"))
			.xpect_contains(format!("by {second}"));
	}

	/// A binding to a declared token is refused naming it where no scope it
	/// reads declares it, and where one declares it holding another schema
	/// than the property reads.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn refuses_a_binding_by_name() {
		use beet_scene::prelude::*;
		let mut world = world();
		spawn(
			&mut world,
			r#"<Rule class="leaf" background-color="$token:LogoNew"/>"#,
		);
		world.run_schedule(PostParseTree);
		errors().xpect_contains(
			"`$token:LogoNew` names no design token: no `<Token name=\"LogoNew\"/>` is declared",
		);
		spawn(
			&mut world,
			r#"
			<Token name="LogoCorner" type=Length value=Px(8.0)/>
			<Rule class="leaf" background-color="$token:LogoCorner"/>"#,
		);
		world.run_schedule(PostParseTree);
		errors()
			.xpect_contains("`$token:LogoCorner` is bound where a")
			.xpect_contains("is declared holding a");
		// a token Rust names is refused as it is bound
		BsxParser::body(
			&world,
			r#"<Rule class="leaf" width="$token:Primary"/>"#,
		)
		.and_then(|body| world.spawn_template(body).map(|_| ()))
		.unwrap_err()
		.to_string()
		.xpect_contains("`width=$token:Primary`");
	}

	/// A literal for a token Rust names takes its key's schema, needing no
	/// `type`.
	#[cfg(feature = "scene")]
	#[beet_core::test]
	fn declares_a_literal_of_a_token_rust_names() {
		let mut world = world();
		spawn(
			&mut world,
			r#"<Token class="roomy" name="FontSizeBodyMedium" value=Rem(2.0)/>"#,
		);
		let roomy = div(&mut world, None, &["roomy"]);
		let plain = div(&mut world, None, &[]);
		resolved::<Length>(&mut world, roomy, typography::FontSizeBodyMedium)
			.xpect_eq(Some(Length::Rem(2.)));
		resolved::<Length>(&mut world, plain, typography::FontSizeBodyMedium)
			.xpect_eq(Some(Length::Rem(0.875)));
		errors().xpect_eq("");
	}

	/// A declared token whose schema has no css form is refused as a sheet
	/// writes it, naming the token and the schema.
	#[beet_core::test]
	fn refuses_a_schema_with_no_css_form() {
		#[derive(Reflect, Serialize)]
		struct NoCss;
		let mut world = world();
		world.spawn(DeclaredToken::value("LogoNote", NoCss).unwrap());
		world.flush();
		let root = world.global().id();
		world
			.with_state::<StyleQuery, _>(|style| {
				style.build_css(root, &CssBuilder::page(false))
			})
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"the declared token `org.beet.ui.declared#LogoNote` holds a",
			)
			.xpect_contains("noCss")
			.xpect_contains("which has no css form");
	}

	/// An alias of a token declared before it in scope holds what that one
	/// holds.
	#[beet_core::test]
	fn aliases_a_declared_token() {
		let mut world = world();
		world
			.spawn(DeclaredToken::value("LogoCorner", Length::Px(8.)).unwrap());
		world.flush();
		world.spawn(DeclaredToken::alias("LogoRound", "LogoCorner"));
		let leaf = div(&mut world, None, &[]);
		let token = DesignTokens::declared(
			"LogoRound",
			ValueSchema::type_ref::<Length>(),
		)
		.unwrap();
		resolved::<Length>(&mut world, leaf, token)
			.xpect_eq(Some(Length::Px(8.)));
		errors().xpect_eq("");
	}
}
