//! [`ScopeGrants`]: what an OAuth sign in lets its app do.
use crate::prelude::*;
use beet_core::prelude::*;

/// The scopes one sign in was granted, read once and asked of each call.
///
/// An app asks for them by the protocol's own spelling, ie
/// `atproto repo:com.example.note?action=create blob:image/*`, and one this
/// host does not understand is refused as it is asked for, so an app never
/// believes it holds what it does not. A permission set it does
/// ([`PermissionSet`]) is each permission it holds. `transition:generic`, from before
/// these, is the public repo and every service, and never a space.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScopeGrants(Vec<ScopeGrant>);

/// A line of what an app asks, as whoever it is to act as reads it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScopeLine {
	/// What it may do, ie `read your email address`.
	pub words: String,
	/// Each call `words` stands for, exactly, empty where they are exact
	/// themselves.
	pub exact: Vec<String>,
}

/// One scope.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ScopeGrant {
	/// `transition:generic`.
	Generic,
	/// `transition:chat.bsky`.
	Chat,
	/// Writes to the public repo.
	Repo {
		collections: Vec<SmolStr>,
		actions: Vec<SmolStr>,
	},
	/// Uploads of a media type.
	Blob { accept: Vec<SmolStr> },
	/// Calls to a service as the account.
	Rpc { lxm: Vec<SmolStr>, aud: SmolStr },
	/// Reads, writes and management of spaces.
	Space {
		r#type: SmolStr,
		authority: SmolStr,
		key: SmolStr,
		collections: Vec<SmolStr>,
		actions: Vec<SmolStr>,
		manage: Vec<SmolStr>,
	},
	/// Reading or changing the account's own settings.
	Account { attr: SmolStr, manage: bool },
	/// Changing its handle, or its whole did document.
	Identity { attr: SmolStr },
}

/// What a call does to a space, as a scope names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpaceAct<'a> {
	/// Read the account's own repo in it.
	ReadSelf,
	/// Read every repo in it.
	Read,
	/// Write records of a collection: `create`, `update` or `delete`.
	Write(&'a str, &'a str),
	/// Change the space itself: `create`, `update` or `delete`.
	Manage(&'a str),
}

/// A scope's text, split.
pub(super) struct ScopeText {
	prefix: String,
	positional: Option<SmolStr>,
	params: Vec<(String, String)>,
}

impl ScopeText {
	pub fn parse(scope: &str) -> Result<Self> {
		let (head, query) = scope.split_once('?').unwrap_or((scope, ""));
		let (prefix, positional) = match head.split_once(':') {
			Some((prefix, rest)) => {
				// percent decoding is a form value's
				let decoded =
					serde_urlencoded::from_str::<Vec<(String, String)>>(
						&format!("value={}", rest.replace('+', "%2B")),
					)?;
				(
					prefix,
					decoded.into_iter().next().map(|(_, value)| value.into()),
				)
			}
			None => (head, None),
		};
		Self {
			prefix: prefix.into(),
			positional,
			params: serde_urlencoded::from_str(query)?,
		}
		.xok()
	}

	/// Every value of `name`, `positional` its short spelling.
	pub fn all(&self, name: &str, positional: bool) -> Vec<SmolStr> {
		self.positional
			.iter()
			.filter(|_| positional)
			.cloned()
			.chain(
				self.params
					.iter()
					.filter(|(key, _)| key == name)
					.map(|(_, value)| value.into()),
			)
			.collect()
	}

	/// The one value of `name`, or `default`.
	pub fn one(
		&self,
		name: &str,
		positional: bool,
		default: Option<&str>,
	) -> Result<SmolStr> {
		match (self.all(name, positional).as_slice(), default) {
			([value], _) => value.clone().xok(),
			([], Some(default)) => SmolStr::new(default).xok(),
			([], None) => {
				bevybail!("a `{}` scope names its `{name}`", self.prefix)
			}
			_ => bevybail!("a `{}` scope names one `{name}`", self.prefix),
		}
	}

	/// Every value of `name`, each one of `known`, or `default`.
	fn some_of(
		&self,
		name: &str,
		known: &[&str],
		default: &[&str],
	) -> Result<Vec<SmolStr>> {
		let values = self.all(name, false);
		if let Some(unknown) =
			values.iter().find(|value| !known.contains(&value.as_str()))
		{
			bevybail!(
				"a `{}` scope's `{name}` is never `{unknown}`",
				self.prefix
			);
		}
		match values.is_empty() {
			true => default.iter().copied().map(SmolStr::new).collect(),
			false => values,
		}
		.xok()
	}
}

impl ScopeGrants {
	/// What a write does, as a scope spells it.
	const WRITES: [&'static str; 3] = ["create", "update", "delete"];

	/// The grants `scope` spells for the account `did`, whom `self` means.
	///
	/// ## Errors
	/// Errors naming the first scope this host does not understand, and
	/// where `atproto`, which every sign in needs, is not among them.
	pub fn parse(scope: &str, did: &Did) -> Result<Self> {
		let mut atproto = false;
		let mut grants = Vec::new();
		for text in PermissionSet::expand(scope).split_whitespace() {
			match text {
				AtprotoOAuth::ATPROTO => atproto = true,
				"transition:generic" => grants.push(ScopeGrant::Generic),
				"transition:chat.bsky" => grants.push(ScopeGrant::Chat),
				"transition:email" => grants.push(ScopeGrant::Account {
					attr: "email".into(),
					manage: false,
				}),
				_ => grants.push(ScopeGrant::parse(text, did)?),
			}
		}
		if !atproto {
			bevybail!("a sign in needs the `atproto` scope");
		}
		Self(grants).xok()
	}

	/// What `permission`, or each one a set holds, grants acting as the
	/// account `did`, whom `self` means.
	///
	/// ## Errors
	/// Errors where this host does not understand it.
	pub fn permission(permission: &str, did: &Did) -> Result<Self> {
		PermissionSet::expand(permission)
			.split_whitespace()
			.map(|text| ScopeGrant::parse(text, did))
			.collect::<Result<Vec<_>>>()
			.map(Self)
	}

	/// What `permissions` add up to, one this host does not understand
	/// granting nothing.
	pub fn union<'a>(
		permissions: impl IntoIterator<Item = &'a SmolStr>,
		did: &Did,
	) -> Self {
		permissions
			.into_iter()
			.filter_map(|permission| Self::permission(permission, did).ok())
			.flat_map(|grants| grants.0)
			.collect::<Vec<_>>()
			.xmap(Self)
	}

	/// Reading every repo in `space`.
	pub fn reading(space: &SpaceRef) -> Self {
		Self(vec![ScopeGrant::Space {
			r#type: space.r#type.as_str().into(),
			authority: space.authority.as_str().into(),
			key: space.key.as_str().into(),
			collections: Vec::new(),
			actions: vec!["read".into()],
			manage: Vec::new(),
		}])
	}

	/// These and `others`.
	pub fn and(mut self, others: Self) -> Self {
		self.0.extend(others.0);
		self
	}

	/// What of these reaches `space`, and nothing else.
	pub fn within(&self, space: &SpaceRef) -> Self {
		let [named_type, named_authority, named_key] = [
			space.r#type.as_str(),
			space.authority.as_str(),
			space.key.as_str(),
		];
		self.0
			.iter()
			.filter_map(|grant| match grant {
				ScopeGrant::Space {
					r#type,
					authority,
					key,
					collections,
					actions,
					manage,
				} if Self::named(r#type, named_type)
					&& Self::named(authority, named_authority)
					&& Self::named(key, named_key) =>
				{
					Some(ScopeGrant::Space {
						r#type: named_type.into(),
						authority: named_authority.into(),
						key: named_key.into(),
						collections: collections.clone(),
						actions: actions.clone(),
						manage: manage.clone(),
					})
				}
				_ => None,
			})
			.collect::<Vec<_>>()
			.xmap(Self)
	}

	/// Whether these let their holder do everything `other` would, so whoever
	/// holds them may give it: each thing it names is named by one of these,
	/// `*` by a `*` alone.
	pub fn covers(&self, other: &Self) -> bool {
		other.0.iter().all(|asked| self.covers_grant(asked))
	}

	fn covers_grant(&self, asked: &ScopeGrant) -> bool {
		let any =
			|covers: &dyn Fn(&ScopeGrant) -> bool| self.0.iter().any(covers);
		match asked {
			ScopeGrant::Generic | ScopeGrant::Chat => {
				any(&|grant| grant == asked)
			}
			ScopeGrant::Repo {
				collections,
				actions,
			} => collections.iter().all(|collection| {
				actions.iter().all(|action| self.writes(action, collection))
			}),
			ScopeGrant::Blob { accept } => {
				accept.iter().all(|media| self.accepts(media))
			}
			ScopeGrant::Rpc { lxm, aud } => {
				lxm.iter().all(|lxm| match lxm == "*" {
					// `transition:generic` leaves some methods out
					true => any(&|grant| {
						matches!(
							grant,
							ScopeGrant::Rpc { lxm: granted, aud: to }
								if Self::has(granted, "*")
									&& Self::named(to, aud)
						)
					}),
					false => self.rpc(lxm, aud),
				})
			}
			ScopeGrant::Space {
				r#type,
				authority,
				key,
				collections,
				actions,
				manage,
			} => {
				let space = |act: &SpaceAct| {
					self.reaches([r#type, authority, key], act)
				};
				actions.iter().all(|action| match action.as_str() {
					"read" => space(&SpaceAct::Read),
					"read_self" => space(&SpaceAct::ReadSelf),
					action => collections.iter().all(|collection| {
						space(&SpaceAct::Write(action, collection))
					}),
				}) && manage.iter().all(|act| space(&SpaceAct::Manage(act)))
			}
			ScopeGrant::Account { attr, manage } => self.account(attr, *manage),
			ScopeGrant::Identity { attr } => self.identity(attr),
		}
	}

	/// `scope` without what asks nothing these reach as the account `did`: a
	/// scope they reach a part of stays whole, each call bound by both.
	///
	/// ## Errors
	/// Errors as [`parse`](Self::parse) does.
	pub(super) fn reached(&self, scope: &str, did: &Did) -> Result<String> {
		let mut reached = Vec::new();
		for text in PermissionSet::expand(scope).split_whitespace() {
			if text == AtprotoOAuth::ATPROTO
				|| Self::permission_of_app(text, did)?
					.iter()
					.any(|asked| self.0.iter().any(|held| held.meets(asked)))
			{
				reached.push(text.to_string());
			}
		}
		reached.join(" ").xok()
	}

	/// The grants of one scope `text` an app asks by.
	fn permission_of_app(text: &str, did: &Did) -> Result<Vec<ScopeGrant>> {
		Self::parse(&format!("{} {text}", AtprotoOAuth::ATPROTO), did)
			.map(|grants| grants.0)
	}

	/// Whether everything `scope` names is beneath `group`, ie
	/// `com.example.calendar.`.
	pub(super) fn is_within(scope: &str, group: &str, did: &Did) -> bool {
		let all = |names: &[SmolStr]| {
			names.iter().all(|name| name.starts_with(group))
		};
		match ScopeGrant::parse(scope, did) {
			Ok(ScopeGrant::Repo { collections, .. }) => all(&collections),
			Ok(ScopeGrant::Rpc { lxm, .. }) => all(&lxm),
			Ok(ScopeGrant::Space { r#type, .. }) => all(&[r#type]),
			_ => false,
		}
	}

	/// What these let the app served at `app` ([`AppRequest::address`]) do as
	/// `account`, a line each as whoever acts as it reads them.
	///
	/// Calls about the records `app` itself keeps ([`RecordsClient::KEPT`])
	/// are one line in plain words. Every other is exact, those about a
	/// records service elsewhere with them, so no app makes itself sound
	/// harmless.
	pub fn lines(&self, account: &Did, app: &Url) -> Vec<ScopeLine> {
		let own = RecordsClient::service(app.authority().unwrap_or_default());
		let mut lines = Vec::new();
		let mut kept = None;
		for grant in &self.0 {
			let words = grant.words(account);
			let Some(methods) = grant.kept_methods(&own) else {
				lines.push(ScopeLine {
					words,
					exact: Vec::new(),
				});
				continue;
			};
			let (idx, changes) = kept.get_or_insert_with(|| {
				lines.push(ScopeLine::default());
				(lines.len() - 1, false)
			});
			*changes |= methods.iter().any(|method| {
				*method != RecordsClient::GET_RECORD.as_str()
					&& *method != RecordsClient::LIST_RECORDS.as_str()
			});
			let line = &mut lines[*idx];
			line.exact.push(words);
			line.words = format!(
				"{} what it keeps for you at {}",
				match *changes {
					true => "read and change",
					false => "read",
				},
				app.host().unwrap_or_default()
			);
		}
		lines
	}

	/// Whether the public repo takes `action`, one of `create`, `update` and
	/// `delete`, on a record of `collection`.
	pub fn repo(&self, action: &str, collection: &Nsid) -> bool {
		self.writes(action, collection.as_str())
	}

	fn writes(&self, action: &str, collection: &str) -> bool {
		self.0.iter().any(|grant| match grant {
			ScopeGrant::Generic => true,
			ScopeGrant::Repo {
				collections,
				actions,
			} => {
				Self::has(actions, action)
					&& Self::names(collections, collection)
			}
			_ => false,
		})
	}

	/// Whether a file of `media` may be uploaded.
	pub fn blob(&self, media: &MediaType) -> bool {
		self.accepts(&media.to_string())
	}

	fn accepts(&self, media: &str) -> bool {
		let media = media.to_ascii_lowercase();
		let kind = media.split('/').next().unwrap_or_default();
		self.0.iter().any(|grant| match grant {
			ScopeGrant::Generic => true,
			ScopeGrant::Blob { accept } => accept.iter().any(|accept| {
				accept == "*/*"
					|| accept.eq_ignore_ascii_case(&media)
					|| accept
						.strip_suffix("/*")
						.is_some_and(|accept| accept.eq_ignore_ascii_case(kind))
			}),
			_ => false,
		})
	}

	/// The methods of private messages.
	pub const CHAT: &'static str = "chat.bsky.";
	/// The methods no broad grant reaches, each naming the account itself or
	/// its spaces.
	const PERSONAL: [&'static str; 6] = [
		"com.atproto.admin.",
		"com.atproto.identity.",
		"com.atproto.memberspace.",
		"com.atproto.server.",
		"com.atproto.simplespace.",
		"com.atproto.space.",
	];

	/// Whether `lxm` may be called at the service `aud` as the account.
	pub fn rpc(&self, lxm: &str, aud: &str) -> bool {
		self.0.iter().any(|grant| match grant {
			ScopeGrant::Generic => {
				!lxm.starts_with(Self::CHAT)
					&& !Self::PERSONAL
						.iter()
						.any(|namespace| lxm.starts_with(namespace))
			}
			ScopeGrant::Chat => lxm.starts_with(Self::CHAT),
			ScopeGrant::Rpc {
				lxm: granted,
				aud: to,
			} => Self::names(granted, lxm) && (to == "*" || to == aud),
			_ => false,
		})
	}

	/// Whether any record may be written, in the public repo or a space.
	pub fn has_write(&self) -> bool {
		self.0.iter().any(|grant| match grant {
			ScopeGrant::Generic | ScopeGrant::Repo { .. } => true,
			ScopeGrant::Space {
				collections,
				actions,
				..
			} => {
				!collections.is_empty()
					&& actions
						.iter()
						.any(|action| Self::WRITES.contains(&action.as_str()))
			}
			_ => false,
		})
	}

	/// Whether any space may be reached at all.
	pub fn has_space(&self) -> bool {
		self.0
			.iter()
			.any(|grant| matches!(grant, ScopeGrant::Space { .. }))
	}

	/// Whether `act` may be done to `space`.
	pub fn space(&self, space: &SpaceRef, act: &SpaceAct) -> bool {
		self.reaches(
			[
				space.r#type.as_str(),
				space.authority.as_str(),
				space.key.as_str(),
			],
			act,
		)
	}

	/// Whether `act` may be done to a space of this type, authority and key.
	fn reaches(&self, space: [&str; 3], act: &SpaceAct) -> bool {
		let [of_type, of_authority, of_key] = space;
		self.0.iter().any(|grant| {
			let ScopeGrant::Space {
				r#type,
				authority,
				key,
				collections,
				actions,
				manage,
			} = grant
			else {
				return false;
			};
			Self::named(r#type, of_type)
				&& Self::named(authority, of_authority)
				&& Self::named(key, of_key)
				&& match act {
					SpaceAct::Read => Self::has(actions, "read"),
					SpaceAct::ReadSelf => {
						Self::has(actions, "read")
							|| Self::has(actions, "read_self")
					}
					SpaceAct::Write(action, collection) => {
						Self::has(actions, action)
							&& Self::names(collections, collection)
					}
					SpaceAct::Manage(act) => Self::has(manage, act),
				}
		})
	}

	/// Whether every space of `type` and `authority` may be listed, `None`
	/// being all of them.
	pub fn lists_spaces(
		&self,
		r#type: Option<&str>,
		authority: Option<&Did>,
	) -> bool {
		self.0.iter().any(|grant| {
			let ScopeGrant::Space {
				r#type: types,
				authority: authorities,
				key,
				actions,
				..
			} = grant
			else {
				return false;
			};
			let named = |granted: &SmolStr, asked: Option<&str>| {
				granted == "*" || Some(granted.as_str()) == asked
			};
			named(types, r#type)
				&& named(authorities, authority.map(Did::as_str))
				&& key == "*"
				&& (Self::has(actions, "read")
					|| Self::has(actions, "read_self"))
		})
	}

	/// Whether the account's `attr` may be read, or changed where `manage`.
	pub fn account(&self, attr: &str, manage: bool) -> bool {
		self.0.iter().any(|grant| {
			matches!(
				grant,
				ScopeGrant::Account { attr: granted, manage: may }
					if granted == attr && (*may || !manage)
			)
		})
	}

	/// Whether the address the account is written to at may be read.
	pub fn email(&self) -> bool {
		self.0.iter().any(
			|grant| matches!(grant, ScopeGrant::Account { attr, .. } if attr == "email"),
		)
	}

	/// Whether the did's `attr` may be changed, `*` the whole document.
	pub fn identity(&self, attr: &str) -> bool {
		self.0.iter().any(|grant| {
			matches!(
				grant,
				ScopeGrant::Identity { attr: granted }
					if granted == "*" || granted == attr
			)
		})
	}

	fn has(granted: &[SmolStr], value: &str) -> bool {
		granted.iter().any(|granted| granted == value)
	}

	fn named(granted: &str, value: &str) -> bool {
		granted == "*" || granted == value
	}

	fn names(granted: &[SmolStr], value: &str) -> bool {
		granted.iter().any(|granted| Self::named(granted, value))
	}
}

impl ScopeGrant {
	/// Whether there is anything both this and `other` let their holder do.
	fn meets(&self, other: &Self) -> bool {
		let named = |left: &str, right: &str| {
			left == "*" || right == "*" || left == right
		};
		let any = |left: &[SmolStr], right: &[SmolStr]| {
			left.iter()
				.any(|left| right.iter().any(|right| named(left, right)))
		};
		let media = |left: &str, right: &str| {
			let kind = |media: &str| {
				media.split('/').next().unwrap_or_default().to_lowercase()
			};
			left == "*/*"
				|| right == "*/*"
				|| (kind(left) == kind(right)
					&& (left.ends_with("/*")
						|| right.ends_with("/*")
						|| left.eq_ignore_ascii_case(right)))
		};
		match (self, other) {
			// every public write, file and most services
			(Self::Generic, other) | (other, Self::Generic) => matches!(
				other,
				Self::Generic
					| Self::Repo { .. }
					| Self::Blob { .. }
					| Self::Rpc { .. }
			),
			(Self::Chat, Self::Chat) => true,
			(Self::Chat, Self::Rpc { lxm, .. })
			| (Self::Rpc { lxm, .. }, Self::Chat) => lxm
				.iter()
				.any(|lxm| lxm == "*" || lxm.starts_with(ScopeGrants::CHAT)),
			(
				Self::Repo {
					collections,
					actions,
				},
				Self::Repo {
					collections: other_collections,
					actions: other_actions,
				},
			) => {
				any(collections, other_collections)
					&& any(actions, other_actions)
			}
			(Self::Blob { accept }, Self::Blob { accept: other }) => accept
				.iter()
				.any(|left| other.iter().any(|right| media(left, right))),
			(
				Self::Rpc { lxm, aud },
				Self::Rpc {
					lxm: other_lxm,
					aud: other_aud,
				},
			) => any(lxm, other_lxm) && named(aud, other_aud),
			(
				Self::Space {
					r#type,
					authority,
					key,
					collections,
					actions,
					manage,
				},
				Self::Space {
					r#type: other_type,
					authority: other_authority,
					key: other_key,
					collections: other_collections,
					actions: other_actions,
					manage: other_manage,
				},
			) => {
				let is_read = |action: &SmolStr| action.starts_with("read");
				let writes = |actions: &[SmolStr]| {
					actions
						.iter()
						.filter(|action| !is_read(action))
						.cloned()
						.collect::<Vec<_>>()
				};
				named(r#type, other_type)
					&& named(authority, other_authority)
					&& named(key, other_key)
					&& (any(manage, other_manage)
						// one reading only its own repo reads some of all
						|| (actions.iter().any(is_read)
							&& other_actions.iter().any(is_read))
						|| (any(collections, other_collections)
							&& any(&writes(actions), &writes(other_actions))))
			}
			(
				Self::Account { attr, .. },
				Self::Account {
					attr: other_attr, ..
				},
			) => attr == other_attr,
			(Self::Identity { attr }, Self::Identity { attr: other_attr }) => {
				named(attr, other_attr)
			}
			_ => false,
		}
	}

	/// The methods this calls, where each is about the records `service`
	/// keeps ([`RecordsClient::KEPT`]) and it calls that service alone.
	fn kept_methods(&self, service: &str) -> Option<&[SmolStr]> {
		match self {
			Self::Rpc { lxm, aud }
				if aud == service
					&& !lxm.is_empty()
					&& lxm.iter().all(|method| {
						RecordsClient::KEPT
							.iter()
							.any(|kept| kept.as_str() == method)
					}) =>
			{
				Some(lxm)
			}
			_ => None,
		}
	}

	/// What it lets an app do as `account`, exactly, as whoever acts as it
	/// reads it.
	fn words(&self, account: &Did) -> String {
		let list = |names: &[SmolStr], any: &str| match names
			.iter()
			.any(|name| name == "*")
		{
			true => any.to_string(),
			false => names.join(", "),
		};
		let verbs = |actions: &[SmolStr]| {
			let mut words = actions
				.iter()
				.map(|action| match action.as_str() {
					"read_self" | "read" => "read",
					"update" => "change",
					"delete" => "remove",
					other => other,
				})
				.collect::<Vec<_>>();
			words.dedup();
			match words.pop() {
				Some(last) if words.is_empty() => last.to_string(),
				Some(last) => format!("{} and {last}", words.join(", ")),
				None => String::new(),
			}
		};
		match self {
			Self::Generic => "create, change and remove anything in your \
				public records, upload files, and use other services as you"
				.into(),
			Self::Chat => "read and send your Bluesky messages".into(),
			Self::Repo {
				collections,
				actions,
			} => format!(
				"{} public records of {}",
				verbs(actions),
				list(collections, "any kind")
			),
			Self::Blob { accept } => {
				format!("upload files of {}", match accept
					.iter()
					.any(|accept| accept == "*/*")
				{
					true => "any kind".to_string(),
					false => accept.join(", "),
				})
			}
			Self::Rpc { lxm, aud } => format!(
				"call {} of {} as you",
				list(lxm, "anything"),
				match aud.as_str() {
					"*" => "any service",
					aud => aud,
				}
			),
			Self::Space {
				r#type,
				authority,
				actions,
				collections,
				manage,
				..
			} => {
				let spaces = match r#type.as_str() {
					"*" => "private spaces".to_string(),
					kind => format!("{kind} private spaces"),
				};
				let mut words = format!(
					"{} what is in {}",
					verbs(actions),
					match authority.as_str() {
						"*" => format!(
							"the {spaces} of anyone who shares \
							 one with you"
						),
						authority if authority == account.as_str() => {
							format!("your own {spaces}")
						}
						authority => format!("the {spaces} of {authority}"),
					}
				);
				if !collections.is_empty() {
					words.push_str(&format!(
						", writing {}",
						list(collections, "records of any kind")
					));
				}
				if !manage.is_empty() {
					words.push_str(&format!(
						", and {} the spaces themselves",
						verbs(manage)
					));
				}
				words
			}
			Self::Account { attr, manage } => match (attr.as_str(), manage) {
				("email", false) => "read your email address",
				("email", true) => "read and change your email address",
				("repo", false) => "take a copy of your public records",
				("repo", true) => "replace all your public records",
				(_, false) => "read whether your account is open",
				(_, true) => "close your account, and open it again",
			}
			.into(),
			Self::Identity { attr } => match attr.as_str() {
				"handle" => "change your handle",
				_ => {
					"change who you are: your handle, your keys and where \
					your account is, once a code sent to you is given"
				}
			}
			.into(),
		}
	}

	fn parse(scope: &str, did: &Did) -> Result<Self> {
		let text = ScopeText::parse(scope)?;
		let writes = ScopeGrants::WRITES;
		let nsids = |values: Vec<SmolStr>| -> Result<Vec<SmolStr>> {
			for value in values.iter().filter(|value| *value != "*") {
				Nsid::parse(value)?;
			}
			values.xok()
		};
		match text.prefix.as_str() {
			"repo" => Self::Repo {
				collections: match text.all("collection", true) {
					collections if collections.is_empty() => {
						bevybail!("a `repo` scope names its `collection`")
					}
					collections => nsids(collections)?,
				},
				actions: text.some_of("action", &writes, &writes)?,
			},
			"blob" => Self::Blob {
				accept: match text.all("accept", true) {
					accept if accept.is_empty() => {
						bevybail!("a `blob` scope names what it accepts")
					}
					accept => accept,
				},
			},
			"rpc" => {
				let lxm = nsids(text.all("lxm", true))?;
				let aud = text.one("aud", false, None)?;
				if lxm.is_empty() || (aud == "*" && ScopeGrants::has(&lxm, "*"))
				{
					bevybail!(
						"an `rpc` scope names a method, or a service, or both"
					);
				}
				Self::Rpc { lxm, aud }
			}
			"space" => Self::Space {
				r#type: nsids(vec![text.one("spaceType", true, None)?])?
					.remove(0),
				authority: match text.one("authority", false, Some("self"))? {
					own if own == "self" => did.as_str().into(),
					authority => authority,
				},
				key: text.one("skey", false, Some("*"))?,
				collections: nsids(text.all("collection", false))?,
				actions: text.some_of(
					"action",
					&["read_self", "read", "create", "update", "delete"],
					&["read", "create", "update", "delete"],
				)?,
				manage: text.some_of("manage", &writes, &[])?,
			},
			"account" => Self::Account {
				attr: match text.one("attr", true, None)?.as_str() {
					attr @ ("email" | "repo" | "status") => attr.into(),
					other => bevybail!("an account has no `{other}`"),
				},
				manage: ScopeGrants::has(
					&text.some_of("action", &["read", "manage"], &["read"])?,
					"manage",
				),
			},
			"identity" => Self::Identity {
				attr: match text.one("attr", true, None)?.as_str() {
					attr @ ("handle" | "*") => attr.into(),
					other => bevybail!("an identity has no `{other}`"),
				},
			},
			_ => bevybail!("this host knows no `{scope}` scope"),
		}
		.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn did() -> Did { Did::parse("did:web:ada.example").unwrap() }

	fn grants(scope: &str) -> ScopeGrants {
		ScopeGrants::parse(&format!("atproto {scope}"), &did()).unwrap()
	}

	fn space(authority: &str) -> SpaceRef {
		SpaceRef::keyed(
			Did::parse(authority).unwrap(),
			nsid!("com.example.space"),
			"notes",
		)
		.unwrap()
	}

	/// Of what an app asks, a member is asked only for what their roles
	/// reach any of.
	#[beet_core::test]
	fn keeps_what_is_reached() {
		let held = ScopeGrants::union(
			&[
				"repo:com.example.note?action=create".into(),
				"space:com.example.space?collection=com.example.note&action=read&action=create"
					.into(),
				"blob:image/png".into(),
			],
			&did(),
		);
		for (asked, is_reached) in [
			("repo:com.example.note", true),
			("repo:*", true),
			("repo:com.example.note?action=delete", false),
			("repo:com.example.post", false),
			("blob:image/*", true),
			("blob:video/*", false),
			("transition:generic", true),
			("space:com.example.space?action=read_self", true),
			("space:com.example.space?collection=*&action=delete", false),
			(
				"space:com.example.space?collection=*&action=delete&manage=update",
				false,
			),
			("space:com.example.other", false),
			("identity:handle", false),
			("rpc:com.example.search?aud=*", false),
		] {
			held.reached(&format!("atproto {asked}"), &did())
				.unwrap()
				.xpect_eq(match is_reached {
					true => format!("atproto {asked}"),
					false => "atproto".into(),
				});
		}
	}

	#[beet_core::test]
	fn the_public_repo() {
		let note = nsid!("com.example.note");
		let grants = grants(
			"repo:com.example.note?action=create&action=update blob:image/*",
		);
		grants.repo("create", &note).xpect_true();
		grants.repo("delete", &note).xpect_false();
		grants
			.repo("create", &nsid!("com.example.todo"))
			.xpect_false();
		grants.blob(&MediaType::Png).xpect_true();
		grants.blob(&MediaType::Json).xpect_false();
		grants
			.space(&space("did:web:ada.example"), &SpaceAct::ReadSelf)
			.xpect_false();
	}

	#[beet_core::test]
	fn a_space() {
		let own = space("did:web:ada.example");
		let grants = grants(
			"space:com.example.space?collection=com.example.note&manage=create",
		);
		for (act, allowed) in [
			(SpaceAct::Read, true),
			(SpaceAct::ReadSelf, true),
			(SpaceAct::Write("delete", "com.example.note".into()), true),
			(SpaceAct::Write("create", "com.example.todo".into()), false),
			(SpaceAct::Manage("create"), true),
			(SpaceAct::Manage("delete"), false),
		] {
			grants.space(&own, &act).xpect_eq(allowed);
		}
		// `self` is the account alone
		grants
			.space(&space("did:web:bob.example"), &SpaceAct::Read)
			.xpect_false();
	}

	/// A set is each permission it holds, and one this host has no word for
	/// is refused.
	#[beet_core::test]
	fn a_permission_set() {
		let members =
			SpaceRef::members(Did::parse("did:web:club.example").unwrap());
		let confirm = SpaceAct::Write("create", "org.atgrp.confirmation");
		let grants = grants(PermissionSet::Participate.scope());
		grants.space(&members, &confirm).xpect_true();
		grants
			.space(&members, &SpaceAct::Manage("update"))
			.xpect_false();
		grants
			.rpc("org.atgrp.leaveGroup", "did:web:club.example#atgrp")
			.xpect_true();
		ScopeGrants::parse("atproto include:com.example.authAll", &did())
			.unwrap_err()
			.to_string()
			.xpect_contains("com.example.authAll");
	}

	/// Everything one permission names must be named by those held, a `*` by
	/// a `*` alone.
	#[beet_core::test]
	fn covers_another() {
		let covers = |held: &str, asked: &str| {
			let held = held.split(' ').map(SmolStr::new).collect::<Vec<_>>();
			ScopeGrants::union(&held, &did())
				.covers(&ScopeGrants::permission(asked, &did()).unwrap())
		};
		for (held, asked, covered) in [
			("repo:*", "repo:com.example.note", true),
			("repo:com.example.note", "repo:*", false),
			(
				"repo:com.example.note?action=create",
				"repo:com.example.note",
				false,
			),
			// two may cover what neither does
			(
				"repo:com.example.note?action=create \
				 repo:com.example.note?action=update&action=delete",
				"repo:com.example.note",
				true,
			),
			("blob:image/*", "blob:image/png", true),
			("blob:image/*", "blob:*/*", false),
			(
				"rpc:*?aud=did:web:a.example",
				"rpc:com.example.go?aud=*",
				false,
			),
			("rpc:com.example.go?aud=*", "rpc:com.example.go?aud=x", true),
			("space:*?manage=update", "space:*?manage=delete", false),
			// one naming no collection writes none
			(
				"space:*?action=read",
				"space:com.example.a?action=read",
				true,
			),
			("space:*", "space:*?collection=com.example.note", false),
			("space:*?collection=*", "space:*?authority=*", false),
			("space:*?collection=*", "space:*?action=read_self", true),
			("identity:handle", "identity:*", false),
			("account:repo?action=manage", "account:repo", true),
			(
				PermissionSet::ManageAdmin.scope(),
				PermissionSet::ManageMembers.scope(),
				true,
			),
			(
				PermissionSet::ManageMembers.scope(),
				PermissionSet::ManageAdmin.scope(),
				false,
			),
			// a permission this host has no word for grants nothing
			("telepathy:*", "repo:com.example.note", false),
		] {
			covers(held, asked)
				.xmap(|found| (held, asked, found))
				.xpect_eq((held, asked, covered));
		}
	}

	/// A permission granted in one space reaches no other.
	#[beet_core::test]
	fn within_a_space() {
		let own = space("did:web:ada.example");
		let granted = ScopeGrants::permission(
			"space:*?collection=*&manage=update repo:*",
			&did(),
		)
		.unwrap()
		.within(&own);
		let write = SpaceAct::Write("create", "com.example.note");
		granted.space(&own, &write).xpect_true();
		granted
			.space(&SpaceRef::members(did()), &write)
			.xpect_false();
		granted
			.repo("create", &nsid!("com.example.note"))
			.xpect_false();
	}

	/// What came before these scopes reaches no space.
	#[beet_core::test]
	fn transitional() {
		let grants = grants("transition:generic");
		grants
			.repo("delete", &nsid!("com.example.note"))
			.xpect_true();
		grants
			.rpc("app.bsky.feed.getTimeline", "did:web:view.example#view")
			.xpect_true();
		grants
			.rpc("chat.bsky.convo.listConvos", "did:web:chat.example#chat")
			.xpect_false();
		// a token in the account's name at another host is that account there
		for method in [
			"com.atproto.server.createAccount",
			"com.atproto.space.notifyRepoUpdate",
			"com.atproto.identity.signPlcOperation",
		] {
			grants.rpc(method, "did:web:other.example").xpect_false();
		}
		grants
			.rpc("com.atproto.moderation.createReport", "did:web:mod.example")
			.xpect_true();
		grants
			.space(&space("did:web:ada.example"), &SpaceAct::ReadSelf)
			.xpect_false();
	}

	/// The scope a beet login asks for is one a beet host grants whole.
	#[beet_core::test]
	fn beets_own() {
		let grants = ScopeGrants::parse(AtprotoOAuth::SCOPE, &did()).unwrap();
		grants
			.rpc("org.beet.records.getRecord", "did:web:x.example#records")
			.xpect_true();
	}

	/// The records an app keeps at its own address are a line in plain words,
	/// and nothing else is said any softer than it is.
	#[beet_core::test]
	fn says_what_it_keeps() {
		let lines = |address: &str, calls: &[(&str, &str)]| {
			let scope = calls
				.iter()
				.map(|(lxm, aud)| {
					let aud = aud.replace('%', "%25").replace('#', "%23");
					format!(" rpc?lxm={lxm}&aud={aud}")
				})
				.collect::<String>();
			ScopeGrants::parse(&format!("atproto{scope}"), &did())
				.unwrap()
				.lines(
					&did(),
					&Url::parse(format!("https://{address}")).unwrap(),
				)
		};
		let own = "did:web:127.0.0.1%3A8340#beet_records";
		let get = ("org.beet.records.getRecord", own);
		let change = ("org.beet.records.changeRecord", own);

		lines("127.0.0.1:8340", &[
			get,
			("com.example.search", "did:web:todos.example#search"),
			change,
		])
		.xpect_eq(vec![
			ScopeLine {
				words: "read and change what it keeps for you at 127.0.0.1"
					.into(),
				exact: vec![
					format!("call org.beet.records.getRecord of {own} as you"),
					format!(
						"call org.beet.records.changeRecord of {own} as you"
					),
				],
			},
			ScopeLine {
				words: "call com.example.search of \
					did:web:todos.example#search as you"
					.into(),
				exact: Vec::new(),
			},
		]);
		lines("127.0.0.1:8340", &[get])
			.remove(0)
			.words
			.xpect_eq("read what it keeps for you at 127.0.0.1");
		// another's records, any service's, another service of its own, a
		// package's files and a method beside the records' are each exact
		for (address, call) in [
			("elsewhere.example", get),
			("127.0.0.1:9000", get),
			("app.example", ("org.beet.records.getRecord", "*")),
			(
				"app.example",
				("org.beet.records.getRecord", "did:web:app.example#other"),
			),
			(
				"app.example",
				(
					"org.beet.records.commitFile",
					"did:web:app.example#beet_records",
				),
			),
			("app.example", ("*", "did:web:app.example#beet_records")),
			(
				"app.example",
				(
					"org.beet.records.getRecord&lxm=com.example.search",
					"did:web:app.example#beet_records",
				),
			),
		] {
			let mut lines = lines(address, &[call]);
			lines.len().xpect_eq(1);
			let line = lines.remove(0);
			line.exact.is_empty().xpect_true();
			line.words.xpect_starts_with("call ");
		}
	}

	/// Who acts as an account is told of its spaces as theirs, and never by
	/// its did.
	#[beet_core::test]
	fn says_whose_spaces() {
		let words = |scope: &str| {
			ScopeGrants::parse(&format!("atproto {scope}"), &did())
				.unwrap()
				.lines(&did(), &Url::parse("https://app.example").unwrap())
				.into_iter()
				.map(|line| line.words)
				.collect::<Vec<_>>()
				.join("; ")
		};
		words("space:com.example.team?skey=self&action=read").xpect_eq(
			"read what is in your own com.example.team private spaces",
		);
		words("space:com.example.team?authority=*&action=read").xpect_eq(
			"read what is in the com.example.team private spaces of anyone \
			 who shares one with you",
		);
		words(
			"space:com.example.team?authority=did:web:bob.example&action=read",
		)
		.xpect_eq(
			"read what is in the com.example.team private spaces of \
				 did:web:bob.example",
		);
	}

	#[beet_core::test]
	fn refuses_what_it_does_not_know() {
		for (scope, reason) in [
			("repo:*", "needs the `atproto` scope"),
			("atproto repo", "names its `collection`"),
			("atproto repo:*?action=read", "never `read`"),
			("atproto rpc:*?aud=*", "names a method"),
			("atproto telepathy:*", "knows no `telepathy:*`"),
		] {
			ScopeGrants::parse(scope, &did())
				.unwrap_err()
				.to_string()
				.xpect_contains(reason);
		}
	}
}
