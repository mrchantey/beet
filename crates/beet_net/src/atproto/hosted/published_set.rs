//! [`PublishedSet`]: the permissions an app asks for by one name.
use super::pds_host::*;
use super::scope_grants::ScopeText;
use crate::prelude::*;
use beet_core::prelude::*;

/// Permissions published under one name for the apps of one lexicon family
/// to ask for, `include:com.example.calendar.auth`, read as a sign in is
/// asked for and written out in full, so what a person let in is never
/// changed by its publisher later.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PublishedSet {
	/// Its name, which its publisher's domain vouches for.
	pub name: SmolStr,
	/// What its publisher calls it.
	pub title: Option<SmolStr>,
	/// What its publisher says it lets an app do.
	pub detail: Option<SmolStr>,
	/// What it does let one do.
	pub scopes: Vec<String>,
}

/// One the atmosphere groups specification fixes, so read from nowhere.
impl From<PermissionSet> for PublishedSet {
	fn from(set: PermissionSet) -> Self {
		Self {
			name: set.nsid().as_str().into(),
			title: Some(set.title().into()),
			detail: Some(set.detail().into()),
			scopes: set.permissions().iter().map(ToString::to_string).collect(),
		}
	}
}

impl PublishedSet {
	/// How a scope names one.
	pub const PREFIX: &'static str = "include";
	/// How long one read is held.
	pub(super) const AGE: Duration = Duration::from_hours(24);

	/// The set `asked`, an `include:` scope, names, and the service its
	/// calls are to.
	fn named(asked: &str) -> Result<(Nsid, Option<SmolStr>)> {
		let text = ScopeText::parse(asked)?;
		(
			Nsid::parse(&text.one("nsid", true, None)?)?,
			text.all("aud", false).into_iter().next(),
		)
			.xok()
	}

	/// The set `document`, the lexicon `name`, holds, its calls made to
	/// `aud`. A set speaks only for names beside its own, and what it says of
	/// any other, or in words this host does not know, is left out.
	fn read(
		name: &Nsid,
		aud: Option<&str>,
		document: &Value,
		host: &Did,
	) -> Result<Self> {
		let main = &document["defs"]["main"];
		if main["type"].as_str().ok() != Some("permission-set") {
			bevybail!("`{name}` is no set of permissions");
		}
		let group = name
			.as_str()
			.rfind('.')
			.map(|end| &name.as_str()[..=end])
			.unwrap_or_default();
		let scopes = main["permissions"]
			.as_list()
			.map(|permissions| {
				permissions
					.iter()
					.filter_map(|permission| Self::scope(permission, aud))
					.filter(|scope| ScopeGrants::is_within(scope, group, host))
					.collect::<Vec<_>>()
			})
			.unwrap_or_default();
		if scopes.is_empty() {
			bevybail!("`{name}` allows nothing this host knows of");
		}
		let words = |field: &str| {
			main[field]
				.as_str()
				.ok()
				.map(|text| text.chars().take(300).collect::<String>().into())
		};
		Self {
			name: name.as_str().into(),
			title: words("title"),
			detail: words("detail"),
			scopes,
		}
		.xok()
	}

	/// `permission` spelled as a scope.
	fn scope(permission: &Value, aud: Option<&str>) -> Option<String> {
		let Value::Map(fields) = permission else {
			return None;
		};
		let resource = permission["resource"].as_str().ok()?;
		// anything else is the person's to be asked for by itself
		if !matches!(resource, "repo" | "rpc" | "space") {
			return None;
		}
		let mut params = Vec::new();
		for (name, value) in fields.iter() {
			match (name.as_str(), value) {
				("type" | "resource", _) => {}
				("inheritAud", Value::Bool(true)) => {
					params.push(("aud", aud?));
				}
				("inheritAud", _) => {}
				// a set names no service: whoever asks for it does
				("aud", value) if value.as_str().ok() != Some("*") => {
					return None;
				}
				(name, Value::List(values)) => {
					for value in values.iter() {
						params.push((name, value.as_str().ok()?));
					}
				}
				(name, value) => params.push((name, value.as_str().ok()?)),
			}
		}
		Some(format!(
			"{resource}?{}",
			serde_urlencoded::to_string(params).ok()?
		))
	}
}

impl PdsHost {
	/// `scope` with each set it names written out, and those sets.
	///
	/// ## Errors
	/// Errors naming a set that cannot be read.
	pub(super) async fn expand_scope(
		&self,
		scope: &str,
	) -> Result<(String, Vec<PublishedSet>)> {
		let mut scopes = Vec::new();
		let mut sets = Vec::new();
		for asked in scope.split(' ').filter(|asked| !asked.is_empty()) {
			let prefix = asked.split([':', '?']).next().unwrap_or_default();
			if prefix != PublishedSet::PREFIX {
				scopes.push(asked.to_string());
				continue;
			}
			if sets.len() >= Self::MOST_SETS {
				bevybail!(
					"an app asks for at most {} sets of permissions",
					Self::MOST_SETS
				);
			}
			let (name, aud) = PublishedSet::named(asked)?;
			let set = match PermissionSet::named(&name) {
				Some(known) => known.into(),
				None => PublishedSet::read(
					&name,
					aud.as_deref(),
					&self.permission_document(&name).await?,
					&self.did()?,
				)?,
			};
			scopes.extend(set.scopes.clone());
			sets.push(set);
		}
		let mut said = <HashSet<String>>::default();
		scopes.retain(|scope| said.insert(scope.clone()));
		(scopes.join(" "), sets).xok()
	}

	/// The most sets one app asks for at once.
	const MOST_SETS: usize = 8;

	async fn permission_document(&self, name: &Nsid) -> Result<Value> {
		let now = Timestamp::now();
		if let Some((document, read)) =
			lock(&self.memory.sets).get(name.as_str())
			&& now < *read + PublishedSet::AGE
		{
			return document.clone().xok();
		}
		let did = self
			.options()
			.dns
			.did_record(&name.lexicon_record())
			.await?
			.ok_or_else(|| bevyhow!("nobody publishes `{name}`"))?;
		let pds = self.document(&did, false).await?.pds_endpoint()?;
		let answer = self
			.outbound()
			.json(
				Request::get(format!(
					"{}/xrpc/com.atproto.repo.getRecord",
					pds.trim_end_matches('/')
				))
				.with_param("repo", did.as_str())
				.with_param("collection", LexiconDoc::COLLECTION.as_str())
				.with_param("rkey", name.as_str())
				.with_bounds(Outbound::NAMED),
			)
			.await?;
		let document = answer["value"].clone();
		if document["id"].as_str().ok() != Some(name.as_str()) {
			bevybail!("{did} publishes no `{name}`");
		}
		let mut sets = lock(&self.memory.sets);
		if sets.len() >= HostMemory::MOST_READ {
			sets.clear();
		}
		sets.insert(name.as_str().into(), (document.clone(), now));
		document.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A set speaks for its own family alone, its calls going where the app
	/// says.
	#[beet_core::test]
	fn speaks_for_its_family() {
		let read = |asked: &str| {
			let (name, aud) = PublishedSet::named(asked).unwrap();
			PublishedSet::read(
				&name,
				aud.as_deref(),
				&value!({
					"id": "com.example.calendar.auth",
					"defs": { "main": {
						"type": "permission-set",
						"title": "Your calendar",
						"permissions": [
							{ "type": "permission", "resource": "repo",
								"collection": ["com.example.calendar.event"],
								"action": ["create"] },
							{ "type": "permission", "resource": "rpc",
								"inheritAud": true,
								"lxm": ["com.example.calendar.list"] },
							{ "type": "permission", "resource": "space",
								"spaceType": "com.example.calendar.shared" },
							{ "type": "permission", "resource": "repo",
								"collection": ["app.bsky.feed.post"] },
							{ "type": "permission", "resource": "repo",
								"collection": ["*"] },
							{ "type": "permission", "resource": "identity",
								"attr": "*" },
							{ "type": "permission", "resource": "rpc",
								"aud": "did:web:eve.example#api",
								"lxm": ["com.example.calendar.list"] },
						],
					} },
				}),
				&Did::parse("did:web:pds.example").unwrap(),
			)
			.unwrap()
		};
		let set = read(
			"include:com.example.calendar.auth?aud=did:web:cal.example%23api",
		);
		set.title.unwrap().as_str().xpect_eq("Your calendar");
		let mut scopes = set.scopes;
		scopes.sort();
		scopes.len().xpect_eq(3);
		scopes[0]
			.xref()
			.xpect_contains("com.example.calendar.event");
		scopes[1].xref().xpect_contains("cal.example%23api");
		scopes[2]
			.xref()
			.xpect_contains("com.example.calendar.shared");
		// with no service named there is none to call
		read("include:com.example.calendar.auth")
			.scopes
			.len()
			.xpect_eq(2);
	}
}
