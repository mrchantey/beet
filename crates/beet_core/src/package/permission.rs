//! [`Permission`]: an [atproto permission](https://atproto.com/specs/permission)
//! a package requests for a collection of the user's outside its own space,
//! and the [`PermissionAction`]s it allows.
use crate::prelude::*;

/// An [atproto permission](https://atproto.com/specs/permission) string, the
/// unit a package requests and the user authorizes (design items 140 and
/// 158), spelled as the protocol spells it so a runtime's OAuth session can
/// request the same strings. A package requests two resources:
///
/// - `repo:<collection>`, the collection in the user's public repo, its
///   `action`s `create`, `update` and `delete`, every one where none is
///   named. Reading a public repo needs no permission.
/// - `space:org.beet.space.home`, the user's home ([`HOME_SPACE`]), its
///   `collection` the one requested, its `action`s `read`, `create`,
///   `update` and `delete`, every one where none is named.
///
/// ```
/// # use beet_core::prelude::*;
/// let profile = Nsid::parse("org.beet.profile").unwrap();
/// let permission = Permission::parse(
/// 	"space:org.beet.space.home?collection=org.beet.profile&action=read&action=update",
/// )
/// .unwrap();
/// permission.source().xpect_eq(CollectionSource::Home);
/// permission
/// 	.allows(&profile, CollectionSource::Home, PermissionAction::Update)
/// 	.xpect_true();
/// permission
/// 	.allows(&profile, CollectionSource::Home, PermissionAction::Delete)
/// 	.xpect_false();
/// // a public repo is read by anyone, so a `repo:` permission names writes
/// Permission::parse("repo:app.bsky.actor.profile?action=update").unwrap()
/// 	.actions()
/// 	.xpect_eq(vec![PermissionAction::Read, PermissionAction::Update]);
/// ```
///
/// [`HOME_SPACE`]: Self::HOME_SPACE
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect, StringPrimitive,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct Permission(SmolStr);

/// What a [`Permission`] allows on a record: atproto's `repo` and `space`
/// actions, ordered as a person lists them.
#[derive(
	Debug,
	Clone,
	Copy,
	PartialEq,
	Eq,
	PartialOrd,
	Ord,
	Hash,
	Reflect,
	Serialize,
	Deserialize,
)]
#[reflect(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionAction {
	/// Read a record.
	Read,
	/// Create one.
	Create,
	/// Change one.
	Update,
	/// Delete one.
	Delete,
}

impl Permission {
	/// The space type of the user's home, the records every package they
	/// open may be authorized to read.
	pub const HOME_SPACE: Nsid = nsid!("org.beet.space.home");

	/// Parse a permission a package may request: a `repo:` or a
	/// `space:org.beet.space.home` resource naming its collection.
	///
	/// ## Errors
	/// Errors on another resource or space, a wildcard or missing
	/// collection, or a parameter or action it does not take.
	pub fn parse(text: &str) -> Result<Self> {
		PermissionParts::read(text)?;
		Self(SmolStr::new(text)).xok()
	}

	/// The permission to take `actions` on `collection` in `source`,
	/// spelled canonically.
	///
	/// ## Errors
	/// Errors on no action, or a public repo's read alone, which needs no
	/// permission.
	pub fn new(
		collection: &Nsid,
		source: CollectionSource,
		actions: &[PermissionAction],
	) -> Result<Self> {
		let mut actions = actions.to_vec();
		actions.sort();
		actions.dedup();
		// a public repo is read by anyone, so a repo permission omits it
		if source == CollectionSource::Public {
			actions.retain(|action| *action != PermissionAction::Read);
		}
		if actions.is_empty() {
			bevybail!(
				"no permission is needed to read `{collection}` in {}",
				source.described()
			);
		}
		let params = actions
			.iter()
			.map(|action| format!("action={action}"))
			.collect::<Vec<_>>()
			.join("&");
		match source {
			CollectionSource::Public => format!("repo:{collection}?{params}"),
			CollectionSource::Home => format!(
				"space:{}?collection={collection}&{params}",
				Self::HOME_SPACE
			),
		}
		.xmap(|text| Self(text.into()))
		.xok()
	}

	/// Where the collection it names lives.
	pub fn source(&self) -> CollectionSource { self.parts().source }

	/// The collection it names.
	pub fn collection(&self) -> Nsid { self.parts().collection }

	/// What it allows, sorted, `read` always among a `repo:` permission's.
	pub fn actions(&self) -> Vec<PermissionAction> { self.parts().actions }

	/// Whether it allows `action` on `collection` in `source`.
	pub fn allows(
		&self,
		collection: &Nsid,
		source: CollectionSource,
		action: PermissionAction,
	) -> bool {
		let parts = self.parts();
		parts.source == source
			&& parts.collection == *collection
			&& parts.actions.contains(&action)
	}

	/// Whether everything each of `requested` allows, one of `held` allows.
	pub fn cover(held: &[Self], requested: &[Self]) -> bool {
		requested.iter().all(|permission| {
			let (collection, source) =
				(permission.collection(), permission.source());
			permission.actions().into_iter().all(|action| {
				held.iter()
					.any(|held| held.allows(&collection, source, action))
			})
		})
	}

	/// The permission read apart, which [`parse`](Self::parse) checked.
	fn parts(&self) -> PermissionParts {
		PermissionParts::read(self.as_str())
			.expect("a permission is checked as it is parsed")
	}
}

impl PermissionAction {
	/// Every action, in order.
	pub const ALL: [Self; 4] =
		[Self::Read, Self::Create, Self::Update, Self::Delete];

	/// One action as a permission spells it.
	///
	/// ## Errors
	/// Errors on a spelling no action has.
	pub fn parse(text: &str) -> Result<Self> {
		match text {
			"read" => Self::Read,
			"create" => Self::Create,
			"update" => Self::Update,
			"delete" => Self::Delete,
			text => bevybail!(
				"`{text}` is no action: `read`, `create`, `update` or `delete`"
			),
		}
		.xok()
	}

	/// `actions` as a person reads them, ie `read and update`.
	pub fn list(actions: &[Self]) -> String {
		let words = actions.iter().map(ToString::to_string).collect::<Vec<_>>();
		match words.split_last() {
			None => String::new(),
			Some((last, [])) => last.clone(),
			Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
		}
	}
}

impl core::fmt::Display for PermissionAction {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(match self {
			Self::Read => "read",
			Self::Create => "create",
			Self::Update => "update",
			Self::Delete => "delete",
		})
	}
}

/// A [`Permission`] read apart.
struct PermissionParts {
	source: CollectionSource,
	collection: Nsid,
	actions: Vec<PermissionAction>,
}

impl PermissionParts {
	/// Read `text` as atproto spells a permission, `resource:positional?params`,
	/// a repeated parameter an array.
	fn read(text: &str) -> Result<Self> {
		let refuse = |reason: &str| -> Result<Self> {
			bevybail!("the permission `{text}` {reason}")
		};
		let (head, query) = text.split_once('?').unwrap_or((text, ""));
		let (resource, positional) = match head.split_once(':') {
			Some((resource, positional)) => (resource, Some(positional)),
			None => (head, None),
		};
		let mut collection = positional.map(SmolStr::from);
		let mut actions = Vec::new();
		let mut space_collection = None;
		for param in query.split('&').filter(|param| !param.is_empty()) {
			let Some((key, value)) = param.split_once('=') else {
				return refuse(&format!(
					"has a parameter `{param}` with no value"
				));
			};
			match (resource, key) {
				(_, "action") => match PermissionAction::parse(value) {
					Ok(PermissionAction::Read) if resource == "repo" => {
						return refuse(
							"reads a public repo, which needs no permission",
						);
					}
					Ok(action) => actions.push(action),
					Err(err) => return refuse(&err.to_string()),
				},
				("repo", "collection") if collection.is_none() => {
					collection = Some(value.into());
				}
				("space", "collection") if space_collection.is_none() => {
					space_collection = Some(SmolStr::from(value));
				}
				("space", "authority") if value == "self" => {}
				(_, key) => {
					return refuse(&format!(
						"takes no `{key}={value}` a package may request"
					));
				}
			}
		}
		let (source, collection) = match resource {
			"repo" => (CollectionSource::Public, collection),
			"space" => {
				if collection.as_deref()
					!= Some(Permission::HOME_SPACE.as_str())
				{
					return refuse(&format!(
						"names a space a package may not request: the user's \
						 home is `space:{}`",
						Permission::HOME_SPACE
					));
				}
				(CollectionSource::Home, space_collection)
			}
			_ => {
				return refuse(
					"is no permission a package may request: `repo:` for the \
					 user's public repo or `space:org.beet.space.home` for \
					 their home",
				);
			}
		};
		let Some(collection) = collection.filter(|name| name != "*") else {
			return refuse("names no single collection");
		};
		let collection = Nsid::parse(&collection)?;
		if actions.is_empty() {
			actions = PermissionAction::ALL.to_vec();
		}
		if source == CollectionSource::Public {
			actions.push(PermissionAction::Read);
		}
		actions.sort();
		actions.dedup();
		Self {
			source,
			collection,
			actions,
		}
		.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn profile() -> Nsid { Nsid::parse("org.beet.profile").unwrap() }

	/// The canonical spelling reads back as built.
	#[crate::test]
	fn spells_a_permission_canonically() {
		let home = Permission::new(&profile(), CollectionSource::Home, &[
			PermissionAction::Update,
			PermissionAction::Read,
		])
		.unwrap();
		home.as_str().xpect_eq(
			"space:org.beet.space.home?collection=org.beet.profile&action=read&action=update",
		);
		Permission::parse(home.as_str())
			.unwrap()
			.xpect_eq(home.clone());
		home.actions()
			.xpect_eq(vec![PermissionAction::Read, PermissionAction::Update]);
		Permission::new(&profile(), CollectionSource::Public, &[
			PermissionAction::Read,
			PermissionAction::Update,
		])
		.unwrap()
		.as_str()
		.xpect_eq("repo:org.beet.profile?action=update");
		// reading a public repo needs none
		Permission::new(&profile(), CollectionSource::Public, &[
			PermissionAction::Read,
		])
		.unwrap_err()
		.to_string()
		.xpect_contains("no permission is needed");
		// no action named is every action
		Permission::parse("repo:org.beet.profile")
			.unwrap()
			.actions()
			.xpect_eq(PermissionAction::ALL.to_vec());
	}

	/// What a package may not request.
	#[crate::test]
	fn refuses_what_a_package_may_not_request() {
		for (text, reason) in [
			("rpc:app.bsky.feed.getTimeline", "is no permission"),
			("repo:*", "no single collection"),
			("space:org.beet.space.home", "no single collection"),
			(
				"space:com.example.forum?collection=org.beet.profile",
				"the user's home",
			),
			("repo:org.beet.profile?action=read", "needs no permission"),
			("repo:org.beet.profile?action=set", "is no action"),
			(
				"space:org.beet.space.home?collection=org.beet.profile&authority=*",
				"takes no",
			),
		] {
			Permission::parse(text)
				.unwrap_err()
				.to_string()
				.xpect_contains(reason);
		}
	}
}
