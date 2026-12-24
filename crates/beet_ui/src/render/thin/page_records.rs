//! [`PageRecords`]: what a page shows of its user's records, found in the
//! tree it was rendered from.
use super::*;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Works out the [`PageTable`] of a rendered page.
///
/// A binding or a script is in it only where what a full runtime does with it
/// is all a thin one does. Anything else reading a record of the user's makes
/// the page a full runtime's as well, its field listed in
/// [`PageSubject::full`] where the record is one the table holds.
#[derive(SystemParam)]
pub(super) struct PageRecords<'w, 's> {
	origins: FieldOriginQuery<'w, 's>,
	fields: Query<
		'w,
		's,
		(&'static FieldRef, &'static Value, Has<SourceFieldRef>),
	>,
	/// Each record kept by nothing but its place in the page.
	records: Query<
		'w,
		's,
		(&'static Record, &'static RecordDefault),
		(
			Without<RecordFailure>,
			Without<RecordParams>,
			Without<SeedFile>,
			Without<RecordProducer>,
		),
	>,
	any_record: Query<'w, 's, (), With<Record>>,
	layers: RecordsQuery<'w, 's>,
	elements: ElementQuery<'w, 's>,
	classes: Query<'w, 's, &'static Classes>,
	attributes: Query<'w, 's, &'static Attributes>,
	children: Query<'w, 's, &'static Children>,
	/// What no renderer writes, a held or disabled entity left out.
	not_rendered: Query<'w, 's, (), With<NotRendered>>,
	events: Query<'w, 's, &'static OnEvent>,
	configs: Query<'w, 's, &'static ScriptConfig>,
	text: ElementTextQuery<'w, 's>,
}

/// A table as it is found.
struct TableBuilder<'a> {
	table: PageTable,
	/// Whether something on the page is a full runtime's to serve.
	needs_full: bool,
	/// The index of each record met in the table's subjects, `None` for one
	/// the table cannot hold.
	subjects: HashMap<Entity, Option<u32>>,
	nodes: &'a PageNodes,
	/// The class each element's own style is declared under.
	inline_classes: &'a HashMap<Entity, ClassName>,
}

impl PageTable {
	/// The table of `page`, rendered as `nodes`, and whether something on it
	/// needs a full runtime that its documents did not say.
	pub(crate) fn of_page(
		world: &mut World,
		page: &ThinPage,
		nodes: &PageNodes,
		inline_classes: &HashMap<Entity, ClassName>,
	) -> Result<(Self, bool)> {
		let mut builder = TableBuilder {
			table: PageTable {
				contract: Self::CONTRACT,
				store: page.store.clone(),
				upstream: page.upstream.clone(),
				sandbox: page.sandbox.clone(),
				..default()
			},
			needs_full: false,
			subjects: default(),
			nodes,
			inline_classes,
		};
		let handlers = world.with_state::<PageRecords, _>(|records| {
			for entity in nodes.walked() {
				records.push_bindings(&mut builder, *entity);
			}
			records.handlers(nodes)
		});
		// what a script reaches is the registry's to name, so before the next
		// borrow of the world
		if !handlers.is_empty() {
			let record = ComponentIdent::record(world)?;
			world.with_state::<PageRecords, _>(|records| {
				for handler in &handlers {
					records.push_script(&mut builder, &record, handler);
				}
			});
		}
		builder.push_followers(world);
		(builder.table, builder.needs_full).xok()
	}
}

/// The click handler `script` of the element `host`.
struct ClickHandler {
	host: Entity,
	script: Entity,
}

impl PageRecords<'_, '_> {
	/// Each click handler of the page `nodes`, in its order.
	fn handlers(&self, nodes: &PageNodes) -> Vec<ClickHandler> {
		nodes
			.walked()
			.iter()
			.flat_map(|host| {
				self.children
					.get(*host)
					.into_iter()
					.flatten()
					.filter(|child| {
						self.events
							.get(**child)
							.is_ok_and(|event| event.event == OnEvent::CLICK)
					})
					.map(|script| ClickHandler {
						host: *host,
						script: *script,
					})
			})
			.collect()
	}

	/// Add every binding on `entity`: its own, its attributes' and those of
	/// what it holds unrendered.
	fn push_bindings(&self, builder: &mut TableBuilder, entity: Entity) {
		self.push_binding(builder, entity, None);
		for attribute in self.attributes_of(entity) {
			self.push_binding(builder, attribute, Some(entity));
		}
		for hidden in self
			.children
			.get(entity)
			.into_iter()
			.flatten()
			.filter(|child| self.not_rendered.contains(**child))
			.flat_map(|child| self.children.iter_descendants_inclusive(*child))
			.flat_map(|child| {
				core::iter::once(child).chain(self.attributes_of(child))
			}) {
			// an entity no renderer writes shows nothing a thin runtime could
			if let Ok((field, ..)) = self.fields.get(hidden) {
				let origin = self.origins.origin(hidden, field);
				self.push_follower(builder, origin);
			}
		}
	}

	fn attributes_of(&self, entity: Entity) -> impl Iterator<Item = Entity> {
		self.attributes
			.get(entity)
			.into_iter()
			.flat_map(|attributes| attributes.iter())
	}

	/// Add the binding on `bound`, an attribute of `element` or a node of its
	/// own.
	fn push_binding(
		&self,
		builder: &mut TableBuilder,
		bound: Entity,
		element: Option<Entity>,
	) {
		let Ok((field, value, is_passed)) = self.fields.get(bound) else {
			return;
		};
		// one passing a value on is followed by what reads the prop
		if is_passed && field.record.is_props() {
			return;
		}
		let origin = self.origins.origin(bound, field);
		let binding = match &origin {
			FieldOrigin::Fixed => return,
			FieldOrigin::Several => None,
			FieldOrigin::Record { record, path } => self
				.shows_field(*record, path, value)
				.then(|| match element {
					Some(element) => {
						self.attribute_slot(builder, element, bound)
					}
					None => self.text_slot(builder, bound, value),
				})
				.flatten()
				.and_then(|(node, slot, served)| {
					PageBinding {
						node,
						slot,
						subject: self.subject(builder, *record)?,
						field: path.to_string().into(),
						served,
					}
					.xsome()
				}),
		};
		match binding {
			Some(binding) => builder.table.bindings.push(binding),
			None => self.push_follower(builder, origin),
		}
	}

	/// Whether `value` is the field at `path` of the record on `record` and
	/// nothing more: an address its host mounted, ie, is not.
	fn shows_field(
		&self,
		record: Entity,
		path: &FieldPath,
		value: &Value,
	) -> bool {
		self.records.get(record).is_ok_and(|(record, _)| {
			record.value.field_ref(path).unwrap_or(&Value::Null) == value
		})
	}

	/// Where the text of `entity` is shown, `None` where it is no text a thin
	/// runtime may write.
	fn text_slot(
		&self,
		builder: &TableBuilder,
		entity: Entity,
		value: &Value,
	) -> Option<(NodePath, PageSlot, SmolStr)> {
		if self.elements.get(entity).is_ok() {
			return None;
		}
		let place = builder.nodes.place(entity)?;
		(
			place.path.clone()?,
			PageSlot::Text {
				offset: place.offset as u32,
			},
			value.to_string().into(),
		)
			.xsome()
	}

	/// Where the attribute `bound` of `element` is shown, `None` where it is
	/// no attribute or a control's state decides it.
	fn attribute_slot(
		&self,
		builder: &TableBuilder,
		element: Entity,
		bound: Entity,
	) -> Option<(NodePath, PageSlot, SmolStr)> {
		let view = self.elements.get(element).ok()?;
		let attribute = view
			.attributes
			.iter()
			.find(|attribute| attribute.entity == bound)?;
		let name = attribute.key();
		let is_state = view.element.displays_value()
			&& matches!(name, "value" | "checked" | "selected");
		let is_repeated = view
			.attributes
			.iter()
			.filter(|attribute| attribute.key() == name)
			.count()
			> 1;
		if is_state || is_repeated {
			return None;
		}
		let node = builder.nodes.place(element)?.path.clone()?;
		let (classes, served) = match name {
			"class" => {
				let inline = builder.inline_classes.get(&element);
				let classes = self
					.classes
					.get(element)
					.into_iter()
					.flat_map(|classes| classes.iter())
					.chain(inline)
					.map(ClassName::as_selector)
					.collect::<Vec<_>>()
					.xtap(|classes| classes.sort());
				let served = InlineTokens::class_attribute(
					view.class_attribute(),
					inline,
				);
				(classes, served.unwrap_or_default())
			}
			// a null is an attribute with no value
			_ => (Vec::new(), match attribute.value {
				Value::Null => String::new(),
				value => value.to_string(),
			}),
		};
		(
			node,
			PageSlot::Attribute {
				name: name.into(),
				classes,
			},
			served.into(),
		)
			.xsome()
	}

	/// The index of the record on `entity` in the table, added the first time
	/// it is met, `None` where a thin runtime cannot keep it.
	fn subject(
		&self,
		builder: &mut TableBuilder,
		entity: Entity,
	) -> Option<u32> {
		if let Some(subject) = builder.subjects.get(&entity) {
			return *subject;
		}
		let subject = builder
			.table
			.store
			.is_some()
			.then(|| self.page_subject(entity))
			.flatten()
			.map(|subject| {
				builder.table.subjects.push(subject);
				(builder.table.subjects.len() - 1) as u32
			});
		builder.subjects.insert(entity, subject);
		subject
	}

	/// The record on `entity` as a tab keeps it, `None` for one it would not
	/// keep in its user's store, one read from a store here, and one whose
	/// default a script cannot hold.
	fn page_subject(&self, entity: Entity) -> Option<PageSubject> {
		let (record, default) = self.records.get(entity).ok()?;
		let id = record.id.as_ref()?;
		let target = id.target()?;
		let is_tabs = self.layers.of(entity).is_none_or(|records| {
			records.in_memory(id)
				&& records.layer(id).is_ok_and(|layer| layer == Layer::User)
		});
		if !is_tabs || !Self::is_portable(&default.0) {
			return None;
		}
		PageSubject {
			key: PatchRecord::rkey_of(&target, &None).as_str().into(),
			target: target.to_string().into(),
			declared: AtprotoValue::try_from(default.0.clone())
				.ok()?
				.into_wire(),
			full: Vec::new(),
		}
		.xsome()
	}

	/// Whether a script holds `value` whole: it has one number, exact to 53
	/// bits, and no bytes.
	fn is_portable(value: &Value) -> bool {
		const MAX_SAFE: u64 = (1 << 53) - 1;
		match value {
			Value::Int(value) => value.unsigned_abs() <= MAX_SAFE,
			Value::Uint(value) => *value <= MAX_SAFE,
			Value::Bytes(_) => false,
			Value::List(items) => items.iter().all(Self::is_portable),
			Value::Map(map) => {
				map.iter().all(|(_, value)| Self::is_portable(value))
			}
			_ => true,
		}
	}

	/// Something shows or answers `origin` that is a full runtime's to serve.
	fn push_follower(&self, builder: &mut TableBuilder, origin: FieldOrigin) {
		let FieldOrigin::Record { record, path } = origin else {
			builder.needs_full |= origin == FieldOrigin::Several;
			return;
		};
		builder.needs_full = true;
		if let Some(subject) = self.subject(builder, record) {
			let full = &mut builder.table.subjects[subject as usize].full;
			let path = path.to_string().into();
			if !full.contains(&path) {
				full.push(path);
			}
		}
	}

	/// Add the click handler `handler`, which reads and writes a record as
	/// `ident` by its host's config.
	fn push_script(
		&self,
		builder: &mut TableBuilder,
		ident: &ComponentIdent,
		handler: &ClickHandler,
	) {
		let config =
			self.configs.get(handler.host).cloned().unwrap_or_default();
		let node = builder
			.nodes
			.place(handler.host)
			.and_then(|place| place.path.clone());
		let (Some(node), true) = (node, config.world) else {
			builder.needs_full = true;
			return;
		};
		let (record, scope) = match self
			.origins
			.origin(handler.host, &FieldRef::new(FieldPath::default()))
		{
			FieldOrigin::Record { record, path } => {
				(record, path.to_string().into())
			}
			_ => return,
		};
		let subject = self.subject(builder, record);
		// a record is in reach and is not a tab's to keep, so whatever the
		// script calls of it is a full runtime's
		builder.needs_full |=
			subject.is_none() && self.any_record.contains(record);
		let refusal =
			|result: Result| result.err().map(|err| err.to_string().into());
		builder.table.scripts.push(PageScript {
			node,
			event: OnEvent::CLICK.into(),
			source: ScriptBody::wrap(&ScriptBody::event(
				&self.text.script_source(handler.script),
			))
			.into(),
			timeout: config.limits.timeout.as_millis() as u64,
			console: config.console,
			record: subject.map(|subject| PageReach {
				subject,
				read: refusal(config.assert_readable(ident)),
				write: refusal(config.assert_writable(ident)),
			}),
			scope,
		});
	}
}

impl TableBuilder<'_> {
	/// Add what reads its instance's props by more than a binding, ie a
	/// picture drawn by a script of them, where a record is passed as one
	/// ([`NeedsRuntime::follows`]).
	fn push_followers(&mut self, world: &mut World) {
		let registry = world.resource::<AppTypeRegistry>().clone();
		let followers = {
			let registry = registry.read();
			self.nodes
				.walked()
				.iter()
				.copied()
				.filter(|entity| Self::follows(world, &registry, *entity))
				.collect::<Vec<_>>()
		};
		if followers.is_empty() {
			return;
		}
		world.with_state::<PageRecords, _>(|records| {
			for entity in followers {
				let instance = records.origins.instance(entity);
				for origin in records.origins.passed(instance) {
					records.push_follower(self, origin);
				}
			}
		});
	}

	/// Whether a component of `entity`, an element's own aside, follows what
	/// it is given.
	fn follows(
		world: &World,
		registry: &bevy::reflect::TypeRegistry,
		entity: Entity,
	) -> bool {
		let Ok(entity) = world.get_entity(entity) else {
			return false;
		};
		entity
			.archetype()
			.components()
			.iter()
			.filter_map(|id| world.components().get_info(*id)?.type_id())
			.filter(|type_id| *type_id != core::any::TypeId::of::<Element>())
			.filter_map(|type_id| registry.get(type_id))
			.filter_map(|registration| {
				(
					registration.data::<ReflectNeedsRuntime>()?,
					registration.data::<ReflectComponent>()?,
				)
					.xsome()
			})
			.any(|(needs, component)| {
				component
					.reflect(entity)
					.is_some_and(|value| needs.follows(value))
			})
	}
}
