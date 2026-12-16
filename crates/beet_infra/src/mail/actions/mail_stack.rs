//! The declared mail stack, as every post-apply step reads it.
use crate::prelude::*;
use beet_core::prelude::*;

/// Everything a mail deploy step needs about the stack it runs in: the tofu
/// project holding the apply's outputs, the box those outputs describe, and the
/// domains it serves.
///
/// One resolution shared by every step, so `EipReverseDns`, `StalwartProvision`
/// and `MailProbe` cannot disagree about which box they are talking to. A step
/// that reached for the blocks itself would be free to find a different one.
pub struct MailStack {
	/// The applied project, for its outputs and its work directory.
	pub project: terra::Project,
	/// The identity every name in the stack composes from.
	pub stack: ResolvedStack,
	/// The one box under this stack.
	pub mail_box: StalwartBlock,
	/// Every domain it serves, in declaration order.
	pub domains: Vec<MailDomainBlock>,
	/// The relay each of those domains resolved, by the same ancestry the
	/// render used. Resolved once here so a probe, a plan and a credential
	/// listing cannot disagree about which provider carries a domain.
	pub relays: RelayModes,
	/// The off-account cold store the box copies into, if the box names one:
	/// the [`R2BucketBlock`] its `cold_bucket` label resolves to under this
	/// stack. Resolved by the same lookup the render used, so the push, the
	/// probe and the drill read the bucket the box actually writes.
	pub cold: Option<R2BucketBlock>,
	/// The store every secret of this stack lives in, resolved once so the
	/// provision that mints a credential and the probe that signs in with
	/// it read the same place.
	pub secrets: SecretStore,
}

impl MailStack {
	/// Render the stack `entity` belongs to and resolve the whole mail stack
	/// from it: the one entry every mail verb reaches the stack through, shaped
	/// to pass directly to [`AsyncEntity::with_world`].
	pub fn resolve(
		world: &mut World,
		entity: Entity,
		backend: ResolvedBackend,
	) -> Result<MailStack> {
		let project = terra::Project::resolve_in(world, entity, backend)?;
		world.with_state::<MailQuery, _>(|query| query.resolve(entity, project))
	}

	/// The mail stack `caller` belongs to: the one spelling every mail verb
	/// starts from, pairing the async backend resolution with the sync world
	/// pass [`resolve`](Self::resolve) is.
	pub async fn of(caller: &AsyncEntity) -> Result<MailStack> {
		let backend = terra::Project::resolve_backend(caller).await?;
		caller
			.with_world(move |world, entity| {
				Self::resolve(world, entity, backend)
			})
			.await?
	}

	/// The address of the box, from the apply's output.
	pub async fn public_ip(&self) -> Result<String> {
		self.project.output(&self.mail_box.public_ip_output()).await
	}

	/// An ssh connection to the box, logged in and verified through the
	/// stack's [`SshAuthority`].
	pub async fn ssh(&self) -> Result<SshConnection> {
		SshConnection::to(
			&self.project,
			&self.secrets,
			self.mail_box.ssh_host(),
		)
		.await
	}

	/// The origin the box serves JMAP on, ie `https://mail.beetmash.com`.
	pub fn public_origin(&self) -> String {
		format!("https://{}", self.mail_box.hostname())
	}

	/// The domain the server's administrator lives on: the first served one,
	/// where the `Bootstrap` claim created it. `None` when nothing is served.
	pub fn admin_domain(&self) -> Option<&MailDomainBlock> {
		self.serving().next()
	}

	/// The secret the server's administrator credential is parked at, ie the
	/// one the `Bootstrap` claim minted and every later sign in reads.
	pub fn admin_secret(&self) -> Result<SecretRef> {
		self.admin_domain()
			.map(|domain| {
				AccountPlan::secret_ref(
					self.mail_box.label(),
					StalwartBlock::ADMIN_USER,
					&domain.slug(),
				)
			})
			.ok_or_else(|| {
				bevyhow!("no mail domain to name an administrator on")
			})
	}

	/// A management session as the server's administrator over
	/// [`public_origin`](Self::public_origin), ie how a read-only verb reaches
	/// the `x:` objects of a commissioned box.
	pub async fn admin_client(&self) -> Result<JmapClient> {
		let password = self
			.secrets
			.require(&self.admin_secret()?, || {
				"the server's first provision parks it, so this box was never \
				commissioned"
					.to_string()
			})
			.await?;
		JmapClient::connect(
			self.public_origin(),
			StalwartBlock::ADMIN_USER,
			password.expose(),
		)
		.await
	}

	/// The EIP allocation id, ie what a reverse-dns request names.
	pub async fn eip_allocation(&self) -> Result<String> {
		self.project
			.output(&format!("{}_eip_allocation", self.mail_box.label()))
			.await
	}

	/// The relay `domain` leaves through.
	pub fn relay(&self, domain: &MailDomainBlock) -> &RelayMode {
		self.relays.get(domain.domain())
	}

	/// Every served domain paired with its relay, ie what a step that behaves
	/// differently per provider iterates.
	pub fn relayed(
		&self,
	) -> impl Iterator<Item = (&MailDomainBlock, &RelayMode)> {
		self.serving().map(|domain| (domain, self.relay(domain)))
	}

	/// The domains this box actually serves, ie the ones whose records hand
	/// their mail here, in declaration order.
	///
	/// An [`IdentityOnly`](MailRecords::IdentityOnly) domain is deliberately
	/// absent: it is a cutover prepared ahead of its window, so its identity
	/// signs and its selectors verify while the server must not hold it as a
	/// local domain. A local domain hijacks every submission addressed to it
	/// away from the MX the world still resolves, and its autoconfig host
	/// resolves nowhere, which is enough to kill an ACME order for every name
	/// beside it.
	pub fn serving(&self) -> impl Iterator<Item = &MailDomainBlock> {
		self.domains
			.iter()
			.filter(|domain| domain.records().serves_mail())
	}

	/// The domain declaring a mailbox at `localpart`, which is how a step names
	/// a mailbox without restating which domain holds it. Exactly one, since
	/// two would make `probe@` ambiguous.
	pub fn domain_holding(&self, localpart: &str) -> Result<&MailDomainBlock> {
		let mut found = self.domains.iter().filter(|domain| {
			domain
				.mailboxes()
				.iter()
				.any(|mailbox| mailbox.localpart() == localpart)
		});
		let domain = found.next().ok_or_else(|| {
			bevyhow!(
				"no mail domain under this stack declares a '{localpart}' mailbox"
			)
		})?;
		if found.next().is_some() {
			bevybail!(
				"several mail domains declare a '{localpart}' mailbox, so the \
				address is ambiguous"
			);
		}
		Ok(domain)
	}

	/// The cold store, or the error a verb that needs one reports: a stack
	/// whose box names none has no cold copy to push, probe or restore from.
	pub fn cold_store(&self) -> Result<&R2BucketBlock> {
		self.cold.as_ref().ok_or_else(|| {
			bevyhow!(
				"mail box '{}' names no cold bucket, so this stack keeps no \
				off-account copy: `cold_bucket` an R2BucketBlock's label on it",
				self.mail_box.label()
			)
		})
	}

	/// The domain named, ie the sending domain a probe's inbound leg comes
	/// from. Named rather than guessed: which domain sends is a deliberate
	/// choice, not the first one declared.
	pub fn domain_named(&self, name: &str) -> Result<&MailDomainBlock> {
		self.domains
			.iter()
			.find(|domain| domain.domain() == name)
			.ok_or_else(|| {
				bevyhow!(
					"'{name}' is not a mail domain under this stack; declared: {}",
					self.domains
						.iter()
						.map(|domain| domain.domain().to_string())
						.collect::<Vec<_>>()
						.join(", ")
				)
			})
	}
}

/// The deploy tree a mail step reads: the stack traversal and the block types
/// the mail stack is made of.
#[derive(SystemParam)]
pub struct MailQuery<'w, 's> {
	stacks: StackQuery<'w, 's>,
	boxes: Query<'w, 's, &'static StalwartBlock>,
	domains: Query<'w, 's, &'static MailDomainBlock>,
	relays: RelayQuery<'w, 's>,
	cold_stores: Query<'w, 's, &'static R2BucketBlock>,
}

impl MailQuery<'_, '_> {
	/// Resolve the whole mail stack from any entity declared under it, with
	/// the `project` a [`RenderScope`] rendered (see [`MailStack::resolve`],
	/// which composes both).
	///
	/// Several boxes under one stack is an error rather than a guess: they
	/// would have different hostnames, different certificates and different
	/// admin credentials, and picking one silently would provision the wrong
	/// server.
	pub fn resolve(
		&self,
		entity: Entity,
		project: terra::Project,
	) -> Result<MailStack> {
		let (_, stack) = self.stacks.root(entity)?;
		let declared = self.stacks.declared(entity)?;
		let mut boxes = declared
			.iter()
			.filter_map(|child| self.boxes.get(*child).ok());
		let mail_box = boxes
			.next()
			.ok_or_else(|| {
				bevyhow!(
					"no StalwartBlock is declared under this stack, so there is \
					no mail box to provision"
				)
			})?
			.clone();
		if boxes.next().is_some() {
			bevybail!(
				"several StalwartBlocks are declared under this stack, so a \
				mail step cannot tell which box it is talking to"
			);
		}

		let mut relays = RelayModes::default();
		let mut domains = Vec::new();
		for child in declared.iter() {
			let Ok(domain) = self.domains.get(*child) else {
				continue;
			};
			relays.insert(
				domain.domain().clone(),
				self.relays.resolve(*child, domain.domain())?,
			);
			domains.push(domain.clone());
		}
		if domains.is_empty() {
			bevybail!(
				"no MailDomainBlock is declared under this stack, so the box \
				would serve no domain at all"
			);
		}
		let cold = mail_box
			.cold_store(
				declared
					.iter()
					.filter_map(|child| self.cold_stores.get(*child).ok()),
			)?
			.cloned();
		Ok(MailStack {
			secrets: project.secret_store()?.clone(),
			project,
			stack,
			mail_box,
			domains,
			relays,
			cold,
		})
	}
}
