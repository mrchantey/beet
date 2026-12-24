//! Bindings: each to the sync components of its source.
use super::lowering::*;
use crate::body::KeySentinels;
use crate::literal::*;
use beet_core::prelude::*;

/// The reserved place names, targeting well-known entities rather than a
/// `bx:ref`, which may not shadow them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReservedRef {
	/// The document's root.
	BuildRoot,
	/// The document's root, a document being lowered alone.
	SnippetRoot,
	/// The nearest self-or-ancestor entity carrying a `PageRoot` component,
	/// resolved lazily each sync pass: the render tree may not exist or be
	/// attached when the body spawns (layouts build detached, per request).
	PageRoot,
	/// The nearest self-or-ancestor entity carrying a `Router` component,
	/// resolved lazily each sync pass.
	Router,
	/// The instance of the document the binding is written in, settled as
	/// the document builds ([`BindingTarget::Instance`]).
	Instance,
}

impl ReservedRef {
	/// Every reserved place name.
	pub const NAMES: &[&str] =
		&["BuildRoot", "SnippetRoot", "PageRoot", "Router", "Instance"];

	/// Classify a place name, `None` for a user `bx:ref` name.
	pub fn parse(name: &str) -> Option<Self> {
		match name {
			"BuildRoot" => Some(Self::BuildRoot),
			"SnippetRoot" => Some(Self::SnippetRoot),
			"PageRoot" => Some(Self::PageRoot),
			"Router" => Some(Self::Router),
			"Instance" => Some(Self::Instance),
			_ => None,
		}
	}
}

/// What an `$entity` binding binds, an entity of the body by key.
#[derive(Debug, Clone, PartialEq)]
enum CompTarget {
	This,
	Entity(EntityKey),
	Reserved(SmolStr),
	Descendant {
		ancestor: SmolStr,
		steps: Vec<SmolStr>,
	},
	Instance,
}

/// An `$entity` binding to an attribute, resolved once every entity of its
/// document is lowered.
pub(super) struct AttributeBinding {
	/// The entity holding the binding.
	key: EntityKey,
	/// The element whose attribute it binds.
	owner: EntityKey,
	address: SceneAddress,
}

impl Lowering<'_> {
	/// Lower `binding` onto the entity keyed `key`, an `$entity` with no
	/// place binding `element` where given and the entity itself otherwise.
	pub fn binding(
		&mut self,
		binding: &BindingExpr,
		key: &EntityKey,
		element: Option<&EntityKey>,
	) -> Result {
		match binding.source {
			BindingSource::Record => {
				let mut field = FieldRef::new(binding.address.field().clone());
				if let Some(init) = &binding.init {
					field = field.with_init(LiteralValues::plain(init)?);
				}
				self.insert(key, &field)
			}
			BindingSource::Prop => self.insert(
				key,
				&FieldRef::new(binding.address.field().clone())
					.with_record(RecordPath::Props),
			),
			BindingSource::Res => {
				self.seed_value(key)?;
				let field = self.resource_ref(binding)?;
				self.insert(key, &field)
			}
			BindingSource::Param => {
				self.seed_value(key)?;
				let param = Self::param_ref(binding)?;
				self.insert(key, &param)
			}
			BindingSource::User => {
				self.seed_value(key)?;
				let field = self.user_ref(binding)?;
				self.insert(key, &field)
			}
			BindingSource::Entity => {
				self.seed_value(key)?;
				if binding.address.attribute().is_some() {
					return self.bind_attribute(
						binding,
						key,
						element.unwrap_or(key),
					);
				}
				let target = match (binding.address.entity(), element) {
					(Some(name), _) => self.place(name)?,
					(None, Some(element)) => {
						CompTarget::Entity(element.clone())
					}
					(None, None) => CompTarget::This,
				};
				let component = self.bound_type(binding)?;
				self.insert_linked(key, |keys| {
					Self::component_ref(binding, component, target, keys)
				})
			}
		}
	}

	/// Lower a binding valued prop of the instance keyed `site`: an entity
	/// related to it mirroring the source into the props' field
	/// `prop`, the whole document for an empty one, so it never renders and
	/// despawns with the instance.
	pub fn prop_binding(
		&mut self,
		site: &EntityKey,
		prop: &str,
		binding: &BindingExpr,
	) -> Result {
		let name = match prop.is_empty() {
			true => "props",
			false => prop,
		};
		let key = self.attribute(site, name, default(), &default())?;
		self.seed_value(&key)?;
		let field = match prop.is_empty() {
			true => FieldPath::default(),
			false => FieldPath::parse(prop),
		};
		self.insert_linked(&key, |keys| {
			FieldRef::new(field.clone())
				.with_record(RecordPath::PropsOf(keys.entity(site.clone())))
		})?;
		// the source resolves from the instance, the binding entity being
		// outside the hierarchy; an `$entity` is a component beside the instance
		match binding.source {
			BindingSource::Record | BindingSource::Prop => {
				let document = match binding.source {
					BindingSource::Prop => RecordPath::Props,
					_ => RecordPath::Ancestor,
				};
				self.insert_linked(&key, |keys| {
					SourceFieldRef::new(binding.address.field().clone())
						.with_record(document)
						.with_subject(keys.entity(site.clone()))
				})
			}
			BindingSource::Res => {
				let field = self.resource_ref(binding)?;
				self.insert(&key, &field)
			}
			BindingSource::Param => {
				let param = Self::param_ref(binding)?;
				self.insert(&key, &param)
			}
			BindingSource::User => {
				let field = self.user_ref(binding)?;
				self.insert(&key, &field)
			}
			BindingSource::Entity if binding.address.attribute().is_some() => {
				self.bind_attribute(binding, &key, site)
			}
			BindingSource::Entity => {
				let target = match binding.address.entity() {
					Some(name) => self.place(name)?,
					None => CompTarget::Entity(site.clone()),
				};
				let component = self.bound_type(binding)?;
				self.insert_linked(&key, |keys| {
					Self::component_ref(binding, component, target, keys)
				})
			}
		}
	}

	/// Lower `binding`, an `$entity` binding to a component field, as the
	/// one-way source of the attribute entity keyed `bound`, whose sink binds
	/// the field `field` of the component keyed `owner`: the owner itself
	/// where it names no place.
	pub(super) fn bound_source(
		&mut self,
		binding: &BindingExpr,
		bound: &EntityKey,
		owner: &EntityKey,
		field: &str,
	) -> Result {
		if binding.address.attribute().is_some() {
			bevybail!(
				"`{field}=$entity:..` binds a component field to an attribute, \
				 which a component field never reads"
			);
		}
		self.seed_value(bound)?;
		let target = match binding.address.entity() {
			Some(name) => self.place(name)?,
			None => CompTarget::Entity(owner.clone()),
		};
		let component = self.bound_type(binding)?;
		self.insert_linked(bound, |keys| {
			let field = Self::component_ref(binding, component, target, keys);
			ReflectSourceRef::new(field.component, field.field, field.target)
		})
	}

	/// Bind the entity keyed `key` to the attribute `binding` names, on
	/// `this` where it names no place.
	fn bind_attribute(
		&mut self,
		binding: &BindingExpr,
		key: &EntityKey,
		this: &EntityKey,
	) -> Result {
		let address = binding.address.clone();
		let owner = match address.entity() {
			None => this.clone(),
			Some(name) => match ReservedRef::parse(name.as_str()) {
				None => name.clone(),
				Some(ReservedRef::BuildRoot | ReservedRef::SnippetRoot) => {
					self.root.clone()
				}
				Some(
					ReservedRef::PageRoot
					| ReservedRef::Router
					| ReservedRef::Instance,
				) => bevybail!(
					"`$entity:{address}` names an attribute of `{name}`, and a \
					 binding takes one its own document writes"
				),
			},
		};
		self.attribute_bindings.push(AttributeBinding {
			key: key.clone(),
			owner,
			address,
		});
		Ok(())
	}

	/// Resolve every binding to an attribute, the whole [`Value`] of the
	/// attribute's own entity.
	///
	/// # Errors
	/// Errors at a binding to an attribute the document never writes, or to
	/// the one it is the value of.
	pub fn bind_attributes(&mut self) -> Result {
		for AttributeBinding {
			key,
			owner,
			address,
		} in core::mem::take(&mut self.attribute_bindings)
		{
			let target = address
				.attribute()
				.as_ref()
				.and_then(|name| self.body.attribute(&owner, name))
				.ok_or_else(|| {
					bevyhow!(
						"`$entity:{address}` names an attribute its document \
						 never writes, a component's field is `Type.field`"
					)
				})
				.and_then(|target| match target == key {
					true => Err(bevyhow!(
						"`$entity:{address}` binds an attribute to itself"
					)),
					false => target.xok(),
				})
				.map_err(|error| match self.spans.get(&key) {
					Some(span) => {
						SourceError::located(error, span.start as usize)
					}
					None => error,
				})?;
			self.insert_linked(&key, |keys| {
				ReflectFieldRef::new(DefId::of::<Value>(), "")
					.with_target(keys.entity(target))
			})?;
		}
		Ok(())
	}

	/// The def id of the resource or component an `$res` or `$entity` binding
	/// names, which its parse requires. A binding is resolved as it lowers,
	/// so a type this binary does not register is refused here rather than
	/// syncing nothing.
	fn bound_type(&self, binding: &BindingExpr) -> Result<DefId> {
		let unregistered = || {
			bevyhow!(
				"the binding `{}` names no registered component or resource",
				binding.address
			)
		};
		match binding.address.component() {
			Some(AddressComponent::Def(def)) => {
				let def_ids = self.parsers.def_ids();
				match def_ids.registration(self.types, def)?.is_some()
					|| def_ids.declared().contains_key(def)
				{
					true => def.clone().xok(),
					false => Err(unregistered()),
				}
			}
			Some(AddressComponent::Named(name)) => {
				let def_ids = self.parsers.def_ids();
				match ReflectName::new(name.clone())
					.carried_registration(self.types)
				{
					Some(registration) => {
						def_ids.of(self.types, registration.type_id())
					}
					// a type the package declares by its schema alone
					None => def_ids
						.declared_named(name)
						.map(|(def, _)| def.clone())
						.ok_or_else(unregistered),
				}
			}
			None => {
				bevybail!("the binding `{}` names no type", binding.address)
			}
		}
	}

	/// The resource field an `$res` binding names.
	fn resource_ref(&self, binding: &BindingExpr) -> Result<ResourceFieldRef> {
		ResourceFieldRef::new(
			self.bound_type(binding)?,
			binding.address.field().to_string(),
		)
		.xok()
	}

	/// The field of the user's a `$user` binding names.
	fn user_ref(&self, binding: &BindingExpr) -> Result<UserFieldRef> {
		UserFieldRef::new(
			self.bound_type(binding)?,
			binding.address.field().clone(),
		)
		.xok()
	}

	/// The launch param a `$param` binding names.
	fn param_ref(binding: &BindingExpr) -> Result<ParamRef> {
		let param = ParamRef::new(binding.address.field().to_string())?;
		match &binding.init {
			Some(init) => param.with_default(LiteralValues::plain(init)?),
			None => param,
		}
		.xok()
	}

	/// The `component` field an `$entity` binding names, on `target`.
	fn component_ref(
		binding: &BindingExpr,
		component: DefId,
		target: CompTarget,
		keys: &mut KeySentinels,
	) -> ReflectFieldRef {
		let mut field = ReflectFieldRef::new(
			component,
			binding.address.field().to_string(),
		);
		field.target = match target {
			CompTarget::This => BindingTarget::This,
			CompTarget::Entity(key) => BindingTarget::Entity(keys.entity(key)),
			CompTarget::Reserved(name) => BindingTarget::Reserved(name),
			CompTarget::Descendant { ancestor, steps } => {
				BindingTarget::Descendant { ancestor, steps }
			}
			CompTarget::Instance => BindingTarget::Instance,
		};
		field
	}

	/// What an `$entity:name/` place targets: the entity `name` keys, or a
	/// reserved one the sync pass resolves.
	fn place(&self, name: &EntityKey) -> Result<CompTarget> {
		if let Some(target) = self.descendant_place(name.as_str()) {
			return target.xok();
		}
		match ReservedRef::parse(name.as_str()) {
			Some(ReservedRef::PageRoot | ReservedRef::Router) => {
				CompTarget::Reserved(name.as_str().into()).xok()
			}
			Some(ReservedRef::Instance) => CompTarget::Instance.xok(),
			// a name no `bx:ref` takes that names a registered component is
			// the nearest holder of it, resolved lazily as `Router` is
			None if !self.refs.contains(name.as_str())
				&& self.names_component(name.as_str()) =>
			{
				CompTarget::Reserved(name.as_str().into()).xok()
			}
			_ => self.reference(name.as_str()).map(CompTarget::Entity),
		}
	}

	/// Components joined by `/`, ie `AlvikRobot/LeftWheel`: the nearest
	/// holder of the first, then down to the one holder of each next,
	/// resolved lazily as `Router` is. `None` where any part names no
	/// registered component, or the first a `bx:ref`.
	fn descendant_place(&self, name: &str) -> Option<CompTarget> {
		let (ancestor, steps) = name.split_once('/')?;
		let steps = steps.split('/').map(SmolStr::from).collect::<Vec<_>>();
		(ReservedRef::parse(ancestor).is_none()
			&& !self.refs.contains(ancestor)
			&& self.names_component(ancestor)
			&& steps.iter().all(|step| self.names_component(step)))
		.then(|| CompTarget::Descendant {
			ancestor: ancestor.into(),
			steps,
		})
	}

	/// Whether `name` is the short type path of a registered component.
	fn names_component(&self, name: &str) -> bool {
		self.types
			.get_with_short_type_path(name)
			.is_some_and(|registration| {
				registration.data::<ReflectComponent>().is_some()
			})
	}

	/// Seed a default [`Value`] for a binding's sync to fill, keeping one
	/// already there.
	fn seed_value(&mut self, key: &EntityKey) -> Result {
		match self.entity(key).contains_typed::<Value>() {
			true => Ok(()),
			false => self.insert(key, &Value::default()),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn world() -> World { (ScenePlugin, RecordPlugin).into_world() }

	/// The sole element tagged `tag`.
	fn element(world: &mut World, tag: &str) -> Entity {
		world
			.query::<(Entity, &Element)>()
			.iter(world)
			.find(|(_, element)| element.tag() == tag)
			.map(|(entity, _)| entity)
			.unwrap()
	}

	fn attribute(world: &mut World, tag: &str, name: &str) -> Value {
		let element = element(world, tag);
		ElementWorldMut::new(world.entity_mut(element))
			.attribute(name)
			.unwrap()
			.clone()
	}

	/// An attribute's `=init` shows while nothing fills its field, and is the
	/// record's default.
	#[beet_core::test]
	fn an_attribute_shows_its_init() {
		let mut world = world();
		BsxParser::spawn(
			&mut world,
			r#"<main {Record{value:{}}}><a title=$record:motto="beets"/></main>"#,
		)
		.unwrap();
		world.update_local();
		attribute(&mut world, "a", "title").xpect_eq(Value::str("beets"));
		let main = element(&mut world, "main");
		world
			.get::<RecordDefault>(main)
			.unwrap()
			.0
			.clone()
			.xpect_eq(value!({ "motto": "beets" }));
	}

	/// An attribute is bound wherever its element is written, and followed
	/// both ways.
	#[beet_core::test]
	fn binds_an_attribute_both_ways() {
		for markup in [
			r#"<svg><rect bx:ref="bottom" fill="red"/><path stroke=$entity:bottom/@fill/></svg>"#,
			// written later
			r#"<svg><path stroke=$entity:bottom/@fill/><rect bx:ref="bottom" fill="red"/></svg>"#,
			// by the key markup mints
			r#"<svg><rect fill="red"/><path stroke=$entity:0/rect.0/@fill/></svg>"#,
		] {
			let mut world = world();
			BsxParser::spawn(&mut world, markup).unwrap();
			world.update_local();
			attribute(&mut world, "path", "stroke").xpect_eq(Value::str("red"));

			let rect = element(&mut world, "rect");
			ElementWorldMut::new(world.entity_mut(rect))
				.set_attribute("fill", "blue");
			world.update_local();
			attribute(&mut world, "path", "stroke")
				.xpect_eq(Value::str("blue"));

			let path = element(&mut world, "path");
			ElementWorldMut::new(world.entity_mut(path))
				.set_attribute("stroke", "green");
			world.update_local();
			attribute(&mut world, "rect", "fill").xpect_eq(Value::str("green"));
		}
	}

	/// With no place it is the element's own, and the reserved root's by name.
	#[beet_core::test]
	fn binds_an_attribute_of_this_element_and_the_root() {
		let mut world = world();
		BsxParser::spawn(
			&mut world,
			r#"<svg color="tan"><rect fill="red" stroke=$entity:@fill color=$entity:BuildRoot/@color/></svg>"#,
		)
		.unwrap();
		world.update_local();
		attribute(&mut world, "rect", "stroke").xpect_eq(Value::str("red"));
		attribute(&mut world, "rect", "color").xpect_eq(Value::str("tan"));
	}

	/// Text shows an attribute, one itself bound to a document included.
	#[beet_core::test]
	fn text_follows_a_bound_attribute() {
		let mut world = world();
		BsxParser::spawn(
			&mut world,
			r#"<main {Record{value: {tone:"red"}}}><p>{$entity:swatch/@fill}</p><rect bx:ref="swatch" fill=$record:tone/></main>"#,
		)
		.unwrap();
		world.update_local();
		world.update_local();
		let paragraph = element(&mut world, "p");
		let text = world.get::<Children>(paragraph).unwrap()[0];
		world
			.get::<Value>(text)
			.unwrap()
			.xpect_eq(Value::str("red"));
	}

	/// A prop bound to an attribute mirrors its value into the instance.
	#[beet_core::test]
	fn binds_a_prop_to_an_attribute() {
		let body = BsxParser::body(
			&world(),
			r#"<main><rect bx:ref="swatch" fill="red"/><Instance document="./Card" props={tone:$entity:swatch/@fill}/></main>"#,
		)
		.unwrap();
		body.entities[&EntityKey::parse("0/Instance.0/@tone").unwrap()]
			.get(DefId::of::<ReflectFieldRef>().as_str())
			.unwrap()
			.xpect_eq(value!({
				"component": "org.beet.core#value",
				"field": "",
				"target": { "Entity": "swatch/@fill" },
				"sink": false
			}));
	}

	#[beet_core::test]
	fn refuses_an_attribute_never_written() {
		for (markup, expected) in [
			(
				r#"<svg><rect bx:ref="bottom"/><path stroke=$entity:bottom/@fill/></svg>"#,
				"`$entity:bottom/@fill` names an attribute its document never",
			),
			(
				"<svg><path stroke=$entity:nowhere/@fill/></svg>",
				"never writes",
			),
			// a text node has no attributes
			(r#"<p class="a">{$entity:@class}</p>"#, "never writes"),
			("<p class=$entity:@class/>", "to itself"),
			(
				"<p class=$entity:PageRoot/@class/>",
				"its own document writes",
			),
		] {
			BsxParser::spawn(&mut world(), markup)
				.unwrap_err()
				.to_string()
				.xpect_contains(expected);
		}
	}
}
