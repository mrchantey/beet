//! What a deployed process is allowed to do with the resources declared
//! alongside it, stated by the resource and lowered by the compute.

use crate::prelude::*;
use beet_core::prelude::*;

/// A permission a running process needs on one declared resource.
///
/// Declared by the resource block (which knows what it is and what a consumer
/// does with it) and **lowered** by the compute block (which knows the
/// provider's mechanism): AWS compute renders IAM statements, Cloudflare compute
/// would render wrangler bindings. Neither side hand-writes the other's ARNs.
///
/// Nothing here is provider-shaped: the [`kind`](Self::kind) is a plain string
/// the declaring block owns, so a Cloudflare block mints `"r2_bucket"` without
/// touching this module. The compute that cannot lower a kind fails loudly
/// naming it, which is what replaces the compile-time exhaustiveness a closed
/// enum used to promise and never delivered (its readers all had catch-alls).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessGrant {
	/// The resource kind, a constant owned by the declaring block, ie
	/// [`S3BucketBlock::ACCESS_KIND`](crate::prelude::S3BucketBlock::ACCESS_KIND).
	pub kind: SmolStr,
	/// The resolved resource name, ie `beet-site--prod--analytics`.
	pub name: String,
	/// What the process may do with it.
	pub permissions: AccessPermissions,
}

impl AccessGrant {
	/// A read-only grant on `name`, ie a bucket the deploy publishes and the
	/// process only serves.
	pub fn read(kind: impl Into<SmolStr>, name: impl Into<String>) -> Self {
		Self {
			kind: kind.into(),
			name: name.into(),
			permissions: AccessPermissions::Read,
		}
	}
	/// A read/write grant on `name`, ie a table the process records to.
	pub fn read_write(
		kind: impl Into<SmolStr>,
		name: impl Into<String>,
	) -> Self {
		Self {
			kind: kind.into(),
			name: name.into(),
			permissions: AccessPermissions::ReadWrite,
		}
	}
}

/// What a grant permits, lowered by the compute to its provider's action sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessPermissions {
	Read,
	ReadWrite,
}

/// A set of grants, ie those a compute lowers: what the resources it reaches
/// declared ([`ReachesQuery::access`]).
///
/// A sorted set by construction (ordered by kind, name, permissions, exact
/// duplicates removed): the grants are semantically a set, so making them one is
/// what guarantees a policy renders identically across runs. Contribution
/// order can never matter, and a reordering of declarations in markup never
/// shows a spurious plan diff.
#[derive(Debug, Default, Clone, Deref)]
pub struct AccessGrants(Vec<AccessGrant>);

impl AccessGrants {
	pub fn new(mut grants: Vec<AccessGrant>) -> Self {
		grants.sort_by(|left, right| {
			(&left.kind, &left.name, left.permissions as u8).cmp(&(
				&right.kind,
				&right.name,
				right.permissions as u8,
			))
		});
		grants.dedup();
		Self(grants)
	}
}

/// The resources a compute's runtime reaches beyond the package store it
/// boots from, each named by `bx:ref`:
/// `<LambdaBlock {Reaches([$entity:events, $entity:archive])}/>`. The compute
/// lowers exactly the grants those declare and no other's, so two computes
/// of one stack reach only what each names. The package store, a
/// [`DatabaseRef`](crate::prelude::DatabaseRef) target and what a compute
/// names in its own fields (a mail box's buckets) need no entry here.
#[derive(Debug, Default, Clone, PartialEq, Eq, Reflect, Component)]
#[reflect(Component, Default)]
pub struct Reaches(#[entities] pub Vec<Entity>);

/// The grants a compute lowers: those the resources it reaches declared.
#[derive(SystemParam)]
pub struct ReachesQuery<'w, 's> {
	reaches: Query<'w, 's, &'static Reaches>,
	#[cfg(feature = "rds_postgres_block")]
	databases: Query<'w, 's, &'static crate::prelude::DatabaseRef>,
}

impl ReachesQuery<'_, '_> {
	/// The grants `scope`'s declarations lowered for `compute`: what it
	/// declares itself, what each [`Reaches`] target and its
	/// [`DatabaseRef`](crate::prelude::DatabaseRef) target declare, and what
	/// each of `implicit` declares, ie the package store it boots from. A
	/// [`Reaches`] target declaring no grant in `scope` is an error naming
	/// it, since it is a resource of another stack or none at all.
	pub fn access(
		&self,
		scope: &RenderScope,
		compute: Entity,
		implicit: impl IntoIterator<Item = Entity>,
	) -> Result<AccessGrants> {
		let named = self
			.reaches
			.get(compute)
			.map(|reaches| reaches.0.clone())
			.unwrap_or_default();
		if let Some(target) =
			named.iter().find(|target| !scope.declares(**target))
		{
			bevybail!(
				"`Reaches` names entity {target}, which declares no grant in \
				 this stack: name a resource of the compute's own stack, ie \
				 an `<S3BucketBlock bx:ref=..>`"
			);
		}
		#[cfg(feature = "rds_postgres_block")]
		let database = self.databases.get(compute).ok().map(|db| db.0);
		#[cfg(not(feature = "rds_postgres_block"))]
		let database = None;
		scope
			.access_of(
				core::iter::once(compute)
					.chain(named)
					.chain(database)
					.chain(implicit),
			)
			.xok()
	}
}
