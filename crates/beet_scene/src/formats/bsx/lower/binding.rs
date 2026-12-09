//! `@` bindings: each to the sync components of its source.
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
}

impl ReservedRef {
	/// Every reserved place name.
	pub const NAMES: &[&str] =
		&["BuildRoot", "SnippetRoot", "PageRoot", "Router"];

	/// Classify a place name, `None` for a user `bx:ref` name.
	pub fn parse(name: &str) -> Option<Self> {
		match name {
			"BuildRoot" => Some(Self::BuildRoot),
			"SnippetRoot" => Some(Self::SnippetRoot),
			"PageRoot" => Some(Self::PageRoot),
			"Router" => Some(Self::Router),
			_ => None,
		}
	}
}

/// What an `@comp` binding binds, an entity of the body by key.
#[derive(Debug, Clone, PartialEq)]
enum CompTarget {
	This,
	Entity(EntityKey),
	Reserved(SmolStr),
}

impl Lowering<'_> {
	/// Lower `binding` onto the entity keyed `key`, an `@comp` with no
	/// place binding `element` where given and the entity itself otherwise.
	pub fn binding(
		&mut self,
		binding: &BindingExpr,
		key: &EntityKey,
		element: Option<&EntityKey>,
	) -> Result {
		match binding.source {
			BindingSource::Doc => {
				let mut field = FieldRef::new(binding.address.field().clone());
				if let Some(init) = &binding.init {
					field = field.with_init(LiteralValues::plain(init)?);
				}
				self.insert(key, &field)
			}
			BindingSource::Prop => self.insert(
				key,
				&FieldRef::new(binding.address.field().clone())
					.with_document(DocumentPath::Props),
			),
			BindingSource::Res => {
				self.seed_value(key)?;
				let field = self.resource_ref(binding)?;
				self.insert(key, &field)
			}
			BindingSource::Comp => {
				self.seed_value(key)?;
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
	/// related to it mirroring the source into the props document's field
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
				.with_document(DocumentPath::Entity(keys.entity(site.clone())))
		})?;
		// the source resolves from the instance, the binding entity being
		// outside the hierarchy; an `@comp` is a component beside the instance
		match binding.source {
			BindingSource::Doc | BindingSource::Prop => {
				let document = match binding.source {
					BindingSource::Prop => DocumentPath::Props,
					_ => DocumentPath::Ancestor,
				};
				self.insert_linked(&key, |keys| {
					SourceFieldRef::new(binding.address.field().clone())
						.with_document(document)
						.with_subject(keys.entity(site.clone()))
				})
			}
			BindingSource::Res => {
				let field = self.resource_ref(binding)?;
				self.insert(&key, &field)
			}
			BindingSource::Comp => {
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

	/// The def id of the resource or component an `@res` or `@comp` binding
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
			Some(AddressComponent::Def(def)) => self
				.parsers
				.def_ids()
				.registration(self.types, def)?
				.ok_or_else(unregistered)?
				.xmap(|_| def.clone())
				.xok(),
			Some(AddressComponent::Named(name)) => {
				let registration = ReflectName::new(name.clone())
					.carried_registration(self.types)
					.ok_or_else(unregistered)?;
				self.parsers
					.def_ids()
					.of(self.types, registration.type_id())
			}
			None => {
				bevybail!("the binding `{}` names no type", binding.address)
			}
		}
	}

	/// The resource field an `@res` binding names.
	fn resource_ref(&self, binding: &BindingExpr) -> Result<ResourceFieldRef> {
		ResourceFieldRef::new(
			self.bound_type(binding)?,
			binding.address.field().to_string(),
		)
		.xok()
	}

	/// The `component` field an `@comp` binding names, on `target`.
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
		};
		field
	}

	/// What an `@comp:name/` place targets: the entity `name` keys, or a
	/// reserved one the sync pass resolves.
	fn place(&self, name: &EntityKey) -> Result<CompTarget> {
		match ReservedRef::parse(name.as_str()) {
			Some(ReservedRef::PageRoot | ReservedRef::Router) => {
				CompTarget::Reserved(name.as_str().into()).xok()
			}
			_ => self.reference(name.as_str()).map(CompTarget::Entity),
		}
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
