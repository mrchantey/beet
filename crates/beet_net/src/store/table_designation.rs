//! [`TableDesignation`]: a marker naming the table store a package keeps one
//! kind of rows in, and [`DesignatedTablesQuery`], which finds it.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// A marker spread on a table store's declaration, designating it as the
/// tables its package keeps one kind of rows in: [`PackageTableStore`] for
/// the package's own, [`UserTableStore`] for its users'. The declaration is
/// found per package ([`DesignatedTablesQuery`]), never as the nearest store
/// above a consumer, so no other table consumer finds it by accident.
pub trait TableDesignation: Component {
	/// Whether only the runtime's own package reaches them, a package loaded
	/// beside it (a command rendering another entry, a hosted package)
	/// finding none and its own designation inert.
	const RUNTIME_ONLY: bool;
	/// What the designated tables hold, ie `the package tables`.
	const TABLES: &'static str;
	/// A declaration designating them, as an error suggests it.
	const EXAMPLE: &'static str;

	/// The tables of the package `entity` belongs to, waiting out a
	/// designated declaration whose table store is still attaching.
	///
	/// ## Errors
	/// Errors as [`DesignatedTablesQuery::get`] refuses, once the wait is
	/// over.
	#[cfg(feature = "std")]
	fn resolve(
		entity: &AsyncEntity,
	) -> impl MaybeSend + Future<Output = Result<TableStore>>
	where
		Self: Sized,
	{
		async move {
			let mut backoff = Backoff::default().with_max_attempts(5).stream();
			while backoff.next().await.is_some() {
				if let Some(store) = entity
					.with_state::<DesignatedTablesQuery<Self>, _>(
						|entity, query| query.find(entity),
					)
					.await??
				{
					return Ok(store);
				}
			}
			entity
				.with_state::<DesignatedTablesQuery<Self>, _>(
					|entity, query| query.get(entity),
				)
				.await?
		}
	}
}

/// Resolves the tables a [`TableDesignation`] marks for the package an
/// entity belongs to: the root of the nearest [`PackageFiles`] at or above it,
/// the runtime's own package where the designation is
/// [`RUNTIME_ONLY`](TableDesignation::RUNTIME_ONLY) ([`OwnPackageQuery`]).
#[derive(SystemParam)]
pub struct DesignatedTablesQuery<'w, 's, M: TableDesignation> {
	package: OwnPackageQuery<'w, 's>,
	designations: Query<'w, 's, (Entity, Option<&'static TableStore>), With<M>>,
	markers: Query<'w, 's, &'static M>,
	unregistered: UnregisteredQuery<'w, 's>,
	actions: AncestorQuery<'w, 's, (), With<PartitionAction>>,
}

impl<M: TableDesignation> DesignatedTablesQuery<'_, '_, M> {
	/// The tables of `subject`'s package, `None` while its one designation
	/// has yet to attach its table store.
	///
	/// ## Errors
	/// Errors when `subject` belongs to no package, to a package other than
	/// the runtime's own, or to one designating no tables or several, and
	/// when it is a partition action's ([`PartitionAction`]), which reads
	/// its partition through its scope.
	pub fn find(&self, subject: Entity) -> Result<Option<TableStore>> {
		self.designation(subject)?.1.xok()
	}

	/// The declaration designated as the tables of `subject`'s package,
	/// whether or not its table store has attached.
	///
	/// ## Errors
	/// Errors as [`find`](Self::find) does.
	pub fn declaration(&self, subject: Entity) -> Result<Entity> {
		self.designation(subject)?.0.xok()
	}

	/// The marker designating the tables of `subject`'s package, which says how
	/// they are kept and reaches none of them, so a partition action may ask.
	///
	/// ## Errors
	/// Errors as [`find`](Self::find) does but for a partition action.
	pub fn marker(&self, subject: Entity) -> Result<&M> {
		self.markers.get(self.marked(subject)?)?.xok()
	}

	/// The declaration [`marker`](Self::marker) is on, for what else it says of
	/// how they are kept.
	///
	/// ## Errors
	/// Errors as [`marker`](Self::marker) does.
	pub fn marked(&self, subject: Entity) -> Result<Entity> {
		self.sole(subject).map(|(entity, _)| entity)
	}

	/// The tables of `subject`'s package.
	///
	/// ## Errors
	/// Errors as [`find`](Self::find) does, and when the designation has no
	/// table store, naming what it holds unregistered.
	pub fn get(&self, subject: Entity) -> Result<TableStore> {
		match self.designation(subject)? {
			(_, Some(store)) => store.xok(),
			(entity, None) => Err(self.unattached(subject, entity)),
		}
	}

	/// The tables of `subject`'s package or why they cannot be had, `None`
	/// where it designates none or belongs to no package of this runtime's.
	pub fn designated(&self, subject: Entity) -> Option<Result<TableStore>> {
		let root = self.root(subject).ok()?;
		match self.in_package(root).is_empty() {
			true => None,
			false => Some(self.get(subject)),
		}
	}

	/// Why the designation at `entity` gave `subject` no table store, naming
	/// what it holds unregistered.
	pub fn unattached(&self, subject: Entity, entity: Entity) -> BevyError {
		match self.unregistered.names(entity).as_slice() {
			[] => bevyhow!(
				"{} {subject} needs, designated at {entity}, never attached a \
				 table store: give the designation a table store declaration, \
				 ie {}",
				M::TABLES,
				M::EXAMPLE
			),
			names => bevyhow!(
				"{} {subject} needs, designated at {entity}, never attached a \
				 table store: this binary does not register its declaration \
				 ({}), so build it with the feature that does",
				M::TABLES,
				names
					.iter()
					.map(|name| format!("`{name}`"))
					.collect::<Vec<_>>()
					.join(", ")
			),
		}
	}

	/// The one designation in `subject`'s package, refused as
	/// [`find`](Self::find) documents.
	fn designation(
		&self,
		subject: Entity,
	) -> Result<(Entity, Option<TableStore>)> {
		if self.actions.contains(subject) {
			return Err(PartitionAction::refusal(subject));
		}
		self.sole(subject)
	}

	/// The one designation in `subject`'s package.
	fn sole(&self, subject: Entity) -> Result<(Entity, Option<TableStore>)> {
		let root = self.root(subject)?;
		let marker = ShortName::of::<M>();
		match self.in_package(root).as_slice() {
			[designation] => designation.clone().xok(),
			[] => bevybail!(
				"{subject} needs {} and its package declares none: spread \
				 `{marker}` on a table store declaration, ie {}",
				M::TABLES,
				M::EXAMPLE
			),
			many => bevybail!(
				"{subject}'s package designates {} `{marker}` table stores, \
				 at {}: designate one",
				many.len(),
				many.iter()
					.map(|(entity, _)| entity.to_string())
					.collect::<Vec<_>>()
					.join(", ")
			),
		}
	}

	/// The root of the package `entity` belongs to, which must be the
	/// runtime's own where only it reaches the tables.
	fn root(&self, entity: Entity) -> Result<Entity> {
		match M::RUNTIME_ONLY {
			true => self.package.root(entity),
			false => self.package.package_root(entity),
		}
	}

	/// Every designation of the package rooted at `root`.
	fn in_package(&self, root: Entity) -> Vec<(Entity, Option<TableStore>)> {
		self.designations
			.iter()
			.filter(|(entity, _)| self.root(*entity).ok() == Some(root))
			.map(|(entity, store)| (entity, store.cloned()))
			.collect()
	}
}
