//! [`FieldOrigin`]: the record a binding's value comes from, through every
//! instance it was passed by.
use crate::prelude::*;

/// Where the value a [`FieldRef`] binds comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldOrigin {
	/// The field at `path` of the record on `record`, bound directly or
	/// passed down as a prop.
	Record {
		/// The entity holding the record.
		record: Entity,
		/// The field's path from the record's root, every [`FieldScope`]
		/// applied.
		path: FieldPath,
	},
	/// A prop no record is passed as, fixed per instance.
	Fixed,
	/// A prop holding several values, each passed on its own, ie `$prop` read
	/// whole where one of its fields was given a record's.
	Several,
}

/// Follows a binding to its [`FieldOrigin`].
#[derive(SystemParam)]
pub struct FieldOriginQuery<'w, 's> {
	records: RecordResolver<'w, 's>,
	scopes: FieldScopeQuery<'w, 's>,
	/// The attribute entities of each instance, those passing it a value
	/// among them.
	attributes: Query<'w, 's, &'static Attributes>,
	passed: Query<'w, 's, (&'static SourceFieldRef, &'static FieldRef)>,
}

impl FieldOriginQuery<'_, '_> {
	/// Where the value `field` binds on `subject` comes from.
	pub fn origin(&self, subject: Entity, field: &FieldRef) -> FieldOrigin {
		let host = self.records.entity(subject, &field.record);
		let path = self.scopes.resolved_path(
			subject,
			&field.field_path,
			&field.record,
			host,
		);
		match field.record.is_props() {
			true => self.prop(host, path),
			false => FieldOrigin::Record { record: host, path },
		}
	}

	/// The instance whose [`Props`] a binding of `subject` to its props reads.
	pub fn instance(&self, subject: Entity) -> Entity {
		self.records.entity(subject, &RecordPath::Props)
	}

	/// Where each value a binding passes the instance `host` comes from.
	pub fn passed(&self, host: Entity) -> impl Iterator<Item = FieldOrigin> {
		self.sinks(host)
			.map(move |(entity, source, _)| self.source(entity, source))
	}

	/// The bindings passing the instance `host` a value, and the field of its
	/// props each is passed as.
	fn sinks(
		&self,
		host: Entity,
	) -> impl Iterator<Item = (Entity, &SourceFieldRef, &FieldPath)> {
		self.attributes
			.get(host)
			.into_iter()
			.flat_map(|attributes| attributes.iter())
			.filter_map(move |entity| {
				let (source, sink) = self.passed.get(entity).ok()?;
				(sink.record.is_props()
					&& self.records.entity(entity, &sink.record) == host)
					.then_some((entity, source, &sink.field_path))
			})
	}

	/// Where the prop at `path` of the instance `host` comes from.
	fn prop(&self, host: Entity, path: FieldPath) -> FieldOrigin {
		// the nearest passed above it holds it
		if let Some((entity, source, field)) = self
			.sinks(host)
			.filter(|(_, _, field)| path.starts_with(field))
			.max_by_key(|(_, _, field)| field.len())
		{
			return self.source(entity, source).join(&path[field.len()..]);
		}
		let passes_below = self
			.sinks(host)
			.filter(|(_, _, field)| field.starts_with(&path))
			.any(|(entity, source, _)| {
				self.source(entity, source) != FieldOrigin::Fixed
			});
		match passes_below {
			true => FieldOrigin::Several,
			false => FieldOrigin::Fixed,
		}
	}

	/// Where the value `source` mirrors comes from, resolved as its sync
	/// resolves it: an instance passing a prop on reads the props above it.
	fn source(&self, entity: Entity, source: &SourceFieldRef) -> FieldOrigin {
		let Some(subject) = source.subject.fixed(entity) else {
			return FieldOrigin::Fixed;
		};
		let host = match (&source.record, &source.subject) {
			(RecordPath::Props, BindingTarget::Entity(_)) => {
				self.records.entity_above(subject, &source.record)
			}
			_ => self.records.entity(subject, &source.record),
		};
		let path = self.scopes.resolved_path(
			subject,
			&source.field_path,
			&source.record,
			host,
		);
		match source.record.is_props() {
			true => self.prop(host, path),
			false => FieldOrigin::Record { record: host, path },
		}
	}
}

impl FieldOrigin {
	/// The origin of the field at `rest` below this one.
	fn join(self, rest: &[FieldSegment]) -> Self {
		match self {
			Self::Record { record, path } => Self::Record {
				record,
				path: path
					.into_inner()
					.into_iter()
					.chain(rest.iter().cloned())
					.collect::<Vec<_>>()
					.into(),
			},
			// a value that is several is several still, whichever is read
			other => other,
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The origin of the binding on `subject`.
	fn origin(world: &mut World, subject: Entity) -> FieldOrigin {
		let field = world.get::<FieldRef>(subject).unwrap().clone();
		world.with_state::<FieldOriginQuery, _>(|origins| {
			origins.origin(subject, &field)
		})
	}

	/// A prop is followed up through each instance that passed it on, to the
	/// record its outermost was given.
	#[crate::test]
	fn follows_a_prop_to_its_record() {
		let mut world = RecordPlugin::world();
		let page = world
			.spawn(Record::inline(value!({ "user": { "name": "ada" } })))
			.id();
		let outer = world.spawn((ChildOf(page), Props::default())).id();
		let inner = world.spawn((ChildOf(outer), Props::default())).id();
		let pass = |world: &mut World, to: Entity, field, source| {
			world.spawn((
				AttributeOf::new(to),
				FieldRef::new(field).with_record(RecordPath::PropsOf(to)),
				SourceFieldRef::new(source)
					.with_record(match to == outer {
						true => RecordPath::Ancestor,
						false => RecordPath::Props,
					})
					.with_subject(to),
			));
		};
		pass(&mut world, outer, "person", "user");
		pass(&mut world, inner, "who", "person");
		let read = |world: &mut World, parent, field: &str| {
			world
				.spawn((
					ChildOf(parent),
					FieldRef::new(FieldPath::parse(field))
						.with_record(RecordPath::Props),
				))
				.id()
		};
		let name = read(&mut world, inner, "who.name");
		origin(&mut world, name).xpect_eq(FieldOrigin::Record {
			record: page,
			path: FieldPath::parse("user.name"),
		});
		let still = read(&mut world, inner, "title");
		origin(&mut world, still).xpect_eq(FieldOrigin::Fixed);
		let whole = read(&mut world, inner, "");
		origin(&mut world, whole).xpect_eq(FieldOrigin::Several);
	}
}
