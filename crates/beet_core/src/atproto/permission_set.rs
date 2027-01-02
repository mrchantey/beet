//! [`PermissionSet`]: the bundles of atproto permissions the atmosphere
//! groups specification names, and a scope with each written out.
use crate::prelude::*;

/// A [permission set](https://atproto.com/guides/permission-sets) of the
/// atmosphere groups specification, asked for by a session and held by a
/// role in one word, [`scope`](Self::scope). Each is an upper bound: a
/// session signed in as a group reaches no further than the roles of the
/// member who approved it.
///
/// ```
/// # use beet_core::prelude::*;
/// PermissionSet::ManageMembers
/// 	.scope()
/// 	.xpect_eq("include:org.atgrp.authManageMembers");
/// PermissionSet::expand("atproto include:org.atgrp.authManageBasic")
/// 	.as_str()
/// 	.xpect_contains("space:org.atgrp.meta?skey=self&collection=org.atgrp.about");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PermissionSet {
	/// The group's profile and rules.
	ManageBasic,
	/// Its members, the roles they hold and its invitations.
	ManageMembers,
	/// Its labels, its moderation queue and removing a member.
	Moderate,
	/// Everything in its meta and members spaces.
	ManageAdmin,
	/// A person's own part in groups, and never a group's session.
	Participate,
}

impl PermissionSet {
	/// Every set.
	pub const ALL: [Self; 5] = [
		Self::ManageBasic,
		Self::ManageMembers,
		Self::Moderate,
		Self::ManageAdmin,
		Self::Participate,
	];

	/// The set's lexicon.
	pub const fn nsid(self) -> Nsid {
		match self {
			Self::ManageBasic => nsid!("org.atgrp.authManageBasic"),
			Self::ManageMembers => nsid!("org.atgrp.authManageMembers"),
			Self::Moderate => nsid!("org.atgrp.authModerate"),
			Self::ManageAdmin => nsid!("org.atgrp.authManageAdmin"),
			Self::Participate => nsid!("org.atgrp.authParticipate"),
		}
	}

	/// The scope asking for the set.
	pub const fn scope(self) -> &'static str {
		match self {
			Self::ManageBasic => "include:org.atgrp.authManageBasic",
			Self::ManageMembers => "include:org.atgrp.authManageMembers",
			Self::Moderate => "include:org.atgrp.authModerate",
			Self::ManageAdmin => "include:org.atgrp.authManageAdmin",
			Self::Participate => "include:org.atgrp.authParticipate",
		}
	}

	/// The set whose lexicon is `name`, `None` for one of anyone else's.
	pub fn named(name: &Nsid) -> Option<Self> {
		Self::ALL.into_iter().find(|set| set.nsid() == *name)
	}

	/// What a person is told the set is.
	pub const fn title(self) -> &'static str {
		match self {
			Self::ManageBasic => "Group profile",
			Self::ManageMembers => "Group members",
			Self::Moderate => "Group moderation",
			Self::ManageAdmin => "Group administration",
			Self::Participate => "Groups",
		}
	}

	/// What a person is told it lets whoever holds it do.
	pub const fn detail(self) -> &'static str {
		match self {
			Self::ManageBasic => "Edit the group's profile and rules.",
			Self::ManageMembers => {
				"Manage the group's members, their roles, and invites."
			}
			Self::Moderate => {
				"Label content, remove members, and review reports."
			}
			Self::ManageAdmin => {
				"Manage everything in the group's info and member list, \
				 including its roles and what each role can do."
			}
			Self::Participate => "View and interact with your groups.",
		}
	}

	/// Each permission the set holds, as a scope spells one.
	pub const fn permissions(self) -> &'static [&'static str] {
		match self {
			Self::ManageBasic => &[
				"space:org.atgrp.meta?skey=self&collection=org.atgrp.about&action=read&action=create&action=update&action=delete",
				"space:org.atgrp.members?skey=self&collection=org.atgrp.rule&action=read&action=create&action=update&action=delete",
			],
			Self::ManageMembers => &[
				"space:org.atgrp.members?skey=self&collection=org.atgrp.membership&action=read&action=create&action=update&action=delete",
				"space:org.atgrp.inbox?authority=*&skey=self&collection=org.atgrp.invite&action=read_self&action=create&action=update&action=delete",
				"rpc:org.atgrp.listJoinRequests?aud=*",
				"rpc:org.atgrp.denyJoinRequest?aud=*",
			],
			Self::Moderate => &[
				"space:org.atgrp.meta?skey=self&collection=com.atproto.label.record&action=read&action=create&action=update&action=delete",
				"space:org.atgrp.members?skey=self&collection=com.atproto.label.record&action=read&action=create&action=update&action=delete",
				"space:org.atgrp.members?skey=self&collection=org.atgrp.membership&action=read&action=delete",
				"rpc:org.atgrp.mod.querySubjects?aud=*",
				"rpc:org.atgrp.mod.querySubjectHistory?aud=*",
				"rpc:org.atgrp.mod.updateSubject?aud=*",
			],
			Self::ManageAdmin => &[
				"space:org.atgrp.meta?skey=self&collection=org.atgrp.about&collection=org.atgrp.config&collection=com.atproto.label.record&action=read&action=create&action=update&action=delete&manage=update",
				"space:org.atgrp.members?skey=self&collection=org.atgrp.rule&collection=org.atgrp.labeler&collection=org.atgrp.role&collection=org.atgrp.membership&collection=com.atproto.label.record&action=read&action=create&action=update&action=delete&manage=update",
				"space:org.atgrp.inbox?authority=*&skey=self&collection=org.atgrp.invite&action=read_self&action=create&action=update&action=delete",
				"rpc:org.atgrp.listJoinRequests?aud=*",
				"rpc:org.atgrp.denyJoinRequest?aud=*",
				"rpc:org.atgrp.mod.querySubjects?aud=*",
				"rpc:org.atgrp.mod.querySubjectHistory?aud=*",
				"rpc:org.atgrp.mod.updateSubject?aud=*",
			],
			Self::Participate => &[
				"space:org.atgrp.meta?authority=*&skey=self&action=read",
				"space:org.atgrp.members?authority=*&skey=self&collection=org.atgrp.confirmation&action=read&action=create&action=update&action=delete",
				"space:org.atgrp.inbox?skey=self&action=read&manage=create",
				"rpc:org.atgrp.requestJoin?aud=*",
				"rpc:org.atgrp.cancelJoinRequest?aud=*",
				"rpc:org.atgrp.leaveGroup?aud=*",
				"rpc:org.atgrp.mod.submitReport?aud=*",
				"rpc:org.atgrp.mod.submitAppeal?aud=*",
				"rpc:org.atgrp.mod.querySelfHistory?aud=*",
			],
		}
	}

	/// `scope`, permissions apart by spaces, with each set it includes
	/// written out, one it has no word for left as it is.
	pub fn expand(scope: &str) -> String {
		scope
			.split_whitespace()
			.flat_map(|permission| {
				match Self::ALL
					.into_iter()
					.find(|set| set.scope() == permission)
				{
					Some(set) => set.permissions().to_vec(),
					None => vec![permission],
				}
			})
			.collect::<Vec<_>>()
			.join(" ")
	}

	/// Whether `permissions` let whoever holds them, acting as the group
	/// `space` is of, read what the group keeps there. One that cannot be told is taken to, so what
	/// turns on nobody reading errs to saying somebody does.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let group = Did::parse("did:web:garden.example").unwrap();
	/// let space = SpaceRef::package(group, "todos").unwrap();
	/// // one naming no action holds every one
	/// PermissionSet::reads(&[GroupPolicy::RELEASE.into()], &space).xpect_true();
	/// PermissionSet::reads(&RoleRecord::member().permissions, &space).xpect_false();
	/// ```
	pub fn reads(permissions: &[SmolStr], space: &SpaceRef) -> bool {
		Self::expand(&permissions.join(" "))
			.split(' ')
			.filter_map(|permission| permission.strip_prefix("space"))
			.any(|permission| {
				let (head, params) =
					permission.split_once('?').unwrap_or((permission, ""));
				let values = |name: &str| {
					params
						.split('&')
						.filter_map(|param| param.split_once('='))
						.filter(|(param, _)| *param == name)
						.map(|(_, value)| value)
						.collect::<Vec<_>>()
				};
				let names = |name: &str, wanted: &[&str]| {
					let values = values(name);
					values.is_empty()
						|| values.iter().any(|value| {
							*value == "*" || wanted.contains(value)
						})
				};
				let of_type = match head.strip_prefix(':') {
					Some(named) => {
						["*", space.r#type.as_str()].contains(&named)
					}
					None => names("spaceType", &[space.r#type.as_str()]),
				};
				// an escaped one is not read here
				permission.contains('%')
					|| (of_type
						&& names("authority", &[
							"self",
							space.authority.as_str(),
						]) && names("skey", &[space.key.as_str()])
						// its own repo there is the group's
						&& names("action", &["read", "read_self"]))
			})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// A permission reads the spaces it names, by the actions it names.
	#[crate::test]
	fn reads_what_it_names() {
		let group = Did::parse("did:web:garden.example").unwrap();
		let space = SpaceRef::package(group, "todos").unwrap();
		let reads = |permission: &str| {
			PermissionSet::reads(&[permission.into()], &space)
		};
		for reading in [
			"space:*",
			"space:*?collection=*",
			"space:org.beet.space.package?action=update&action=read",
			"space:org.beet.space.package?action=create&action=read_self",
			"space?spaceType=org.beet.space.package",
			"space:org.beet.space.package?skey=todos&authority=self",
			"space:org.beet.space.package?authority=did:web:garden.example",
			"space:org%2Ebeet.space.package",
		] {
			reads(reading).xpect_true();
		}
		for other in [
			"repo:*",
			"space:org.beet.space.package?skey=notes",
			"space:org.beet.space.package?action=create&action=update",
			"space:org.beet.space.package?authority=did:web:other.example",
			"space:org.beet.space.home",
			PermissionSet::Moderate.scope(),
			PermissionSet::ManageAdmin.scope(),
		] {
			reads(other).xpect_false();
		}
	}

	/// A set's permission as a scope spells it, one string for each method
	/// of an `rpc` one.
	fn spell(permission: &Value) -> Vec<String> {
		let texts = |key: &str| {
			permission
				.get(key)
				.and_then(|value| value.as_list().ok())
				.into_iter()
				.flatten()
				.map(|value| value.as_str().unwrap().to_string())
				.collect::<Vec<_>>()
		};
		let text = |key: &str| {
			permission
				.get(key)
				.and_then(|value| value.as_str().ok())
				.unwrap_or_default()
				.to_string()
		};
		if text("resource") == "rpc" {
			return texts("lxm")
				.into_iter()
				.map(|method| format!("rpc:{method}?aud={}", text("aud")))
				.collect();
		}
		let mut params = Vec::new();
		if text("authority") != "self" {
			params.push(format!("authority={}", text("authority")));
		}
		params.push(format!("skey={}", text("skey")));
		for key in ["collection", "action", "manage"] {
			params.extend(
				texts(key).into_iter().map(|value| format!("{key}={value}")),
			);
		}
		vec![format!("space:{}?{}", text("spaceType"), params.join("&"))]
	}

	/// Each set holds what the specification's lexicon of it does.
	#[crate::test]
	fn holds_what_the_specification_has() {
		let fixture =
			Value::parse_json(include_str!("fixtures/atgrp_lexicons.json"))
				.unwrap();
		for set in PermissionSet::ALL {
			set.scope().xpect_eq(format!("include:{}", set.nsid()));
			let doc = fixture["lexicons"]
				.as_list()
				.unwrap()
				.iter()
				.find(|doc| doc["id"].as_str().unwrap() == set.nsid().as_str())
				.unwrap();
			let main = &doc["defs"]["main"];
			main["title"].as_str().unwrap().xpect_eq(set.title());
			main["detail"].as_str().unwrap().xpect_eq(set.detail());
			PermissionSet::named(&set.nsid()).unwrap().xpect_eq(set);
			main["permissions"]
				.as_list()
				.unwrap()
				.iter()
				.flat_map(spell)
				.collect::<Vec<_>>()
				.xpect_eq(
					set.permissions()
						.iter()
						.map(ToString::to_string)
						.collect::<Vec<_>>(),
				);
		}
	}
}
