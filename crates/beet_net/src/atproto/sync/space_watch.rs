//! Being told by a space's host of what changes in it.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// A runtime registered with one space's host, which tells it of each write
/// there through `<SpaceSyncRoutes/>`: the token both know, the challenge
/// answered as the host confirms it, and when the space was last told
/// changed ([`changed`](Self::changed)).
///
/// Alone it copies nothing, for a reader that asks the space for a record or
/// two and needs only know when to ask again ([`SpaceMembers`]); a
/// [`SpaceSyncer`] holds one to keep its copy current. A registration lives
/// as long as the credential it was made with, its host saying once that it
/// lapsed, and is made again then.
#[derive(Clone, Component)]
pub struct SpaceWatch {
	space: SpaceRef,
	remote: Pds,
	state: Arc<RwLock<WatchState>>,
}

#[derive(Debug, Default)]
struct WatchState {
	registration: Option<SyncRegistration>,
	changed: Option<Timestamp>,
}

impl core::fmt::Debug for SpaceWatch {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("SpaceWatch")
			.field("space", &self.space)
			.field("remote", &self.remote)
			.finish_non_exhaustive()
	}
}

impl SpaceWatch {
	/// Watch `space`, registered as `remote`'s account, one of its readers.
	pub fn new(space: SpaceRef, remote: Pds) -> Self {
		Self {
			space,
			remote,
			state: default(),
		}
	}

	/// The space watched.
	pub fn space(&self) -> &SpaceRef { &self.space }

	/// When the space was last told changed, `None` before its first
	/// notice: what was read of it before then is out of date.
	pub fn changed(&self) -> Option<Timestamp> { self.state().changed }

	/// Whether the host confirmed it tells this runtime.
	pub fn is_registered(&self) -> bool { self.state().registration.is_some() }

	fn state(&self) -> bevy::platform::sync::RwLockWriteGuard<'_, WatchState> {
		self.state
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
	}

	/// Ask the space's host to notify `endpoint` of every write, under the
	/// space's token, kept stable in `secrets` (minted on first use).
	///
	/// ## Errors
	/// Errors where the host refuses the reader, or the endpoint does not
	/// answer its confirmation.
	pub async fn register(
		&self,
		endpoint: &str,
		secrets: &SecretStore,
	) -> Result<SyncRegistration> {
		let secret = self.token_secret();
		let token = match secrets.get(&secret).await? {
			Some(token) => SmolStr::new(token.expose()),
			None => {
				let token = SyncRegistration::mint_token()?;
				secrets
					.create(
						&secret,
						&token,
						Some("a space syncer's notification token"),
						SecretRoll::Remint,
					)
					.await?;
				token
			}
		};
		let registration = SyncRegistration::new(endpoint, token);
		// set first: the host confirms before it answers
		self.state().registration = Some(registration.clone());
		if let Err(err) = self.send(registration.clone()).await {
			self.state().registration = None;
			return Err(err);
		}
		registration.xok()
	}

	async fn send(&self, registration: SyncRegistration) -> Result {
		self.remote
			.scoped(RepoScope::space(
				self.space.clone(),
				self.space.authority.clone(),
			))?
			.register_sync(registration)
			.await
	}

	/// Register again, the last registration having lapsed.
	///
	/// ## Errors
	/// Errors where none was made, and as [`register`](Self::register) does.
	pub async fn renew(&self) -> Result {
		let Some(registration) = self.state().registration.clone() else {
			bevybail!("`{}` holds no registration to renew", self.space);
		};
		self.send(registration).await
	}

	/// Drop the registration, its space deleted.
	pub fn forget(&self) { self.state().registration = None; }

	/// The secret the space's notification token is kept in, named by a
	/// digest of the space so every space has its own.
	pub fn token_secret(&self) -> SecretRef {
		use sha2::Digest;
		let digest = sha2::Sha256::digest(self.space.to_string().as_bytes());
		SecretRef::new(format!(
			"SPACE_SYNC_TOKEN_{}",
			super::lthash::hex(&digest[..8]).to_ascii_uppercase()
		))
	}

	/// Whether `token` is this space's registered token.
	///
	/// ## Errors
	/// Errors where it is not.
	pub fn check_token(&self, token: &str) -> Result {
		match self.state().registration.as_ref() {
			Some(registration) if registration.token == token => OK,
			_ => bevybail!("the notification token is not `{}`'s", self.space),
		}
	}

	/// Answer the host's `confirmRegistration`: the challenge echoed when
	/// the token is this space's.
	pub fn confirm(&self, token: &str, challenge: &str) -> Result<SmolStr> {
		self.check_token(token)?;
		SmolStr::new(challenge).xok()
	}

	/// Act on one `notifySpaceUpdate` from the space's host: a write of the
	/// authority's own repo, where the space's policy and a group's members
	/// are, is a change, and so is anything a missed notice could hide.
	/// Another writer's is not.
	///
	/// ## Errors
	/// Errors on another space's token, or a lapsed registration refused.
	pub async fn notice(&self, token: &str, notice: SpaceNotice) -> Result {
		self.check_token(token)?;
		match notice {
			SpaceNotice::RepoWrite { writer, .. }
				if writer.repo != self.space.authority => {}
			SpaceNotice::RepoWrite { .. } | SpaceNotice::RepoRemoved { .. } => {
				self.mark_changed()
			}
			SpaceNotice::SpaceDeleted => {
				self.mark_changed();
				self.forget();
			}
			SpaceNotice::RegistrationExpired { .. } => {
				// writes since it lapsed were never told
				self.mark_changed();
				self.renew().await?;
			}
		}
		OK
	}

	fn mark_changed(&self) { self.state().changed = Some(Timestamp::now()); }

	/// Answer one of the two methods a space's host calls, `body` its
	/// input, by the watch of `watches` it names by its space and token,
	/// `None` where none is.
	///
	/// ## Errors
	/// Errors where the body does not read, and as the notice does.
	pub async fn answer(
		watches: &[SpaceWatch],
		method: &str,
		body: &Value,
	) -> Result<Option<Value>> {
		let space = SpaceRef::parse(body["space"].as_str()?)?;
		let token = body["token"].as_str()?;
		let Some(watch) = watches.iter().find(|watch| {
			watch.space == space && watch.check_token(token).is_ok()
		}) else {
			return Ok(None);
		};
		match method {
			SpaceSyncer::CONFIRM_REGISTRATION => {
				let challenge = body["challenge"].as_str()?;
				value!({ "challenge": (watch.confirm(token, challenge)?.as_str()) })
			}
			SpaceSyncer::NOTIFY_SPACE_UPDATE => {
				watch
					.notice(token, SpaceNotice::from_value(&body["update"])?)
					.await?;
				value!({})
			}
			other => bevybail!("a syncer serves no `{other}`"),
		}
		.xsome()
		.xok()
	}
}

#[cfg(all(
	test,
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
mod test {
	use crate::atproto::mock_pds::MockPds;
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn group() -> Did {
		Did::parse("did:plc:mockmockmockmockmockmock").unwrap()
	}
	fn ada() -> Did { Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap() }

	/// The endpoint `<SpaceSyncRoutes/>` serves `watch` at.
	async fn endpoint(watch: &SpaceWatch) -> String {
		let watches = vec![watch.clone()];
		HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let watches = watches.clone();
				async move {
					let method = request
						.url()
						.path_string()
						.trim_start_matches("/xrpc/")
						.to_string();
					let body = request
						.deserialize::<Value>()
						.await
						.unwrap_or_default();
					match SpaceWatch::answer(&watches, &method, &body).await {
						Ok(Some(answer)) => {
							Response::ok_text(answer.to_json_string())
								.with_content_type(MediaType::Json)
						}
						_ => Response::from_status(StatusCode::BAD_REQUEST),
					}
				}
			},
		))
		.await
	}

	/// A role a group takes away refuses the next call once its host tells
	/// the watch, the reading before it answering till then.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_role_taken_is_told() {
		let mock = MockPds::spawn(group()).await;
		let (pds, _) = mock.pds(&mock.login().await);
		let space = pds.package_space("todos").unwrap();
		space.create_space().await.unwrap();
		space
			.update_space(SpacePolicy::of_group(&GroupPolicy::package()))
			.await
			.unwrap();
		let members = pds.group_members(&group()).unwrap();
		members.create_space().await.unwrap();
		let hold = async |roles: Vec<RoleId>| {
			members
				.put(&Rkeyed::new(
					MembershipRecord::rkey_of(&ada()).unwrap(),
					MembershipRecord::new(roles),
				))
				.await
				.unwrap();
		};
		hold(vec![RoleId::MEMBER]).await;

		let watch = SpaceWatch::new(SpaceRef::members(group()), pds.clone());
		let secrets = SecretStore::new(MemorySecretStore::default());
		watch
			.register(&endpoint(&watch).await, &secrets)
			.await
			.unwrap();
		watch.is_registered().xpect_true();
		let kept = SpaceMembers::new(
			space,
			Some(TableStore::new(InMemoryTableStore::new())),
		);
		let is_member = async || {
			kept.clone()
				.with_changed(watch.changed())
				.standing(&ada())
				.await
				.unwrap()
				.access()
				.unwrap()
				.read
		};
		is_member().await.xpect_true();
		hold(vec![]).await;
		is_member().await.xpect_true();
		mock.deliver().await.unwrap().xpect_eq(1);
		is_member().await.xpect_false();
	}
}
