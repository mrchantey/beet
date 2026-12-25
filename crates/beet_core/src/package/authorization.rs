//! [`AuthorizationRecord`]: `org.beet.authorization`, the [`Permission`]s the
//! user authorized one package, and the [`PermissionRefusal`] a package
//! meets without them (design items 140 and 158).
use crate::prelude::*;

/// `org.beet.authorization`, in the user's home: the [`Permission`]s they
/// authorized one package for collections of theirs outside its own space,
/// keyed by the digest of the package's address ([`rkey_of`](Self::rkey_of)),
/// the address itself in the body.
///
/// Written when the user authorizes what a package requests, never by the
/// package, so it cannot forge one: a `<Collection>` for this collection is
/// refused at compile, and a package's records never write it. Per package
/// and not per release, so it follows the package as it releases, and a
/// release requesting a permission it lacks is prompted again
/// ([`covers`](Self::covers)). Revoked by removing a collection's
/// permissions from it, or the record itself.
///
/// ```
/// # use beet_core::prelude::*;
/// let package = PackageAddress::parse("@did:plc:beet/shop").unwrap();
/// let profile = Nsid::parse("org.beet.profile").unwrap();
/// let read = Permission::new(&profile, CollectionSource::Home, &[PermissionAction::Read]).unwrap();
/// let mut authorization = AuthorizationRecord::new(package).unwrap();
/// authorization.covers(&[read.clone()]).xpect_false();
/// authorization.authorize(&[read.clone()]);
/// authorization.covers(&[read]).xpect_true();
/// // a release requesting one more action is prompted again
/// let update = Permission::new(&profile, CollectionSource::Home, &[
/// 	PermissionAction::Read,
/// 	PermissionAction::Update,
/// ])
/// .unwrap();
/// authorization.covers(&[update]).xpect_false();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizationRecord {
	/// The package authorized, by account and name, never a version.
	pub package: PackageAddress,
	/// The permissions authorized.
	#[serde(default)]
	pub permissions: Vec<Permission>,
}

impl AtprotoRecord for AuthorizationRecord {
	const COLLECTION: Nsid = nsid!("org.beet.authorization");
}

impl AuthorizationRecord {
	/// An authorization of `package` for nothing yet.
	///
	/// ## Errors
	/// Errors when the address names a version or a branch, or no account
	/// and package, since an authorization follows a package across its
	/// releases.
	pub fn new(package: PackageAddress) -> Result<Self> {
		let parts = package.parts();
		if parts.account.is_none() || parts.name.is_none() {
			bevybail!(
				"`{package}` names no account and package, which an \
				 authorization is given to"
			);
		}
		if parts.requirement.is_some() || parts.branch.is_some() {
			bevybail!(
				"`{package}` names a version or branch, and an authorization \
				 follows a package across its releases"
			);
		}
		Self {
			package,
			permissions: Vec::new(),
		}
		.xok()
	}

	/// The key the authorization of `package` lives at, the digest of its
	/// address.
	pub fn rkey_of(package: &PackageAddress) -> Rkey {
		Rkey::digest(package.as_str())
	}

	/// The key this authorization lives at.
	pub fn rkey(&self) -> Rkey { Self::rkey_of(&self.package) }

	/// Whether a permission authorized allows `action` on `collection` in
	/// `source`.
	pub fn allows(
		&self,
		collection: &Nsid,
		source: CollectionSource,
		action: PermissionAction,
	) -> bool {
		self.permissions
			.iter()
			.any(|permission| permission.allows(collection, source, action))
	}

	/// Whether everything each of `requested` allows is authorized.
	pub fn covers(&self, requested: &[Permission]) -> bool {
		Permission::cover(&self.permissions, requested)
	}

	/// Authorize `permissions`, each replacing what was authorized for its
	/// collection where it lives.
	pub fn authorize(&mut self, permissions: &[Permission]) {
		for permission in permissions {
			let (collection, source) =
				(permission.collection(), permission.source());
			self.permissions.retain(|held| {
				held.collection() != collection || held.source() != source
			});
			self.permissions.push(permission.clone());
		}
		self.permissions.sort();
	}

	/// Revoke every permission for `collection`, wherever it lives,
	/// answering whether one was authorized.
	pub fn revoke(&mut self, collection: &Nsid) -> bool {
		let before = self.permissions.len();
		self.permissions
			.retain(|permission| permission.collection() != *collection);
		self.permissions.len() != before
	}

	/// `ours` and `theirs`, two devices' versions of one package's
	/// authorization, merged three ways against `base`, the version both
	/// last synced, action by action: one either gave since stays given and
	/// one either revoked is revoked, whatever else the other changed, so no
	/// sync brings back what a user took away. `None` for a side holding no
	/// authorization, one with nothing left in it among them, and for the
	/// answer where nothing is.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let shop = PackageAddress::parse("@did:plc:beet/shop").unwrap();
	/// let read = |collection: &str| {
	/// 	let collection = Nsid::parse(collection).unwrap();
	/// 	Permission::new(&collection, CollectionSource::Home, &[PermissionAction::Read]).unwrap()
	/// };
	/// let mut base = AuthorizationRecord::new(shop).unwrap();
	/// base.authorize(&[read("org.beet.profile")]);
	/// let mut theirs = base.clone();
	/// theirs.authorize(&[read("org.beet.diary")]);
	/// // revoked here, while another device allowed the diary
	/// AuthorizationRecord::merge(Some(&base), None, Some(&theirs))
	/// 	.unwrap()
	/// 	.unwrap()
	/// 	.permissions
	/// 	.xpect_eq(vec![read("org.beet.diary")]);
	/// ```
	///
	/// ## Errors
	/// Errors as [`Permission::new`] does.
	pub fn merge(
		base: Option<&Self>,
		ours: Option<&Self>,
		theirs: Option<&Self>,
	) -> Result<Option<Self>> {
		let given = |side: Option<&Self>| {
			side.into_iter()
				.flat_map(|side| &side.permissions)
				.flat_map(|permission| {
					let (source, collection) =
						(permission.source(), permission.collection());
					permission
						.actions()
						.into_iter()
						.map(move |action| (source, collection.clone(), action))
				})
				.collect::<BTreeSet<_>>()
		};
		let Some(package) = ours.or(theirs).map(|side| side.package.clone())
		else {
			return Ok(None);
		};
		let (base, ours, theirs) = (given(base), given(ours), given(theirs));
		let mut merged =
			BTreeMap::<(CollectionSource, Nsid), Vec<PermissionAction>>::new();
		for held in ours.union(&theirs) {
			let is_revoked = base.contains(held)
				&& !(ours.contains(held) && theirs.contains(held));
			if !is_revoked {
				let (source, collection, action) = held.clone();
				merged.entry((source, collection)).or_default().push(action);
			}
		}
		let mut permissions = merged
			.into_iter()
			// a public repo is read by anyone, so its read alone is nothing
			.filter(|((source, _), actions)| {
				*source != CollectionSource::Public
					|| actions.iter().any(|act| *act != PermissionAction::Read)
			})
			.map(|((source, collection), actions)| {
				Permission::new(&collection, source, &actions)
			})
			.collect::<Result<Vec<_>>>()?;
		permissions.sort();
		(!permissions.is_empty())
			.then_some(Self {
				package,
				permissions,
			})
			.xok()
	}

	/// The lexicon form of the record.
	pub fn value_schema() -> ValueSchema {
		let field = |key: &str, schema: ValueSchema, description: &str| {
			NamedFieldSchema::new(key, schema)
				.with_description(SmolStr::from(description))
		};
		ValueSchema::Struct(StructSchema {
			name: Some("AuthorizationRecord".into()),
			description: Some(
				"The permissions a user authorized one package for \
				 collections of theirs outside its own space, keyed by the \
				 digest of its address, written by the user and never by the \
				 package."
					.into(),
			),
			allow_additional: false,
			fields: vec![
				field(
					"package",
					ValueSchema::String(default()),
					"The package authorized, by account and name, never a \
					 version.",
				),
				field(
					"permissions",
					ValueSchema::List(ListSchema {
						item: Box::new(ValueSchema::String(default())),
						min_items: None,
						max_items: None,
						unique: true,
					}),
					"The atproto permission strings authorized, each a \
					 `repo:` or `space:` permission naming one collection.",
				),
			],
		})
	}
}

/// A package refused an action on a collection of the user's, the typed
/// error a write answers and a read's [`RecordFailureKind::Unauthorized`]
/// says, so the page can render it: either its entry never requested the
/// action, or the user has not authorized everything it requests of the
/// collection.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}", self.message())]
pub struct PermissionRefusal {
	/// The package refused, `None` where nothing names the package
	/// requesting.
	pub package: Option<PackageAddress>,
	/// The collection.
	pub collection: Nsid,
	/// Where it lives.
	pub from: CollectionSource,
	/// The action refused.
	pub action: PermissionAction,
	/// What the package's entry requests of the collection, sorted.
	pub requested: Vec<PermissionAction>,
}

impl PermissionRefusal {
	/// The refusal `err` is, where it is one.
	pub fn of(err: &BevyError) -> Option<&Self> { err.downcast_ref::<Self>() }

	/// Whether the package's entry never requested the action, so no
	/// authorization could allow it.
	pub fn unrequested(&self) -> bool { !self.requested.contains(&self.action) }

	fn message(&self) -> String {
		let package = self.package.as_ref().map_or_else(
			|| "a package naming no address".into(),
			ToString::to_string,
		);
		let place = self.from.described();
		let requested = PermissionAction::list(&self.requested);
		match self.unrequested() {
			true => format!(
				"`{package}` may not {} `{}` in {place}: its entry requests \
				 only to {requested} it",
				self.action, self.collection,
			),
			false => format!(
				"`{package}` may not {} `{}` in {place}: it requests to \
				 {requested} it, which the user has not authorized",
				self.action, self.collection,
			),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn shop() -> PackageAddress {
		PackageAddress::parse("@did:plc:beet/shop").unwrap()
	}

	fn profile() -> Nsid { Nsid::parse("org.beet.profile").unwrap() }

	fn home(actions: &[PermissionAction]) -> Permission {
		Permission::new(&profile(), CollectionSource::Home, actions).unwrap()
	}

	/// One key per package however it is released, and none for a version.
	#[crate::test]
	fn keys_an_authorization_by_package() {
		AuthorizationRecord::new(shop())
			.unwrap()
			.rkey()
			.xpect_eq(AuthorizationRecord::rkey_of(&shop()));
		AuthorizationRecord::new(
			PackageAddress::parse("@did:plc:beet/shop@1.2").unwrap(),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("across its releases");
		AuthorizationRecord::new(PackageAddress::parse("shop").unwrap())
			.unwrap_err()
			.to_string()
			.xpect_contains("names no account");
	}

	/// Authorizing replaces a collection's permission, revoking removes it.
	#[crate::test]
	fn authorizes_and_revokes() {
		let mut authorization = AuthorizationRecord::new(shop()).unwrap();
		authorization.authorize(&[home(&[PermissionAction::Read])]);
		authorization.authorize(&[home(&[
			PermissionAction::Read,
			PermissionAction::Update,
		])]);
		authorization.permissions.len().xpect_eq(1);
		authorization
			.allows(
				&profile(),
				CollectionSource::Home,
				PermissionAction::Update,
			)
			.xpect_true();
		// the same collection in the public repo is another permission
		authorization
			.allows(
				&profile(),
				CollectionSource::Public,
				PermissionAction::Update,
			)
			.xpect_false();
		authorization.revoke(&profile()).xpect_true();
		authorization.revoke(&profile()).xpect_false();
		authorization.permissions.xpect_empty();
	}
}
