//! Element lowering: the tag dispatch, and the seams a type opens in it.
use super::lowering::*;
use super::schema::*;
use crate::literal::*;
use beet_core::prelude::*;
use bevy::reflect::CreateTypeData;
use bevy::reflect::Reflect;
use bevy::reflect::TypeInfo;
use bevy::reflect::TypeRegistration;

/// A component authored from its whole element rather than from attributes
/// that are its fields, ie `<Rule>`, whose attributes are style declarations.
/// Register `#[reflect(FromElement)]` and the lowering hands its tag here,
/// its value the component as a save would write it. Read with no world.
///
/// A binding values one of its [`BOUND_ATTRIBUTES`](Self::BOUND_ATTRIBUTES)
/// as it values an html attribute: the attribute is an entity of its own
/// ([`Attribute`]), its [`Value`] synced from the source, which the component
/// reads at run time, so `<Token value=$prop:tone>` follows its prop.
/// [`from_element`](Self::from_element) still sees the binding as written,
/// and refuses one valuing any other attribute.
pub trait FromElement: Sized {
	/// The attributes a binding may value, none unless the component reads
	/// them from its attribute entities.
	const BOUND_ATTRIBUTES: &'static [&'static str] = &[];

	/// Read the component off `element`, its directives rewritten.
	fn from_element(element: &BsxElement) -> Result<Self>;
}

/// Reflect type data for a [`FromElement`] component, so the lowering reads a
/// tag known only by name.
#[derive(Clone)]
pub struct ReflectFromElement {
	from_element: fn(&BsxElement) -> Result<Box<dyn Reflect>>,
	/// [`FromElement::BOUND_ATTRIBUTES`].
	bound_attributes: &'static [&'static str],
}

impl ReflectFromElement {
	/// Whether `attr` is an attribute a binding values, lowered as the
	/// element's own.
	fn binds(&self, attr: &BsxAttribute) -> bool {
		self.bound_attributes.contains(&attr.key.as_str())
			&& matches!(attr.value, AttrValue::Expr(ValueExpr::Binding(_)))
	}
}

impl<T: FromElement + Reflect> CreateTypeData<T> for ReflectFromElement {
	fn create_type_data(_input: ()) -> Self {
		Self {
			from_element: |element| {
				T::from_element(element)
					.map(|value| Box::new(value) as Box<dyn Reflect>)
			},
			bound_attributes: T::BOUND_ATTRIBUTES,
		}
	}
}

impl Lowering<'_> {
	/// The headless tag, `<Entity>`: an entity whose components are all
	/// spreads, so it renders no element.
	pub const ENTITY_TAG: &'static str = "Entity";

	/// Lower `el` onto the entity keyed `key`, its own already added.
	pub fn element(
		&mut self,
		el: &BsxElement,
		key: EntityKey,
		parent: Option<&EntityKey>,
	) -> Result {
		// a `slot` routes the whole node into a slot of its parent
		if let Some(slot) = el.slot_routing()
			&& parent.is_some()
		{
			self.insert(&key, &slot)?;
		}
		match el.tag.as_str() {
			"slot" => self.slot(el, &key),
			// the headless tag, its entity carrying spreads, directives and
			// children with no head of its own, never bevy's `Entity` type
			Self::ENTITY_TAG => self.content(el, &key),
			_ if el.is_named() => self.named(el, &key),
			_ => {
				self.insert(&key, &Element::new(el.tag.clone()))?;
				if el.tag == "template" {
					self.insert_reflected(&key, &Prefab)?;
				}
				self.content(el, &key)
			}
		}
	}

	/// Add a unit component the registry need not hold a serde form for.
	fn insert_reflected<T: bevy::reflect::TypePath>(
		&mut self,
		key: &EntityKey,
		_component: &T,
	) -> Result {
		self.entity(key)
			.insert(DefId::of::<T>().as_str(), Value::map());
		Ok(())
	}

	/// Lower a `<slot>`, its children the fallback. One that is itself routed
	/// forwards its content.
	fn slot(&mut self, el: &BsxElement, key: &EntityKey) -> Result {
		let target = match el.attribute("name") {
			Some(name) => SlotTarget::named(name),
			None => SlotTarget::new(),
		};
		self.insert(key, &target)?;
		self.spreads(el, key)?;
		self.children(&el.children, key, None)
	}

	/// Lower an element's neutral content: its attributes, spreads and
	/// children.
	fn content(&mut self, el: &BsxElement, key: &EntityKey) -> Result {
		for attr in el.plain_attributes() {
			self.html_attribute(attr, key)?;
		}
		self.spreads(el, key)?;
		self.children(&el.children, key, None)
	}

	/// Lower one HTML attribute of the entity keyed `owner` as an entity of
	/// its own, an `$entity` binding in it binding the owner.
	fn html_attribute(
		&mut self,
		attr: &BsxAttribute,
		owner: &EntityKey,
	) -> Result {
		let components = EntityBody::default()
			.with_typed(&Attribute::new(attr.key.clone()))?;
		let key = self.attribute(owner, &attr.key, components, &attr.span)?;
		match &attr.value {
			AttrValue::Flag | AttrValue::Spread(_) => Ok(()),
			AttrValue::Str(string) => {
				self.insert(&key, &Value::Str(string.into()))
			}
			AttrValue::Expr(expr) => self
				.value_expr(expr, &key, Some(owner))
				.map_err(|error| attr.span.locate(error)),
		}
	}

	/// Lower an uppercase tag: a component, a template or a resource, else a
	/// name held as nothing registered it. A tag resolves as a body key does
	/// ([`DefIds::resolve_key`]), so an invocation built from a def id, ie a
	/// `Layout::of::<T>()`, lowers as its short name would.
	fn named(&mut self, el: &BsxElement, key: &EntityKey) -> Result {
		let Some((registration, kind)) = self
			.parsers
			.def_ids()
			.resolve_key(self.types, &el.tag)?
			.and_then(|registration| {
				NameKind::of(registration)
					.map(|kind| (registration.clone(), kind))
			})
		else {
			return match self.parsers.def_ids().widget_named(&el.tag) {
				Some((def, widget)) => {
					self.scene_widget(el, def.as_str().into(), widget, key)
				}
				None => self.unregistered(el, key),
			};
		};
		match kind {
			NameKind::Template => self.template(el, &registration, key),
			NameKind::Resource => self.resource(el, &registration, key),
			NameKind::Component => self.component(el, &registration, key),
		}
	}

	/// Lower a `#[template]` tag to its invocation, an attribute beyond its
	/// props an attribute entity the root element it builds takes, its
	/// children its slot children.
	fn template(
		&mut self,
		el: &BsxElement,
		registration: &TypeRegistration,
		key: &EntityKey,
	) -> Result {
		verify_props(el, registration)?;
		let props = match registration.type_info() {
			TypeInfo::Struct(info) => info.field_names(),
			_ => &[],
		};
		let is_prop = |attr: &&BsxAttribute| props.contains(&attr.key.as_str());
		// a template is built once from its props, so nothing would follow a
		// binding into one
		if let Some(bound) = el
			.plain_attributes()
			.filter(is_prop)
			.find(|attr| attr.is_binding())
		{
			bevybail!(
				"`<{} {}=$..>`: a template prop takes a literal, a binding \
				has nothing to sync with",
				el.tag,
				bound.key
			);
		}
		let value = match &el.tag_literal {
			Some(named) => self.values().named_value(named, registration)?,
			None => self.attributes_value(el, registration)?,
		};
		let name = self.key(registration)?;
		self.entity(key).insert(name, value);
		for attr in el.plain_attributes().filter(|attr| !is_prop(attr)) {
			self.html_attribute(attr, key)?;
		}
		self.spreads(el, key)?;
		self.children(&el.children, key, Some(&el.tag))
	}

	/// Lower the tag of a [`SceneWidget`] as a `#[template]`'s is.
	fn scene_widget(
		&mut self,
		el: &BsxElement,
		def: SmolStr,
		widget: &SceneWidget,
		key: &EntityKey,
	) -> Result {
		if let Some(bound) = el
			.plain_attributes()
			.find(|attr| widget.has_prop(&attr.key) && attr.is_binding())
		{
			bevybail!(
				"`<{} {}=$..>`: a template prop takes a literal, a binding \
				has nothing to sync with",
				el.tag,
				bound.key
			);
		}
		let mut props = match &el.tag_literal {
			Some(named) => self.values().named_to_held(named),
			None => self.attributes_to_held(el),
		};
		if let Value::Map(map) = &mut props {
			map.0.retain(|name, _| widget.has_prop(name));
			// `ButtonVariant::Text` names the variant `Text`: with no type to
			// read it by, its path is dropped here
			for value in map.0.values_mut() {
				if let Value::Str(text) = value
					&& let Some((_, variant)) = text.rsplit_once("::")
				{
					*value = Value::str(variant);
				}
			}
		}
		validate_props(&el.tag, &widget.schema(), props.clone(), &default())?;
		self.entity(key).insert(def, props);
		for attr in el
			.plain_attributes()
			.filter(|attr| !widget.has_prop(&attr.key))
		{
			self.html_attribute(attr, key)?;
		}
		self.spreads(el, key)?;
		self.children(&el.children, key, Some(&el.tag))
	}

	/// Lower a resource declaration: the fields it names, which patch the live
	/// resource as the body spawns, the rest keeping their values.
	fn resource(
		&mut self,
		el: &BsxElement,
		registration: &TypeRegistration,
		key: &EntityKey,
	) -> Result {
		if !el.children.is_empty() {
			bevybail!(
				"`<{}>` declares a resource and cannot have children",
				el.tag
			);
		}
		if let Some(attr) = el.plain_attributes().find(|attr| attr.is_binding())
		{
			bevybail!(
				"`<{} {}=$..>`: a binding cannot declare a resource field, use a literal",
				el.tag,
				attr.key
			);
		}
		let value = match &el.tag_literal {
			Some(named) => self.values().named_value(named, registration)?,
			None => {
				Self::assert_attributes_are_fields(
					el,
					registration.type_info(),
					&[],
				)?;
				self.attributes_value(el, registration)?
			}
		};
		let name = self.key(registration)?;
		self.entity(key).insert(name, value);
		self.spreads(el, key)
	}

	/// `true` for an attribute `registration` gives its element rather than
	/// a field ([`ElementAttributes`]), naming no field of it.
	fn is_element_attribute(
		attr: &BsxAttribute,
		registration: &TypeRegistration,
	) -> bool {
		registration
			.data::<ReflectElementAttributes>()
			.is_some_and(|data| data.attributes().contains(&attr.key.as_str()))
			&& match registration.type_info() {
				TypeInfo::Struct(info) => info.field(&attr.key).is_none(),
				_ => true,
			}
	}

	/// Lower a component tag, its binding valued attributes syncing the field
	/// they name, those it gives its element ([`ElementAttributes`]) the
	/// element's own, and its children built under it, or held by it.
	fn component(
		&mut self,
		el: &BsxElement,
		registration: &TypeRegistration,
		key: &EntityKey,
	) -> Result {
		let info = registration.type_info();
		let is_instance = info.is::<Instance>();
		let (el, bound_props) = match is_instance {
			true => Self::take_bound_props(el)?,
			false => (alloc::borrow::Cow::Borrowed(el), Vec::new()),
		};
		// a `FromElement` tag reads its attributes itself
		let (el, bound_items) =
			match registration.data::<ReflectFromElement>().is_some() {
				true => (el, default()),
				false => Self::take_bound_items(el)?,
			};
		let el = el.as_ref();
		let mut value = match (
			registration.data::<ReflectFromElement>(),
			&el.tag_literal,
		) {
			(Some(from_element), _) => reflect_value_ext::patch_to_value(
				(from_element.from_element)(el)?.as_partial_reflect(),
				self.types,
			)?,
			(None, Some(named)) => {
				let values = self.values();
				let registration =
					values.registration(&named.name).unwrap_or(registration);
				values.named_value(named, registration)?
			}
			(None, None) => {
				Self::assert_attributes_are_fields(
					el,
					info,
					registration
						.data::<ReflectElementAttributes>()
						.map(ReflectElementAttributes::attributes)
						.unwrap_or_default(),
				)?;
				self.attributes_value(el, registration)?
			}
		};
		let holds = registration.data::<ReflectHoldChildren>();
		if let Some(holds) = holds {
			self.hold_children(el, holds, &mut value)?;
		}
		let component =
			self.parsers.def_ids().of(self.types, info.type_id())?;
		self.entity(key).insert(component.as_str(), value);
		match registration.data::<ReflectFromElement>() {
			Some(from_element) => {
				for attr in el
					.plain_attributes()
					.filter(|attr| from_element.binds(attr))
				{
					self.html_attribute(attr, key)?;
				}
			}
			None => {
				for (field, binding, span) in &bound_items {
					self.bound_field(key, &component, field, binding, span)?;
				}
				self.field_bindings(el, registration, key, component)?;
				for attr in el.plain_attributes().filter(|attr| {
					Self::is_element_attribute(attr, registration)
				}) {
					self.html_attribute(attr, key)?;
				}
			}
		}
		for (prop, binding) in bound_props {
			self.prop_binding(key, &prop, &binding)?;
		}
		self.spreads(el, key)?;
		match (holds, is_instance) {
			(Some(_), _) => Ok(()),
			(None, true) => self.children(&el.children, key, Some(&el.tag)),
			(None, false) => self.children(&el.children, key, None),
		}
	}

	/// The binding valued props of an [`Instance`], each left null (or its
	/// `=init`) in the element, so the props hold every key an instance
	/// passes before its source lands. A binding written whole,
	/// `props=$record:tags`, is the empty path, the whole value.
	fn take_bound_props(
		el: &BsxElement,
	) -> Result<(
		alloc::borrow::Cow<'_, BsxElement>,
		Vec<(SmolStr, BindingExpr)>,
	)> {
		const PROPS: &str = "props";
		let seed = |binding: &BindingExpr| match &binding.init {
			Some(init) => LiteralValues::plain(init),
			None => Value::Null.xok(),
		};
		let mut owned = el.clone();
		let mut bound = Vec::new();
		for attr in owned.attributes.iter_mut().filter(|attr| attr.key == PROPS)
		{
			match &mut attr.value {
				AttrValue::Expr(ValueExpr::Binding(binding)) => {
					let binding = binding.clone();
					attr.value = AttrValue::Expr(ValueExpr::Literal(
						DataLiteral::Scalar(seed(&binding)?),
					));
					bound.push((SmolStr::default(), binding));
				}
				AttrValue::Expr(ValueExpr::Literal(DataLiteral::Struct(
					fields,
				))) => {
					for (prop, literal) in fields.iter_mut() {
						let DataLiteral::Binding(binding) = literal else {
							continue;
						};
						bound.push((prop.clone(), (**binding).clone()));
						*literal = DataLiteral::Scalar(seed(binding)?);
					}
				}
				_ => {}
			}
		}
		match bound.is_empty() {
			true => (alloc::borrow::Cow::Borrowed(el), bound),
			false => (alloc::borrow::Cow::Owned(owned), bound),
		}
		.xok()
	}

	/// The binding valued items of `el`'s list attributes, ie
	/// `args=["build", $param:board="alvik"]`, each left its `=init` in the
	/// element, with the path of the item each binds.
	fn take_bound_items(
		el: alloc::borrow::Cow<'_, BsxElement>,
	) -> Result<(
		alloc::borrow::Cow<'_, BsxElement>,
		Vec<(SmolStr, BindingExpr, SourceSpan)>,
	)> {
		let mut bound = Vec::new();
		let mut attributes = el.attributes.clone();
		for attr in attributes.iter_mut() {
			let AttrValue::Expr(ValueExpr::Literal(literal)) = &mut attr.value
			else {
				continue;
			};
			let items = Self::take_list_bindings(&attr.key, literal)
				.map_err(|error| attr.span.locate(error))?;
			bound.extend(
				items
					.into_iter()
					.map(|(path, binding)| (path, binding, attr.span.clone())),
			);
		}
		if bound.is_empty() {
			return (el, bound).xok();
		}
		let mut el = el.into_owned();
		el.attributes = attributes;
		(alloc::borrow::Cow::Owned(el), bound).xok()
	}

	/// The bindings among the items of `literal`, where it is the list of
	/// `field`, each replaced by its `=init`.
	///
	/// # Errors
	/// Errors on an item with no `=init`, since a list holds a value at every
	/// index before a source lands.
	fn take_list_bindings(
		field: &str,
		literal: &mut DataLiteral,
	) -> Result<Vec<(SmolStr, BindingExpr)>> {
		let DataLiteral::List(items) = literal else {
			return Ok(default());
		};
		let mut bound = Vec::new();
		for (index, item) in items.iter_mut().enumerate() {
			let DataLiteral::Binding(binding) = item else {
				continue;
			};
			let binding = (**binding).clone();
			*item = binding.init.clone().ok_or_else(|| {
				bevyhow!(
					"item {index} of `{field}` is a binding with no `=init`: \
					 a list holds a value at each index, ie \
					 `[$param:board=\"alvik\"]`"
				)
			})?;
			bound.push((format!("{field}.[{index}]").into(), binding));
		}
		Ok(bound)
	}

	/// Lower `el`'s children into the component holding them, each group a
	/// body of its own in the field its slot names.
	fn hold_children(
		&self,
		el: &BsxElement,
		holds: &ReflectHoldChildren,
		value: &mut Value,
	) -> Result {
		let mut groups = Vec::<(Option<SmolStr>, Vec<BsxNode>)>::new();
		for child in &el.children {
			let (slot, child) = match child {
				BsxNode::Element(child) => {
					let mut child = child.clone();
					let slot = child.slot_routing().and_then(|slot| slot.name);
					child.take_attribute("slot");
					(slot, BsxNode::Element(child))
				}
				child => (None, child.clone()),
			};
			match groups.iter_mut().find(|(name, _)| *name == slot) {
				Some((_, nodes)) => nodes.push(child),
				None => groups.push((slot, vec![child])),
			}
		}
		let Value::Map(fields) = value else {
			bevybail!("`<{}>` holds its children and has no fields", el.tag);
		};
		for (slot, nodes) in groups {
			if !nodes.iter().any(BsxNode::is_significant) {
				continue;
			}
			let field = holds.field(slot.as_deref()).ok_or_else(|| {
				bevyhow!(
					"`<{}>` has no slot `{}`: {}",
					el.tag,
					slot.as_deref().unwrap_or_default(),
					holds.describe()
				)
			})?;
			let body = Lowering::lower(
				nodes,
				LowerRoot::Container(default()),
				self.parsers,
				self.types,
			)?;
			fields.insert(field, body.body.to_value()?);
		}
		Ok(())
	}

	/// Lower each binding valued attribute of a component tag as a
	/// [`bound_field`](Self::bound_field).
	fn field_bindings(
		&mut self,
		el: &BsxElement,
		registration: &TypeRegistration,
		key: &EntityKey,
		component: DefId,
	) -> Result {
		for (attr, binding) in el
			.plain_attributes()
			.filter(|attr| !Self::is_element_attribute(attr, registration))
			.filter_map(|attr| match &attr.value {
				AttrValue::Expr(ValueExpr::Binding(binding)) => {
					Some((attr, binding))
				}
				_ => None,
			}) {
			self.bound_field(key, &component, &attr.key, binding, &attr.span)?;
		}
		Ok(())
	}

	/// Lower the binding of a component's field, a tag's attribute or a
	/// spread literal's field, onto an attribute entity of its own: the
	/// source's components and a [`ReflectFieldRef`] at the field, so the two
	/// sync both ways, or one way from another component's field
	/// ([`ReflectSourceRef`]). The bound [`Value`] never sits on the component's
	/// entity, where a renderer would read one holding no element as text.
	fn bound_field(
		&mut self,
		key: &EntityKey,
		component: &DefId,
		field: &str,
		binding: &BindingExpr,
		span: &SourceSpan,
	) -> Result {
		let bound = self.attribute(key, field, default(), span)?;
		match binding.source {
			// the sink takes the entity's one `ReflectFieldRef`, so the source
			// is its one-way counterpart beside it
			BindingSource::Entity => {
				self.bound_source(binding, &bound, key, field)?
			}
			_ => self.binding(binding, &bound, None)?,
		}
		self.insert_linked(&bound, |keys| {
			ReflectFieldRef::new(component.clone(), field)
				.with_target(keys.entity(key.clone()))
				.as_sink()
		})
	}

	/// Lower a tag nothing is registered under: an entry keyed by the name as
	/// written, its attributes or literal the value, the spawn warning and
	/// holding it, with the tag's spreads and children lowered as for any
	/// other. Structure is universal, so the entity exists in every binary
	/// and only its behavior is missing.
	fn unregistered(&mut self, el: &BsxElement, key: &EntityKey) -> Result {
		let value = match &el.tag_literal {
			Some(named) => self.values().named_to_held(named),
			None => self.attributes_to_held(el),
		};
		self.entity(key).insert(el.tag.as_str(), value);
		self.spreads(el, key)?;
		self.children(&el.children, key, None)
	}

	/// Lower every bare spread of `el` onto the entity keyed `key`.
	fn spreads(&mut self, el: &BsxElement, key: &EntityKey) -> Result {
		for attr in &el.attributes {
			if let AttrValue::Spread(spread) = &attr.value {
				self.spread_expr(spread, key)
					.map_err(|error| attr.span.locate(error))?;
			}
		}
		Ok(())
	}

	/// Lower one bare spread onto the entity keyed `key`.
	fn spread_expr(&mut self, spread: &SpreadExpr, key: &EntityKey) -> Result {
		match spread {
			SpreadExpr::Named(named) => self.spread(named, key),
			SpreadExpr::Tuple(items) => {
				for item in items {
					match item {
						SpreadItem::Named(named) => self.spread(named, key)?,
						SpreadItem::Binding(binding) => {
							self.binding(binding, key, None)?
						}
					}
				}
				Ok(())
			}
		}
	}

	/// Lower one named spread: a component, a template's invocation, a
	/// resource, or a name nothing registered. A registered component's
	/// binding valued field is a [`bound_field`](Self::bound_field), as a
	/// tag's attribute is.
	fn spread(&mut self, named: &NamedLiteral, key: &EntityKey) -> Result {
		self.refuse_element_reader(named)?;
		let (named, bound) = self.take_bound_fields(named)?;
		let (name, value) = self.values().declaration(&named)?;
		self.entity(key).insert(name, value);
		if let Some((component, bound)) = bound {
			for (field, binding) in bound {
				self.bound_field(
					key,
					&component,
					&field,
					&binding,
					&default(),
				)?;
			}
		}
		Ok(())
	}

	/// Refuse a spread naming a type that reads its element, which only its
	/// tag lowers: a spread neither holds the children ([`HoldChildren`]) nor
	/// slots them and binds its props ([`Instance`]), so it would silently
	/// build what the tag means otherwise.
	fn refuse_element_reader(&self, named: &NamedLiteral) -> Result {
		let Some(registration) = self.values().registration(&named.name) else {
			return Ok(());
		};
		let name = registration.type_info().type_path_table().short_path();
		if registration.data::<ReflectHoldChildren>().is_some() {
			bevybail!(
				"`{{{}}}` holds no children in a spread: write `<{name} ..>`, \
				 whose children it holds",
				named.name
			);
		}
		if registration.type_info().is::<Instance>() {
			bevybail!(
				"`{{{}}}` neither slots children nor binds props in a spread: \
				 write `<{name} ..>`",
				named.name
			);
		}
		Ok(())
	}

	/// `named` without its binding valued fields and list items, each with
	/// an `=init` holding it, with the component they bind and each binding,
	/// where it names a registered component.
	fn take_bound_fields(
		&self,
		named: &NamedLiteral,
	) -> Result<(NamedLiteral, Option<(DefId, Vec<(SmolStr, BindingExpr)>)>)> {
		let NamedFields::Struct(fields) = &named.fields else {
			return (named.clone(), None).xok();
		};
		let is_bound =
			|literal: &DataLiteral| matches!(literal, DataLiteral::Binding(_));
		let holds_bound = |literal: &DataLiteral| match literal {
			DataLiteral::List(items) => items.iter().any(is_bound),
			literal => is_bound(literal),
		};
		let registration =
			self.values()
				.registration(&named.name)
				.filter(|registration| {
					matches!(
						NameKind::of(registration),
						Some(NameKind::Component)
					)
				});
		let Some(registration) = registration
			.filter(|_| fields.iter().any(|(_, literal)| holds_bound(literal)))
		else {
			return (named.clone(), None).xok();
		};
		let component = self
			.parsers
			.def_ids()
			.of(self.types, registration.type_id())?;
		let (bound, mut unbound): (Vec<_>, Vec<_>) = fields
			.iter()
			.cloned()
			.partition(|(_, literal)| is_bound(literal));
		let mut bound: Vec<_> = bound
			.into_iter()
			.filter_map(|(field, literal)| match literal {
				DataLiteral::Binding(binding) => Some((field, *binding)),
				_ => None,
			})
			.collect();
		// a bound field holds its `=init` until its source lands
		unbound.extend(bound.iter().filter_map(|(field, binding)| {
			binding.init.clone().map(|init| (field.clone(), init))
		}));
		for (field, literal) in unbound.iter_mut() {
			bound.extend(Self::take_list_bindings(field, literal)?);
		}
		let named = NamedLiteral {
			name: named.name.clone(),
			fields: NamedFields::Struct(unbound),
		};
		(named, Some((component, bound))).xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A component a tag names, a route's shape.
	#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Path {
		path: SmolStr,
	}

	/// A unit component riding on an entity, a handler's shape.
	#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Handler;

	/// A component holding its children unbuilt, as a server island does.
	#[derive(Debug, Default, Clone, Component, Reflect)]
	#[reflect(Component, Default, HoldChildren)]
	struct Holder {
		content: HeldTemplate,
	}

	impl HoldChildren for Holder {
		const SLOTS: &'static [(Option<&'static str>, &'static str)] =
			&[(None, "content")];
	}

	/// A world registering the test components.
	fn world() -> World {
		let world = (ScenePlugin, RecordPlugin).into_world();
		{
			let mut registry = world.resource::<AppTypeRegistry>().write();
			registry.register::<Path>();
			registry.register::<Handler>();
			registry.register::<Holder>();
		}
		world
	}

	/// The body `markup` lowers to.
	fn body(markup: &str) -> Result<SceneBody> {
		BsxParser::body(&world(), markup)
	}

	/// The components of each entity `markup` lowers to, keys aside.
	fn components(markup: &str) -> Vec<EntityBody> {
		body(markup).unwrap().entities.into_values().collect()
	}

	/// `<Entity>` carries spreads, directives and children, renders no
	/// element and keys as any other tag.
	#[beet_core::test]
	fn the_headless_tag_is_an_entity() {
		let body = body(
			r#"<main><Entity bx:ref="group" {Handler}><p/></Entity><Entity {Handler}/></main>"#,
		)
		.unwrap();
		let keys = body
			.entities
			.keys()
			.map(ToString::to_string)
			.collect::<Vec<_>>();
		// a `bx:ref` name mints no count, so the next sibling is the first
		keys.xpect_eq(vec!["0", "group", "group/p.0", "0/Entity.0"]);
		let group = &body.entities[&EntityKey::parse("group").unwrap()];
		group.contains_typed::<Handler>().xpect_true();
		group.contains_typed::<Element>().xpect_false();

		let mut world = world();
		let body =
			BsxParser::body(&world, "<Entity {Handler}><p/></Entity>").unwrap();
		let root = world.spawn_template(body).unwrap().id();
		world.entity(root).contains::<Handler>().xpect_true();
		world.entity(root).contains::<Element>().xpect_false();
		world
			.entity(root)
			.get::<Children>()
			.unwrap()
			.len()
			.xpect_eq(1);
	}

	/// A tag is its entity's head, so a lowercase tag is the head
	/// `Element(tag)` and a component tag its component, each lowering to
	/// what the headless tag lowers with the same in a spread.
	#[beet_core::test]
	fn a_head_is_its_spread() {
		components("<div/>")
			.xpect_eq(components(r#"<Entity {Element("div")}/>"#));
		components(r#"<Path path="a" {Handler}/>"#)
			.xpect_eq(components(r#"<Entity {(Path{path:"a"}, Handler)}/>"#));
	}

	/// A type reading its element is refused in a spread, naming its tag:
	/// there it would neither hold nor slot the children.
	#[beet_core::test]
	fn an_element_reader_is_refused_in_a_spread() {
		body("<Holder><p/></Holder>").unwrap();
		body("<div {Holder}><p/></div>")
			.unwrap_err()
			.to_string()
			.xpect_contains("holds no children in a spread")
			.xpect_contains("`<Holder ..>`");
		body(r#"<div {Instance{document:"Card.bsx"}}/>"#)
			.unwrap_err()
			.to_string()
			.xpect_contains("neither slots children nor binds props")
			.xpect_contains("`<Instance ..>`");
	}

	/// A spread names a type as a tag does, so an ambiguous short path is its
	/// sole component, ie bevy's `Transform` beside the css one, and a bound
	/// field becomes a bound attribute rather than a null in a held value.
	#[beet_core::test]
	fn a_spread_binds_the_sole_component_of_an_ambiguous_name() {
		mod plain {
			use beet_core::prelude::*;
			/// A plain value sharing the component's short path.
			#[derive(Reflect)]
			#[allow(dead_code)]
			pub struct Path {
				path: SmolStr,
			}
		}
		let world = world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<plain::Path>();
		let body =
			BsxParser::body(&world, r#"<Entity {Path{path: $prop:tip}}/>"#)
				.unwrap();
		let entity = &body.entities[&EntityKey::parse("0").unwrap()];
		entity.contains_typed::<Path>().xpect_true();
		body.entities
			.contains_key(&EntityKey::parse("0/@path").unwrap())
			.xpect_true();
	}
}
