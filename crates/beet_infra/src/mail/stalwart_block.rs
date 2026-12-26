use crate::bindings::*;
use crate::mail::*;
use crate::prelude::*;
use crate::terra::ResourceDef;
use beet_core::prelude::*;
use heck::ToUpperCamelCase;

/// The mail box: one EC2 instance running a pinned [Stalwart] release.
/// Mail metadata lives in Stalwart's embedded SQLite database on a persistent
/// data volume and message bodies live in its blob [`S3BucketBlock`], so the
/// instance remains cattle: any machine-config change replaces it, and inbound
/// SMTP during the rebuild is covered by sender retries.
///
/// The box is infrastructure, not a mail domain. Its `hostname` (the `A` record
/// this block emits, its rDNS, its certificate, its SMTP banner) stays put
/// while the [`MailDomainBlock`]s it serves come and go, which is what makes a
/// domain cutover a records change rather than a server move.
///
/// ## What is machine config and what is not
///
/// Stalwart `0.16` split its configuration in two, and this block follows the
/// split exactly. The on-disk `config.json` is the DATA store description alone
/// (the internally-tagged `DataStore` object); everything else — the blob,
/// search and in-memory stores, listeners, ACME, the SES relay route, the spam
/// filter, domains and accounts — lives *inside* the data store as JMAP objects
/// and is reconciled over the management API (`StalwartProvision`).
///
/// The file's absence is itself a state: a box with no `config.json` boots in
/// Stalwart's bootstrap mode, serving only the management endpoint, and the
/// server writes the file when provision claims the data store through the
/// `Bootstrap` singleton. So this block ships a `config.json.template` and
/// never the file itself: first boot finds no file and waits to be claimed, and
/// every later start copies the static SQLite template into place. Reconfiguring
/// a running server never touches this block at all.
///
/// ## The rebuild rule
///
/// Everything rendered into user_data is machine identity, and any change to it
/// replaces the instance (`user_data_replace_on_change`). Secrets are therefore
/// deliberately absent: until the store is claimed, the boot script fetches the
/// recovery-admin password from SSM through the instance profile; afterwards it
/// fetches nothing. The rendered script holds the parameter name only.
///
/// [Stalwart]: https://stalw.art
#[derive(
	Debug, Clone, Get, SetWith, Serialize, Deserialize, Component, Reflect,
)]
#[reflect(Component, Default)]
#[component(immutable, on_insert = ErasedBlock::on_insert::<Self>,
	on_remove = ErasedBlock::on_remove
)]
pub struct StalwartBlock {
	/// Label prefixing every terraform resource, including the box's own
	/// security group, ie the one its ingress admission names as its source.
	label: SmolStr,
	/// The box's fqdn, ie `mail.beetmash.com`: the `A` record, the rDNS target,
	/// the ACME certificate subject and the SMTP banner.
	hostname: SmolStr,

	/// The [`S3BucketBlock`] holding message bodies, by label. Declare it
	/// `with_runtime_write(true)` so the grant this block lowers can store.
	blob_bucket: SmolStr,
	/// The [`S3BucketBlock`] the nightly database dump is written to, by label,
	/// also `with_runtime_write(true)`. Empty installs no backup timer at all,
	/// which is a deliberate declaration rather than a default: mail metadata
	/// lives in one database, and a stack that keeps no copy of it should have
	/// said so.
	///
	/// The `archive` bucket in the taxonomy. A dump is a COPY, so the expiry
	/// belongs to its [`BACKUP_PREFIX`](Self::BACKUP_PREFIX) rather than to the
	/// bucket: the same archive holds prefixes whose contents are the only copy
	/// of what is in them and expire never.
	backup_bucket: SmolStr,
	/// The [`R2BucketBlock`] the cold copy is pushed to, by label. Empty
	/// installs no cold timer, which is the same deliberate declaration as an
	/// empty [`backup_bucket`](Self::backup_bucket): a stack whose every copy
	/// lives in the one AWS account should have said so.
	///
	/// The cold copy is what survives losing that account. Nightly, after the
	/// snapshot lands, the box copies the newest snapshot and every message
	/// blob into the other vendor's bucket: COPY, never sync, so a deletion
	/// upstream never propagates. Needs a [`backup_bucket`](Self::backup_bucket)
	/// to copy from, and the box reads the bucket's parked credential rather
	/// than holding one of its own.
	cold_bucket: SmolStr,
	/// The zone the box's `A` record is published into. Must be DNS-only: SMTP,
	/// IMAP and ACME TLS-ALPN-01 all need the origin reached directly, so a
	/// proxied record is a config-time error rather than a mystery outage.
	#[get(skip)]
	#[set_with(unwrap_option)]
	dns: Option<DnsProvider>,
	/// The stage that OWNS the shared names below, ie the one whose deploy may
	/// publish them.
	///
	/// A stack's resources are named `<stack-name>--<stage>--<label>` (ie
	/// `beetmania--prod--events`), but a mail name is not: `mail.beetmash.com`
	/// and `stalwart.beetmash.com` are the real names of real mail, and a
	/// second stage deploying the same declaration would publish a SECOND
	/// record at each of them. Cloudflare accepts that, and receivers
	/// round-robin between the live box and whatever the other stage stood up,
	/// so an experiment takes production mail down without erroring anywhere.
	///
	/// So a stage that is not this one emits its SES identity and its
	/// infrastructure and touches no record at all. Empty means no guard,
	/// which is right for a stack whose domain nothing else serves.
	#[set_with(unwrap_option, into)]
	stage: Option<StageName>,
	instance_type: SmolStr,
	/// Root EBS volume size in GB, encrypted gp3.
	volume_gb: i64,
	/// Persistent data volume size in GB, encrypted gp3. The volume survives an
	/// instance replacement and mounts at [`DATA_MOUNT`](Self::DATA_MOUNT).
	data_volume_gb: i64,
	/// Whether tofu prevents destroying the persistent data volume and asks AWS
	/// for a final snapshot. Defaults to protected in production and disposable
	/// elsewhere, so the same declaration can run a restore drill in another
	/// stage. Set explicitly to override that data grade.
	#[get(skip)]
	#[set_with(unwrap_option)]
	data_volume_protected: Option<bool>,
	/// Publish a DANE pin for the box: a `TLSA` at `_25._tcp.<hostname>`
	/// naming the SHA-256 of the public key its port 25 serves (`3 1 1`), so a
	/// validating sender refuses any other certificate for this name. Needs
	/// DNSSEC on the zone, since an unsigned pin is ignored.
	///
	/// The pin is derived, never typed: `MailDane` reads the served key off
	/// the box after every provision and parks it at
	/// [`tlsa_secret`](Self::tlsa_secret), and the record reads that parameter
	/// as a content variable whose ABSENCE publishes nothing (a fresh stack
	/// has no certificate to pin yet). The key survives renewal because
	/// provision sets the ACME provider to reuse it; a fresh data store mints
	/// a new one, which is why the pin is re-read after provision rather than
	/// before the apply, and published by a second apply in the same deploy.
	///
	/// The hazard, stated: a pin that stops matching the served key has
	/// DANE-validating senders (a minority, mostly European) DEFER delivery
	/// until it is fixed, and the fix is one deploy. That is the same bound as
	/// an MTA-STS `enforce` failure, and the same way back.
	dane: bool,
}

impl Default for StalwartBlock {
	fn default() -> Self { Self::new("", "") }
}

impl Block for StalwartBlock {
	fn label(&self) -> &SmolStr { &self.label }

	/// The user authority the box's sshd trusts, and the DANE pin when
	/// declared: both read from the secret store by every render, the pin
	/// empty until `MailDane` has parked one.
	fn variables(&self, _stack: &ResolvedStack) -> Vec<Variable> {
		let mut variables = vec![SshAuthority::user_ca_variable()];
		if self.dane {
			variables.push(self.tlsa_variable());
		}
		variables
	}
}

impl StalwartBlock {
	/// The port a peer MTA dials, the one whose greeting is a reputation
	/// input and the one the DANE pin is published under.
	pub const SMTP_PORT: u16 = 25;
	/// The pinned Stalwart release. Bump deliberately with a changelog read:
	/// minors have carried config migrations, and `0.16` replaced the entire
	/// configuration model.
	pub const STALWART_VERSION: &'static str = "0.16.19";
	/// sha256 of [`STALWART_TARBALL`](Self::STALWART_TARBALL), so the boot
	/// script refuses a tarball GitHub did not serve at pin time.
	pub const STALWART_SHA256: &'static str =
		"a783283996616ed28e23b9ca98b8934fbaf1e0e371fcdd47e238a3065a95c853";
	/// The release asset for the Graviton box: a single static `stalwart`
	/// binary.
	pub const STALWART_TARBALL: &'static str =
		"stalwart-aarch64-unknown-linux-musl.tar.gz";

	/// The open ports, and nothing else: management (8080 in bootstrap mode)
	/// stays closed and is reached over the SSH port when provision needs it.
	pub const OPEN_PORTS: &'static [(i64, &'static str)] = &[
		(22, "ssh"),
		(25, "smtp"),
		(443, "https"),
		(465, "submissions"),
		(587, "submission"),
		(993, "imaps"),
	];

	/// The smallest Graviton instance with enough memory for an MTA plus its
	/// spam classifier.
	pub const INSTANCE_TYPE: &'static str = "t4g.small";
	/// The persistent EBS volume's tag and terraform-label suffix.
	pub const DATA_VOLUME_KIND: &'static str = "data";
	/// The stable EC2 attachment name. Nitro exposes it through an NVMe by-id
	/// link containing the EBS volume id rather than at this path.
	pub const DATA_DEVICE_NAME: &'static str = "/dev/sdf";

	/// The deploy layer holding the box, its data volume and its address, and
	/// no record naming them: `<TofuApply layer="box"/>` stands a box up that
	/// nothing resolves to yet, so a store can be restored onto it
	/// ([`MailRestore`]) before the first message arrives.
	pub const BOX_LAYER: &'static str = "box";
	/// The persistent volume's mount point and Stalwart's working directory.
	pub const DATA_MOUNT: &'static str = "/var/lib/stalwart";
	/// The embedded SQLite database on the persistent data volume.
	pub const DATABASE_PATH: &'static str = "/var/lib/stalwart/stalwart.db";

	/// Where the box logs, which is two files rather than one. The unit's
	/// stdout and stderr are appended to [`UNIT_LOG`](Self::UNIT_LOG): the
	/// bootstrap-mode process, the backup and cold-copy scripts, a panic. A
	/// CLAIMED server writes nothing there; it logs through the tracer seeded
	/// in its data store, a daily-rotated `<prefix>.<date>` file in the same
	/// directory (`StalwartPlan::log_tracer`), so the agent tails both.
	pub const LOG_DIR: &'static str = "/var/log/stalwart";
	/// The unit's own log: whatever the process writes to stdout or stderr.
	pub const UNIT_LOG: &'static str = "/var/log/stalwart/stalwart.log";
	/// The prefix the server's tracer rotates under, ie `stalwart.2026-09-15`.
	pub const SERVER_LOG_PREFIX: &'static str = "stalwart";

	/// The SSM public parameter naming the current AL2023 arm64 AMI. Resolved
	/// per apply, so an AMI release replaces the box on the next deploy: the
	/// cattle answer, and the patched-kernel answer.
	pub const AMI_PARAMETER: &'static str =
		"/aws/service/ami-amazon-linux-latest/al2023-ami-kernel-default-arm64";

	/// The administrator username, which names two different credentials in
	/// sequence: the recovery admin the box's `stalwart.env` declares while the
	/// data store is unclaimed, and the real `admin@<domain>` account the
	/// server creates when it is claimed. The recovery credential exists only
	/// for the window between them, and the boot renderer stops writing it the
	/// moment a `config.json` exists.
	pub const ADMIN_USER: &'static str = "admin";


	/// When the nightly dump runs, in UTC (`systemd` calendar syntax). Late
	/// evening in Sydney, ie the quietest hour for the mailboxes this serves.
	pub const BACKUP_SCHEDULE: &'static str = "*-*-* 14:30:00";

	/// The prefix every database snapshot is written under, so the bucket's
	/// lifecycle rule and an off-site `rclone` pull both have one path to name.
	/// The cold copy keeps the same prefix, so one key names a snapshot in
	/// either bucket.
	pub const BACKUP_PREFIX: &'static str = "sqlite";

	/// When the cold copy runs, in UTC: an hour after the snapshot's own
	/// window closes, so the snapshot it copies is tonight's rather than last
	/// night's.
	pub const COLD_SCHEDULE: &'static str = "*-*-* 15:30:00";

	/// The prefix the blob bucket is mirrored under in the cold bucket, beside
	/// the snapshots. Blobs are hash-keyed and never rewritten, so the copy is
	/// append-only by construction.
	pub const COLD_BLOBS_PREFIX: &'static str = "blobs";

	/// The unit the nightly snapshot runs as, and its script's name under
	/// `/usr/local/bin`.
	pub const BACKUP_UNIT: &'static str = "stalwart-backup";

	/// The unit the cold copy runs as, which is also what a deploy starts by
	/// hand to prove the path before the timer ever fires.
	pub const COLD_UNIT: &'static str = "stalwart-cold-backup";

	/// The pinned `rclone` release the box copies with, the one tool that
	/// speaks to two S3-compatible stores under two credentials in one
	/// process. The `aws` cli cannot: its endpoint flag is per invocation,
	/// not per side.
	pub const RCLONE_VERSION: &'static str = "1.75.1";
	/// sha256 of [`RCLONE_RPM`](Self::RCLONE_RPM), checked against the
	/// published `SHA256SUMS` at pin time.
	pub const RCLONE_SHA256: &'static str =
		"ce1cdfcf8083b9f6c6ff14457db3c7d3d365bb0a5d071cf6e2780310fe640514";
	/// The release asset for the Graviton box, as a package so `dnf` owns it.
	pub const RCLONE_RPM: &'static str = "rclone-v1.75.1-linux-arm64.rpm";

	pub fn new(
		label: impl Into<SmolStr>,
		hostname: impl Into<SmolStr>,
	) -> Self {
		Self {
			label: label.into(),
			hostname: hostname.into(),

			blob_bucket: SmolStr::default(),
			backup_bucket: SmolStr::default(),
			cold_bucket: SmolStr::default(),
			dns: None,
			stage: None,
			instance_type: Self::INSTANCE_TYPE.into(),
			volume_gb: 30,
			data_volume_gb: 20,
			data_volume_protected: None,
			dane: false,
		}
	}

	/// The provider the box's `A` record is published through: the declared
	/// [`dns`](Self::with_dns) provider, else a Cloudflare record at this box's
	/// own hostname in the stack's [`CloudflareZone`], resolved at render.
	///
	/// The hostname is the block's, never the provider's: a declaration names
	/// the box, and the zone is an address spread on the stack or an ancestor.
	pub fn resolved_dns(&self) -> Option<DnsProvider> {
		if let Some(dns) = &self.dns {
			return Some(dns.clone());
		}
		#[cfg(feature = "cloudflare_dns")]
		return Some(DnsProvider::cloudflare(self.hostname.clone()));
		#[cfg(not(feature = "cloudflare_dns"))]
		None
	}

	/// Whether this stage may publish the box's name, ie whether it is the
	/// [`stage`](Self::stage) (or none was declared).
	///
	/// A stage that is not gets no address record, and therefore no
	/// certificate, so its deploy fails at provision — which is the right place
	/// for it to fail, rather than at the point where a second `A` record has
	/// already sent half the world's mail to the wrong box.
	pub fn owns_names(&self, stack: &ResolvedStack) -> bool {
		self.stage
			.as_ref()
			.is_none_or(|owner| owner == stack.stage())
	}

	/// The label suffix of this box's security group, ie `mail--sg`.
	pub const SECURITY_GROUP: &'static str = "sg";

	/// The terraform ident of the security group this block declares.
	pub fn security_group_ident(&self, stack: &ResolvedStack) -> terra::Ident {
		stack.resource_ident(format!(
			"{}--{}",
			self.label,
			Self::SECURITY_GROUP
		))
	}

	/// An interpolated reference to the box's security group id.
	pub fn security_group_id(&self, stack: &ResolvedStack) -> String {
		format!(
			"${{aws_security_group.{}.id}}",
			self.security_group_ident(stack).label()
		)
	}

	/// The CloudWatch log group the box's agent forwards both log files to,
	/// shared with `WatchTarget::Instance` so `watch` tails the same group.
	pub fn log_group(&self, stack: &ResolvedStack) -> String {
		format!("/{}/{}/{}", stack.name(), self.label, stack.stage())
	}

	/// The glob the agent tails the server's own log through.
	///
	/// The agent follows only the NEWEST file matching a pattern, by
	/// modification time, which is exactly right for a daily-rotated series
	/// and exactly wrong for a pattern that also matched
	/// [`UNIT_LOG`](Self::UNIT_LOG): the two files would take turns and each
	/// would lose the lines written while the other was newer. Ten characters
	/// of date, so `stalwart.log` cannot match.
	///
	/// REGRESSION: the agent tailed `stalwart.log` alone, which a claimed
	/// server never writes to. The log group held the bootstrap lines and the
	/// backup scripts' summaries, no session ever reached it, and each rebuild
	/// deleted the only copy of the server's log with the root volume.
	pub fn server_log_glob() -> String {
		format!("{}/{}.????-??-??", Self::LOG_DIR, Self::SERVER_LOG_PREFIX)
	}

	/// One of this box's secrets, under the stack's secret prefix, ie
	/// `/beetmash/prod/mail-admin-password`.
	fn secret(&self, suffix: &str) -> SecretRef {
		SecretRef::new(format!("{}-{suffix}", self.label))
	}

	/// The tofu output holding the box's elastic address, ie
	/// `mail_public_ip`.
	pub fn public_ip_output(&self) -> String {
		format!("{}_public_ip", self.label)
	}

	/// The box's ssh identity under its stack's [`SshAuthority`]: certified
	/// as its `hostname`, signed into as `ec2-user`. Provision, the DANE pin,
	/// the cold push and an operator's session all reach it through this.
	pub fn ssh_host(&self) -> SshHost {
		SshHost::new(
			self.label.clone(),
			self.hostname.clone(),
			SshAuthority::EC2_USER,
			self.public_ip_output(),
		)
	}

	/// Where `EnsureSecret` puts the bootstrap admin password and the boot
	/// script reads it back.
	pub fn admin_secret(&self) -> SecretRef { self.secret("admin-password") }

	/// The full parameter name of [`admin_secret`](Self::admin_secret).
	pub fn admin_secret_name(&self, stack: &ResolvedStack) -> String {
		stack.secret_path(&self.admin_secret())
	}

	/// Where `MailDane` parks the served key's SHA-256, ie
	/// `/beetmash-mail/prod/mail-tlsa`: the content of the `TLSA` record, hex.
	pub fn tlsa_secret(&self) -> SecretRef { self.secret("tlsa") }

	/// The tofu variable the pin arrives as, ie `tlsa_mail`. Optional content:
	/// absent publishes nothing, see [`dane`](Self::dane).
	pub fn tlsa_variable(&self) -> Variable {
		Variable::secret_optional(self.tlsa_variable_key(), self.tlsa_secret())
	}

	fn tlsa_variable_key(&self) -> String {
		format!("tlsa_{}", self.label.replace('-', "_"))
	}

	/// The record the pin is published at: the port a peer MTA dials, under
	/// the box's own name. RFC 7672 puts it at the MX target, not at the mail
	/// domain, which is why it is this block's and not a domain's.
	pub fn tlsa_record_name(&self) -> String {
		format!("_{}._tcp.{}", Self::SMTP_PORT, self.hostname)
	}

	/// The `usage selector matching-type` triple the pin is published under:
	/// `3 1 1`, ie DANE-EE on the leaf's SubjectPublicKeyInfo by SHA-256. The
	/// leaf rather than the issuer, because Let's Encrypt rolls
	/// intermediates unannounced; the key rather than the certificate,
	/// because the key survives a renewal and the certificate does not.
	pub const TLSA_PARAMS: (u8, u8, u8) = (3, 1, 1);

	/// Where terraform puts the SES SMTP username (the sending user's access
	/// key id). Read by `StalwartProvision` when it writes the SES relay route,
	/// not by the box.
	///
	/// The SES arm's credential is terraform-derived and so lives on the box's
	/// own parameter prefix; a comail credential is minted at enrolment and
	/// parked per DOMAIN ([`ComailRelay::did_secret`]), because its key pins the
	/// one domain it may send from.
	pub fn ses_smtp_user_secret(&self) -> SecretRef {
		self.secret("ses-smtp-user")
	}

	/// The full parameter name of [`ses_smtp_user_secret`](Self::ses_smtp_user_secret).
	pub fn ses_smtp_user_secret_name(&self, stack: &ResolvedStack) -> String {
		stack.secret_path(&self.ses_smtp_user_secret())
	}

	/// Where terraform puts the SES SMTP password, derived from the access key
	/// (`ses_smtp_password_v4`) so it exists nowhere else.
	pub fn ses_smtp_password_secret(&self) -> SecretRef {
		self.secret("ses-smtp-password")
	}

	/// The full parameter name of
	/// [`ses_smtp_password_secret`](Self::ses_smtp_password_secret).
	pub fn ses_smtp_password_secret_name(
		&self,
		stack: &ResolvedStack,
	) -> String {
		stack.secret_path(&self.ses_smtp_password_secret())
	}

	/// The note the SES SMTP username is parked with.
	pub fn ses_smtp_user_note(&self, stack: &ResolvedStack) -> String {
		format!(
			"SES relay smtp user for {}, the sending user's access key id",
			stack.name()
		)
	}

	/// The note the SES SMTP password is parked with.
	pub fn ses_smtp_password_note(&self, stack: &ResolvedStack) -> String {
		format!(
			"SES relay smtp password for {}, derived from the access key by \
			terraform",
			stack.name()
		)
	}

	fn build_label(&self, suffix: &str) -> String {
		format!("{}--{suffix}", self.label)
	}

	/// The `Name` tag identifying this box's persistent data volume. Snapshot
	/// actions combine it with the stack's `Project` and `Stage` tags, so they
	/// find the declaration without reading tofu state.
	pub(crate) fn data_volume_tag_name(&self) -> String {
		self.build_label(Self::DATA_VOLUME_KIND)
	}

	fn data_volume_ident(&self, stack: &ResolvedStack) -> terra::Ident {
		stack.resource_ident(self.data_volume_tag_name())
	}

	fn data_volume_id(&self, stack: &ResolvedStack) -> String {
		format!(
			"${{aws_ebs_volume.{}.id}}",
			self.data_volume_ident(stack).label()
		)
	}

	fn tags(
		&self,
		stack: &ResolvedStack,
		kind: &str,
	) -> BTreeMap<SmolStr, SmolStr> {
		let mut tags = stack.tags();
		tags.insert("Name".into(), self.build_label(kind).as_str().into());
		tags
	}

	/// Whether the persistent data volume is protected from stack destruction.
	/// Production is durable and every other stage is disposable by default; an
	/// explicit declaration overrides the stage-derived data grade.
	pub fn data_volume_protected(&self, stack: &ResolvedStack) -> bool {
		self.data_volume_protected
			.unwrap_or_else(|| stack.is_production())
	}

	/// Rejects a declaration that cannot serve mail at config time.
	///
	/// A box with no network fails at render, where its [`VpcRef`] resolves.
	pub fn validate(&self) -> Result {
		if self.blob_bucket.is_empty() {
			bevybail!(
				"mail box '{}' names no blob bucket: `with_blob_bucket` the S3BucketBlock holding message bodies",
				self.label
			);
		}
		if !self.cold_bucket.is_empty() && self.backup_bucket.is_empty() {
			bevybail!(
				"mail box '{}' names a cold bucket but no backup bucket: the cold copy carries the newest snapshot, and nothing writes one",
				self.label
			);
		}
		for label in self.hostname.split('.') {
			DnsProvider::validate_label(label, "mail box hostname")?;
		}
		#[cfg(feature = "cloudflare_dns")]
		if let Some(DnsProvider::Cloudflare { proxied: true, .. }) = &self.dns {
			bevybail!(
				"mail box '{}' must not be Cloudflare-proxied: SMTP, IMAP and ACME TLS-ALPN-01 all dial the origin directly",
				self.label
			);
		}
		Ok(())
	}
}

/// The [`DeployRender`] systems, registered by [`InfraPlugin`] beside the
/// type registration.
impl StalwartBlock {
	/// Renders the box and its secondaries into the config, resolving the
	/// [`VpcRef`] relation, reaching up to the mail domains declared beside it,
	/// and lowering the grants of the buckets it names and its [`Reaches`].
	///
	/// The domains are a cross-entity input like the relations are: the SES
	/// sending identity exists exactly when SOME domain relays through SES, and
	/// the box cannot see that from its own declaration.
	pub(crate) fn render(
		mut scopes: AncestorQuery<&mut RenderScope>,
		stacks: StackQuery,
		blocks: Query<(Entity, &StalwartBlock, Option<&VpcRef>)>,
		vpcs: Query<&VpcBlock>,
		domains: Query<(Entity, &MailDomainBlock)>,
		relays: RelayQuery,
		cold_stores: Query<(Entity, &R2BucketBlock)>,
		buckets: Query<(Entity, &S3BucketBlock)>,
		reaches: ReachesQuery,
	) {
		for (entity, block, vpc_ref) in blocks.iter() {
			let Ok(root) = scopes.get_entity(entity) else {
				continue;
			};
			// the buckets the box names by label in this scope, whose grants
			// it lowers: its blobs, its backups and its cold copy
			let named = buckets
				.iter()
				.filter(|(_, bucket)| {
					[&block.blob_bucket, &block.backup_bucket]
						.contains(&bucket.label())
				})
				.map(|(bucket, _)| bucket)
				.chain(
					cold_stores
						.iter()
						.filter(|(_, store)| {
							!block.cold_bucket.is_empty()
								&& store.label() == &block.cold_bucket
						})
						.map(|(store, _)| store),
				)
				.filter(|bucket| {
					scopes.get_entity(*bucket).is_ok_and(|scope| scope == root)
				})
				.collect::<Vec<_>>();
			// the cold store by label, in this scope: the box renders its
			// endpoint into the copy script, and the block owns that
			// composition
			let cold = block.cold_store(
				cold_stores
					.iter()
					.filter(|(store, _)| {
						scopes
							.get_entity(*store)
							.is_ok_and(|scope| scope == root)
					})
					.map(|(_, store)| store),
			);
			// every domain rendering into the same scope, ie the box's own
			// stack and no other
			let relayed = domains
				.iter()
				.filter(|(domain, _)| {
					scopes.get_entity(*domain).is_ok_and(|scope| scope == root)
				})
				.map(|(domain, block)| {
					relays
						.resolve(domain, block.domain())
						.map(|relay| (block.domain().clone(), relay))
				})
				.collect::<Result<Vec<_>>>();
			let vpc = crate::types::related(
				&scopes,
				entity,
				&vpcs,
				vpc_ref.map(|vpc_ref| vpc_ref.0),
				"VpcRef",
				block.label(),
			);
			let Ok(mut scope) = scopes.get_mut(entity) else {
				continue;
			};
			match (vpc, relayed, cold) {
				(Ok(vpc), Ok(relayed), Ok(cold)) => {
					let relays = relayed.into_iter().fold(
						RelayModes::default(),
						|mut relays, (domain, relay)| {
							relays.insert(domain, relay);
							relays
						},
					);
					let access = match reaches.access(&scope, entity, named) {
						Ok(access) => access,
						Err(err) => {
							scope.error(bevyhow!(
								"StalwartBlock '{}': {err}",
								block.label
							));
							continue;
						}
					};
					let stack = stacks.resolve(entity);
					let (_deployment, config) = scope.cx();
					if let Err(err) =
						block.emit(&stack, vpc, &access, &relays, cold, config)
					{
						scope.error(err);
					}
				}
				(vpc, relayed, cold) => {
					for err in [vpc.err(), relayed.err(), cold.err()]
						.into_iter()
						.flatten()
					{
						scope.error(err);
					}
				}
			}
		}
	}

	/// Emit this box's resources: the security group, the instance role
	/// lowered from the declared grants, the SES sending identity if any domain
	/// asks for one, and the instance itself.
	fn emit(
		&self,
		stack: &ResolvedStack,
		vpc: &VpcBlock,
		access: &AccessGrants,
		relays: &RelayModes,
		cold: Option<&R2BucketBlock>,
		config: &mut terra::Config,
	) -> Result {
		self.validate()?;
		let group = self.emit_security_group(stack, config, vpc)?;
		let role = self.emit_instance_role(stack, config, access)?;
		// an IAM user holding a static credential is the one thing in this
		// stack that exists only because a provider's protocol demands it, so
		// it exists only while a domain actually relays through that provider.
		if relays.any_ses() {
			self.emit_ses_sender(stack, config)?;
		}
		self.emit_instance(stack, config, vpc, &group, &role, cold)?;
		Ok(())
	}

	/// The cold store this box copies into, out of the [`R2BucketBlock`]s
	/// declared beside it: the one whose label is
	/// [`cold_bucket`](Self::cold_bucket), `None` when none is declared, and
	/// an error when the label names nothing. Missing would otherwise render
	/// a box with a cold timer pointed at a bucket that does not exist, and
	/// the timer's first failure is the first anybody hears of it.
	pub fn cold_store<'a>(
		&self,
		stores: impl Iterator<Item = &'a R2BucketBlock>,
	) -> Result<Option<&'a R2BucketBlock>> {
		if self.cold_bucket.is_empty() {
			return Ok(None);
		}
		stores
			.into_iter()
			.find(|store| store.label() == &self.cold_bucket)
			.map(Some)
			.ok_or_else(|| {
				bevyhow!(
					"mail box '{}' names cold bucket '{}', but no R2BucketBlock \
					with that label is declared under its stack",
					self.label,
					self.cold_bucket
				)
			})
	}
}

impl StalwartBlock {
	/// Emits the box's security group: the mail port list in and everything out.
	///
	/// An MTA dials the world: peer MTAs on 25, relays on 587, S3, SSM, ACME,
	/// and GitHub.
	fn emit_security_group(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		vpc: &VpcBlock,
	) -> Result<ResourceDef<AwsSecurityGroupDetails>> {
		let group = ResourceDef::new_primary(
			self.security_group_ident(stack),
			AwsSecurityGroupDetails {
				description: Some(
					format!("Mail box ports for {}", self.label).into(),
				),
				vpc_id: Some(vpc.id(stack).into()),
				tags: Some(self.tags(stack, Self::SECURITY_GROUP)),
				..default()
			},
		);
		config.add_resource(&group)?;
		for (port, service) in Self::OPEN_PORTS {
			config.add_resource(&ResourceDef::new_secondary(
				stack
					.resource_ident(self.build_label(&format!("in-{service}"))),
				AwsSecurityGroupRuleDetails {
					security_group_id: group.field_ref("id").into(),
					r#type: "ingress".into(),
					from_port: *port,
					to_port: *port,
					protocol: "tcp".into(),
					cidr_blocks: Some(vec!["0.0.0.0/0".into()]),
					ipv6_cidr_blocks: Some(vec!["::/0".into()]),
					description: Some(SmolStr::from(*service)),
					..default()
				},
			))?;
		}
		config.add_resource(&ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("out-all")),
			AwsSecurityGroupRuleDetails {
				security_group_id: group.field_ref("id").into(),
				r#type: "egress".into(),
				from_port: 0,
				to_port: 0,
				protocol: "-1".into(),
				cidr_blocks: Some(vec!["0.0.0.0/0".into()]),
				ipv6_cidr_blocks: Some(vec!["::/0".into()]),
				description: Some("an MTA dials the world".into()),
				..default()
			},
		))?;

		group.xok()
	}

	/// The instance role: what a compromised box can do, in full. Lowered from
	/// the [`AccessGrants`] of what it reaches (the buckets it names and its
	/// [`Reaches`]), plus the two grants
	/// nothing declares because this block owns them (its bootstrap-admin
	/// parameter and log group).
	///
	/// This is the improvement over [`LightsailBlock`]'s static key: EC2
	/// carries a role through the instance profile, so no long-lived credential
	/// exists at all and IMDSv2 is the only place short-lived ones come from.
	fn emit_instance_role(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		access: &AccessGrants,
	) -> Result<ResourceDef<AwsIamInstanceProfileDetails>> {
		let boundary = RuntimeBoundary::arn(stack, config)?;
		let role = ResourceDef::new_primary(
			stack.resource_ident(self.build_label("role")),
			AwsIamRoleDetails {
				assume_role_policy: value!({
					"Version": "2012-10-17",
					"Statement": [{
						"Effect": "Allow",
						"Principal": { "Service": "ec2.amazonaws.com" },
						"Action": "sts:AssumeRole"
					}]
				})
				.to_json_string()
				.into(),
				// every principal a credentialed deploy creates is capped by
				// its stack name's boundary, which is what stops an `iam:*` on
				// names under this stack name from being a route to an
				// administrator
				permissions_boundary: boundary,
				..default()
			},
		);
		let policy_ident = stack.resource_ident(self.build_label("policy"));
		let policy = ResourceDef::new_secondary(
			policy_ident.clone(),
			AwsIamRolePolicyDetails {
				name: Some(policy_ident.primary_identifier().clone()),
				role: role.field_ref("name").into(),
				policy: self.runtime_policy(stack, access)?.render()?.into(),
				..default()
			},
		);
		let profile_ident = stack.resource_ident(self.build_label("profile"));
		let profile = ResourceDef::new_secondary(
			profile_ident.clone(),
			AwsIamInstanceProfileDetails {
				name: Some(profile_ident.primary_identifier().clone()),
				role: Some(role.field_ref("name").into()),
				// the instance boots through this profile and reads its host
				// key at once, so a policy that fails to land must fail the
				// apply before a replacement box exists, not after
				depends_on: Some(vec![policy.address().into()]),
				..default()
			},
		);
		config
			.add_resource(&role)?
			.add_resource(&policy)?
			.add_resource(&profile)?;
		profile.xok()
	}

	/// The inline policy document, lowered through the shared [`IamPolicy`]
	/// core, seeded with the statements this block owns: its bootstrap-admin
	/// parameter, its ssh host key and certificate, and its CloudWatch log
	/// group. The blob store multiparts, so the
	/// write statement carries `s3:AbortMultipartUpload` through the
	/// per-compute knob.
	///
	/// The box reads `SecureString` parameters at boot, at provision and on
	/// the cold-backup timer, so it states the decryption grant rather than
	/// relying on the `aws/ssm` key policy
	/// ([`IamPolicy::decrypt_secure_strings`] says why).
	fn runtime_policy(
		&self,
		stack: &ResolvedStack,
		access: &AccessGrants,
	) -> Result<IamPolicy> {
		let region = stack.aws_region()?;
		let log_group = self.log_group(stack);
		IamPolicy::new(region.clone(), "stalwart box")
			.statement(value!({
				"Sid": "BootstrapAdmin",
				"Effect": "Allow",
				"Action": ["ssm:GetParameter"],
				"Resource": format!(
					"arn:aws:ssm:{region}:*:parameter{}",
					self.admin_secret_name(stack)
				)
			}))
			// the host key and certificate its sshd serves, read at first
			// boot, with the decryption every read here needs
			.read_secrets(stack, &self.ssh_host().host_secrets())
			.write_action("s3:AbortMultipartUpload")
			.lower(access)?
			.statement(value!({
				"Sid": "OwnLogGroup",
				"Effect": "Allow",
				"Action": [
					"logs:CreateLogStream",
					"logs:PutLogEvents",
					"logs:DescribeLogStreams"
				],
				"Resource": [
					format!("arn:aws:logs:{region}:*:log-group:{log_group}"),
					format!("arn:aws:logs:{region}:*:log-group:{log_group}:*")
				]
			}))
			.xok()
	}

	/// The SES sending identity: an IAM user whose only permission is
	/// `ses:SendRawEmail`, whose access key IS the SMTP credential
	/// (`ses_smtp_password_v4` derives the password from the secret), parked in
	/// SSM for `StalwartProvision` to write into the relay route.
	///
	/// A user rather than the instance role because SES SMTP authentication is
	/// a static credential by protocol; scoping it to one action on one service
	/// is what bounds the loss if it leaks. The parameter values are terraform
	/// interpolations, so the secret transits state and nothing else, which is
	/// what the stack's state encryption is for.
	fn emit_ses_sender(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
	) -> Result {
		let user = ResourceDef::new_primary(
			stack.resource_ident(self.build_label("ses-user")),
			AwsIamUserDetails {
				// every principal a credentialed deploy creates is capped by
				// its stack name's boundary, which is what stops an `iam:*` on
				// names under this stack name from being a route to an
				// administrator
				permissions_boundary: RuntimeBoundary::arn(stack, config)?,
				..default()
			},
		);
		let policy_ident = stack.resource_ident(self.build_label("ses-policy"));
		let policy = ResourceDef::new_secondary(
			policy_ident.clone(),
			AwsIamUserPolicyDetails {
				name: Some(policy_ident.primary_identifier().clone()),
				user: user.field_ref("name").into(),
				// every identity in the account: identities are per-domain
				// blocks and this user sends for all of them.
				policy: value!({
					"Version": "2012-10-17",
					"Statement": [{
						"Sid": "SesSmtpRelay",
						"Effect": "Allow",
						"Action": "ses:SendRawEmail",
						"Resource": "*"
					}]
				})
				.to_json_string()
				.into(),
				..default()
			},
		);
		let key = ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("ses-key")),
			AwsIamAccessKeyDetails {
				user: user.field_ref("name").into(),
				..default()
			},
		);
		// the pair, parked as the apply derives it and rolled by replacing
		// the access key, which the same apply re-parks
		let roll = SecretRoll::replace(key.address());
		let user_param = ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("ses-smtp-user")),
			AwsSsmParameterDetails {
				name: self.ses_smtp_user_secret_name(stack).into(),
				r#type: "SecureString".into(),
				value: Some(key.field_ref("id").into()),
				description: Some(
					SecretMeta::new(
						Some(&self.ses_smtp_user_note(stack)),
						Some(roll.clone()),
					)
					.description()
					.into(),
				),
				..default()
			},
		);
		let password_param = ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("ses-smtp-password")),
			AwsSsmParameterDetails {
				name: self.ses_smtp_password_secret_name(stack).into(),
				r#type: "SecureString".into(),
				value: Some(key.field_ref("ses_smtp_password_v4").into()),
				description: Some(
					SecretMeta::new(
						Some(&self.ses_smtp_password_note(stack)),
						Some(roll.clone()),
					)
					.description()
					.into(),
				),
				..default()
			},
		);
		config
			.add_resource(&user)?
			.add_resource(&policy)?
			.add_resource(&key)?
			.add_resource(&user_param)?
			.add_resource(&password_param)?;
		Ok(())
	}

	/// The encrypted gp3 data volume. It lives in the same availability zone as
	/// the box's subnet and is independent of the replaceable instance.
	fn data_volume(
		&self,
		stack: &ResolvedStack,
		vpc: &VpcBlock,
	) -> ResourceDef<AwsEbsVolumeDetails> {
		ResourceDef::new_secondary(
			self.data_volume_ident(stack),
			AwsEbsVolumeDetails {
				// the SUBNET's zone, by reference: a volume in a zone the box
				// is not in is an attachment that fails at apply
				availability_zone: vpc
					.subnet_availability_zone(stack, SubnetTier::Public, "a")
					.into(),
				encrypted: Some(true),
				final_snapshot: Some(self.data_volume_protected(stack)),
				size: Some(self.data_volume_gb),
				r#type: Some("gp3".into()),
				tags: Some(self.tags(stack, Self::DATA_VOLUME_KIND)),
				..default()
			},
		)
	}

	/// The replaceable edge between the persistent volume and one generation of
	/// the box. Stopping before detach flushes the old machine's filesystem.
	fn data_volume_attachment(
		&self,
		stack: &ResolvedStack,
		volume: &ResourceDef<AwsEbsVolumeDetails>,
		instance: &ResourceDef<AwsInstanceDetails>,
	) -> ResourceDef<AwsVolumeAttachmentDetails> {
		ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("data-attachment")),
			AwsVolumeAttachmentDetails {
				device_name: Self::DATA_DEVICE_NAME.into(),
				instance_id: instance.field_ref("id").into(),
				stop_instance_before_detaching: Some(true),
				volume_id: volume.field_ref("id").into(),
				..default()
			},
		)
	}

	/// The box itself: AMI resolved from the public AL2023 arm64 pointer,
	/// encrypted root, IMDSv2 required, user_data as machine identity, an EIP
	/// so the address (and its rDNS) survives every rebuild, the log group its
	/// agent forwards to, and the `A` record naming it.
	///
	/// No key pair: the box admits certificates from its stack's
	/// [`SshAuthority`] alone, so there is no key for EC2 to install.
	fn emit_instance(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		vpc: &VpcBlock,
		group: &ResourceDef<AwsSecurityGroupDetails>,
		profile: &ResourceDef<AwsIamInstanceProfileDetails>,
		cold: Option<&R2BucketBlock>,
	) -> Result {
		let ami_label = stack
			.resource_ident(self.build_label("ami"))
			.label()
			.to_string();
		config.add_untyped_data_source(
			"aws_ssm_parameter",
			&ami_label,
			&value!({ "name": (Self::AMI_PARAMETER) }),
		)?;

		// declared so `tofu destroy` removes it; the agent writes into the
		// existing group rather than auto-creating an unmanaged one.
		let log_group = ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("logs")),
			AwsCloudwatchLogGroupDetails {
				name: Some(self.log_group(stack).into()),
				retention_in_days: Some(30),
				..default()
			},
		);

		let data_volume = self.data_volume(stack, vpc);
		// EC2 caps user_data at 16 KiB before encoding, which the script
		// outgrows, so it rides a local gzipped at plan: cloud-init inflates a
		// gzip payload itself, and the local still resolves the volume ref.
		let user_data_local = stack
			.resource_ident(self.build_label("user_data"))
			.label()
			.to_string();
		SshAuthority::declare_variable(config);
		config.add_local(
			&user_data_local,
			self.build_user_data(stack, cold)?.as_str(),
		)?;
		let instance_ident = stack.resource_ident(self.build_label("instance"));
		let instance = ResourceDef::new_secondary(
			instance_ident.clone(),
			AwsInstanceDetails {
				ami: Some(
					format!("${{data.aws_ssm_parameter.{ami_label}.value}}")
						.into(),
				),
				instance_type: Some(self.instance_type.clone()),
				subnet_id: Some(
					vpc.subnet_id(stack, SubnetTier::Public, "a").into(),
				),
				vpc_security_group_ids: Some(vec![
					group.field_ref("id").into(),
				]),
				iam_instance_profile: Some(profile.field_ref("name").into()),
				// one address out of the subnet's /64; the listeners already
				// bind `::`, so this is the whole of the box's side of v6
				ipv6_address_count: vpc.ipv6().then_some(1),
				user_data_base64: Some(
					format!("${{base64gzip(local.{user_data_local})}}").into(),
				),
				// the rebuild rule: an edited machine is a new machine.
				user_data_replace_on_change: Some(true),
				metadata_options: Some(vec![
					AwsInstanceResourceBlockTypeMetadataOptions {
						http_endpoint: Some("enabled".into()),
						// IMDSv2 only: an SSRF against a mail-adjacent web
						// surface must not read the role's credentials.
						http_tokens: Some("required".into()),
						..default()
					},
				]),
				root_block_device: Some(vec![
					AwsInstanceResourceBlockTypeRootBlockDevice {
						volume_size: Some(self.volume_gb),
						volume_type: Some("gp3".into()),
						encrypted: Some(true),
						..default()
					},
				]),
				tags: Some(self.tags(stack, "instance")),
				..default()
			},
		);

		// an EIP association fails while the vpc has no attached gateway, and
		// terraform cannot see that dependency through the label reference.
		let eip_ident = stack.resource_ident(self.build_label("eip"));
		let eip = ResourceDef::new_secondary(eip_ident, AwsEipDetails {
			domain: Some("vpc".into()),
			tags: Some(self.tags(stack, "eip")),
			depends_on: Some(vec![
				format!(
					"aws_internet_gateway.{}",
					vpc.ident(stack, VpcBlock::GATEWAY).label()
				)
				.into(),
			]),
			..default()
		});
		let association = ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("eip-assoc")),
			AwsEipAssociationDetails {
				allocation_id: Some(eip.field_ref("id").into()),
				instance_id: Some(instance.field_ref("id").into()),
				..default()
			},
		);
		let data_attachment =
			self.data_volume_attachment(stack, &data_volume, &instance);

		config
			.add_resource(&log_group)?
			.add_resource(&data_volume)?
			.add_resource(&instance)?
			.add_layer_resource(Self::BOX_LAYER, &data_attachment)?
			.add_resource(&eip)?
			.add_layer_resource(Self::BOX_LAYER, &association)?;
		if self.data_volume_protected(stack) {
			config.set_lifecycle(
				"aws_ebs_volume",
				data_volume.ident().label(),
				value!({ "prevent_destroy": true }),
			)?;
		}
		config.set_lifecycle(
			"aws_volume_attachment",
			data_attachment.ident().label(),
			value!({
				"replace_triggered_by": [(instance.field("id"))]
			}),
		)?;

		// without an address record the hostname resolves nowhere, so the
		// certificate never issues, the `MX` targets nothing and the reverse
		// record is refused. Every one of those surfaces long after a green
		// apply, so the emit fails instead of quietly skipping. Not in
		// `validate`, since which zone a launch has is not a property of the
		// declaration.
		if !self.owns_names(stack) {
			warn!(
				"stage '{}' does not own '{}', so no address record is \
				published for it",
				stack.stage(),
				self.hostname
			);
			return Ok(());
		}
		let Some(dns) = self.resolved_dns() else {
			bevybail!(
				"mail box '{}' has no provider to publish '{}' through: \
				`with_dns` one, or build with `cloudflare_dns` and declare a \
				`{{CloudflareZone{{..}}}}` on the stack",
				self.label,
				self.hostname
			);
		};
		dns.emit_address(
			stack,
			config,
			&self.build_label("dns"),
			&eip.field_ref("public_ip"),
			false,
		)?;
		// the AAAA beside it, when the network is dual-stack: the address is
		// the subnet's to assign, so the record reads it off the instance
		if vpc.ipv6() {
			dns.emit_address(
				stack,
				config,
				&self.build_label("dns6"),
				&instance.field_ref("ipv6_addresses[0]"),
				true,
			)?;
			config.add_output(
				format!("{}_public_ipv6", self.label),
				terra::Output {
					value: instance.field_ref("ipv6_addresses[0]").into(),
					description: Some(
						"The mail box public IPv6 address".into(),
					),
					sensitive: None,
				},
			)?;
		}
		if self.dane {
			self.emit_tlsa(stack, config, &dns)?;
		}

		config
			.add_output(self.public_ip_output(), terra::Output {
				value: eip.field_ref("public_ip").into(),
				description: Some("The mail box public address".into()),
				sensitive: None,
			})?
			.add_output(
				format!("{}_eip_allocation", self.label),
				terra::Output {
					value: eip.field_ref("id").into(),
					description: Some(
						"The EIP allocation id, ie what EipReverseDns sets the PTR on"
							.into(),
					),
					sensitive: None,
				},
			)?
			.add_output(format!("{}_instance_id", self.label), terra::Output {
				value: instance.field_ref("id").into(),
				description: Some("The mail box instance id".into()),
				sensitive: None,
			})?;
		Ok(())
	}
}

impl StalwartBlock {
	/// The DANE pin, see [`dane`](Self::dane): a `TLSA` whose content is the
	/// parked variable and which exists exactly when that variable is
	/// non-empty, so a fresh stack renders no record and a pinned one renders
	/// exactly one.
	fn emit_tlsa(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		dns: &DnsProvider,
	) -> Result {
		let variable = self.tlsa_variable();
		config.ensure_variable(
			variable.key().to_string(),
			variable.tf_declaration(),
		);
		let (usage, selector, matching) = Self::TLSA_PARAMS;
		let address = dns.emit_tlsa(
			stack,
			config,
			&self.build_label("tlsa"),
			&self.tlsa_record_name(),
			usage,
			selector,
			matching,
			&variable.tf_var_ref(),
		)?;
		let (resource_type, label) = address
			.split_once('.')
			.ok_or_else(|| bevyhow!("malformed record address {address}"))?;
		config.set_count(
			resource_type,
			label,
			format!("${{var.{} == \"\" ? 0 : 1}}", variable.key()),
		)?;
		Ok(())
	}
}

/// The machine config renderers. Everything here lands in user_data, so
/// everything here obeys the rebuild rule; see the type docs.
impl StalwartBlock {
	/// Returns the on-disk `config.json` template.
	///
	/// Stalwart `0.16` expects the [`DataStore`](https://stalw.art/docs/storage/overview)
	/// object alone. The blob store is a registry object written by the
	/// `Bootstrap` claim, while search and in-memory stores use the data store via
	/// `Default`.
	pub(crate) fn data_store_config(&self) -> Value {
		value!({
			"@type": "Sqlite",
			"path": Self::DATABASE_PATH
		})
	}

	/// The blob store as the `Bootstrap` claim declares it, composed here
	/// beside the data store template so the box's file and the provision
	/// payload cannot drift.
	pub fn blob_store_config(&self, stack: &ResolvedStack) -> Result<Value> {
		let none = value!({ "@type": "None" });
		value!({
			"@type": "S3",
			"bucket": stack.resource_name(self.blob_bucket.clone()),
			// no static credential anywhere on this box: the S3 client
			// falls through its chain to the instance profile.
			"accessKey": none.clone(),
			"secretKey": none.clone(),
			"securityToken": none.clone(),
			"sessionToken": none,
			"region": {
				"@type": stack.aws_region()?.to_upper_camel_case()
			}
		})
		.xok()
	}

	/// Returns the boot script at `/usr/local/bin/stalwart-secrets`.
	///
	/// Before every service start it renders the bootstrap admin credential into
	/// `stalwart.env` while the server still needs one, or copies the static
	/// SQLite data-store template into `config.json` after the store is claimed.
	///
	/// The `config.json` existence guard is the commissioning protocol, not
	/// caution: a box with NO file boots in Stalwart's bootstrap mode waiting
	/// for provision's `Bootstrap` claim, and the server writes the first file
	/// itself. Rendering one here on first boot would skip bootstrap mode
	/// entirely and boot a server with an unclaimed, tableless data store.
	///
	/// The SAME guard retires the recovery credential. `STALWART_RECOVERY_ADMIN`
	/// is a password that provisions the whole server and answers on a
	/// plaintext port, and it exists for one reason: to authenticate the claim
	/// on a server that has no accounts yet. The moment a `config.json` exists
	/// there IS an administrator account, so the env file is rewritten without
	/// it and the backdoor dies with the commissioning phase.
	///
	/// `render-store` forces the store render on a box whose disk is fresh but
	/// whose data store is already claimed — a rebuilt instance, where the file
	/// is missing and bootstrap mode is a lie. [`StalwartProvision`] is the one
	/// caller, since only it can tell that state from a genuinely new store.
	///
	fn secrets_script(&self, stack: &ResolvedStack) -> Result<String> {
		let template = r#"#!/bin/bash
# Render the bootstrap credential or the claimed store config at every start.
set -euo pipefail
umask 077
get() { aws ssm get-parameter --region '__REGION__' --name "$1" --with-decryption --query Parameter.Value --output text; }
if [ -f /etc/stalwart/config.json ] || [ "${1:-}" = "render-store" ]; then
	cp /etc/stalwart/config.json.template /etc/stalwart/config.json.next
	mv -f /etc/stalwart/config.json.next /etc/stalwart/config.json
	# the store is claimed, so a real administrator account exists and the
	# recovery credential is a second way in that nothing needs
	: > /etc/stalwart/stalwart.env.next
else
	admin_password="$(get '__ADMIN_SECRET__')"
	printf 'STALWART_RECOVERY_ADMIN=__ADMIN_USER__:%s\n' "$admin_password" > /etc/stalwart/stalwart.env.next
fi
mv -f /etc/stalwart/stalwart.env.next /etc/stalwart/stalwart.env
"#;
		let admin_secret = self.admin_secret_name(stack);
		[
			("__REGION__", stack.aws_region()?.as_str()),
			("__ADMIN_SECRET__", admin_secret.as_str()),
			("__ADMIN_USER__", Self::ADMIN_USER),
		]
		.iter()
		.fold(template.to_string(), |script, (token, value)| {
			script.replace(token, value)
		})
		.trim_end()
		.to_string()
		.xok()
	}

	/// Returns the nightly SQLite backup script at
	/// `/usr/local/bin/stalwart-backup`.
	///
	/// SQLite's online `.backup` command produces a consistent snapshot while
	/// Stalwart continues serving. The script verifies that snapshot, uploads it,
	/// downloads it again, compares the bytes, verifies the downloaded database,
	/// and removes both local copies on every exit.
	fn backup_script(&self, stack: &ResolvedStack) -> Result<String> {
		let template = r#"#!/bin/bash
# Nightly consistent snapshot of the mail database into the archive bucket.
set -euo pipefail
umask 077
database='__DATABASE__'
snapshot="$(mktemp /var/lib/stalwart/backup.XXXXXX.db)"
readback="$(mktemp /var/lib/stalwart/backup-readback.XXXXXX.db)"
trap 'rm -f "$snapshot" "$readback"' EXIT
check_integrity() {
	result="$(sqlite3 "$1" 'PRAGMA integrity_check;')"
	[ "$result" = "ok" ] || {
		echo "SQLite integrity check failed for $1: $result" >&2
		exit 1
	}
}
sqlite3 "$database" ".backup '$snapshot'"
check_integrity "$snapshot"
object="s3://__BUCKET__/__PREFIX__/$(date -u +%Y/%m/%d/%H%M%SZ).db"
aws s3 cp "$snapshot" "$object" --only-show-errors --region '__REGION__'
aws s3 cp "$object" "$readback" --only-show-errors --region '__REGION__'
cmp --silent "$snapshot" "$readback" || {
	echo "S3 read verification differed from the uploaded SQLite snapshot" >&2
	exit 1
}
check_integrity "$readback"
echo "mail database backed up and read-verified at $object ($(stat -c %s "$snapshot") bytes)"
"#;
		let bucket = stack.resource_name(self.backup_bucket.clone());
		[
			("__DATABASE__", Self::DATABASE_PATH),
			("__REGION__", stack.aws_region()?.as_str()),
			("__BUCKET__", bucket.as_str()),
			("__PREFIX__", Self::BACKUP_PREFIX),
		]
		.iter()
		.fold(template.to_string(), |script, (token, value)| {
			script.replace(token, value)
		})
		.trim_end()
		.to_string()
		.xok()
	}

	/// The backup unit and its timer.
	///
	/// `Persistent=true` so a box that was down at the scheduled hour dumps as
	/// soon as it is up rather than skipping the night, and a randomised delay
	/// so several of these never hit the database together. The unit logs where
	/// the mail server does, so a failed dump reaches the same CloudWatch group
	/// `watch` tails rather than only the box's journal.
	fn backup_units(&self) -> (String, String) {
		let service = format!(
			r#"[Unit]
Description=Nightly SQLite snapshot of the mail database into S3
After=network-online.target
RequiresMountsFor=/var/lib/stalwart

[Service]
Type=oneshot
User=stalwart
Group=stalwart
ExecStart=/usr/local/bin/{unit}
StandardOutput=append:{log}
StandardError=append:{log}"#,
			unit = Self::BACKUP_UNIT,
			log = Self::UNIT_LOG
		);
		let timer = format!(
			r#"[Unit]
Description=Nightly mail database backup

[Timer]
OnCalendar={}
RandomizedDelaySec=900
Persistent=true

[Install]
WantedBy=timers.target"#,
			Self::BACKUP_SCHEDULE
		);
		(service, timer)
	}

	/// This box's memory guards: a swapfile, a ceiling on the Stalwart unit, and
	/// a per-minute sampler.
	///
	/// A `t4g.small` is a 2 GB box with no swap, which is the same shape of box
	/// and the same absence of headroom that had `beet.org` OOM-killed on
	/// 2026-09-30. There is no release pointer to name here, so a sample carries
	/// no `deploy=` field.
	fn memory_guards(&self) -> MemoryGuards {
		MemoryGuards::for_ram_mb("stalwart", self.instance_ram_mb())
	}

	/// The USABLE memory of this block's instance type, in MiB: what the
	/// instance reports, not what the type advertises (see
	/// [`MemoryGuards::for_ram_mb`]). An unrecognised type is sized small, so an
	/// unknown box gets the swapfile and the sampler but never a ceiling guessed
	/// above what it has.
	fn instance_ram_mb(&self) -> u64 {
		match self.instance_type.rsplit('.').next().unwrap_or_default() {
			"small" => 1898,
			"medium" => 3824,
			"large" => 7918,
			"xlarge" => 15837,
			_ => 0,
		}
	}

	/// The systemd unit, modeled on the one Stalwart ships: unprivileged user
	/// with `CAP_NET_BIND_SERVICE` for the sub-1024 mail ports, SIGINT for a
	/// clean queue shutdown, secrets re-rendered on every start, and the log
	/// appended where the CloudWatch agent tails it.
	fn systemd_unit(&self) -> String {
		let memory_unit_lines = self.memory_guards().unit_lines();
		format!(
			r#"[Unit]
Description=Stalwart Server
Conflicts=postfix.service sendmail.service exim4.service
After=network-online.target
RequiresMountsFor=/var/lib/stalwart

[Service]
Type=simple
{memory_unit_lines}LimitNOFILE=65536
KillMode=process
KillSignal=SIGINT
Restart=on-failure
RestartSec=5
User=stalwart
Group=stalwart
AmbientCapabilities=CAP_NET_BIND_SERVICE
ExecStartPre=/usr/local/bin/stalwart-secrets
EnvironmentFile=/etc/stalwart/stalwart.env
ExecStart=/usr/local/bin/stalwart --config=/etc/stalwart/config.json
StandardOutput=append:{log}
StandardError=append:{log}

[Install]
WantedBy=multi-user.target"#,
			log = Self::UNIT_LOG
		)
	}

	/// The CloudWatch agent config: tail both log files into the block's
	/// group, the unit's on the `unit` stream and the server's rotated series
	/// on `server`. `-m ec2` credentials come from the instance role; no
	/// config file of secrets exists. `timestamp_format` matches Stalwart's
	/// RFC3339 line prefix so events carry write time (which is why the
	/// tracer is declared without color: an escape sequence ahead of the
	/// timestamp is a line the agent dates at ingestion), and the same prefix
	/// keeps a multi-line backtrace one event.
	///
	/// No `retention_in_days`: the stack's log group owns retention, and an
	/// agent told to manage it calls `logs:DescribeLogGroups`, which the box's
	/// role is never granted.
	fn cloudwatch_config(&self, stack: &ResolvedStack) -> Result<Value> {
		let tail = |file_path: String, stream: &str| {
			value!({
				"file_path": file_path,
				"log_group_name": self.log_group(stack),
				"log_stream_name": stream,
				"timestamp_format": "%Y-%m-%dT%H:%M:%S",
				"timezone": "UTC",
				"multi_line_start_pattern": "{timestamp_format}"
			})
		};
		value!({
			"agent": { "run_as_user": "root", "region": stack.aws_region()? },
			"logs": {
				"logs_collected": {
					"files": {
						"collect_list": [
							tail(Self::UNIT_LOG.to_string(), "unit"),
							tail(Self::server_log_glob(), "server"),
							tail(self.memory_guards().log_path(), "mem"),
						]
					}
				}
			}
		})
		.xok()
	}

	/// The cloud-init stanza that installs the backup script and its units, or
	/// nothing at all when no [`backup_bucket`](Self::backup_bucket) is
	/// declared.
	///
	fn backup_stanza(&self, stack: &ResolvedStack) -> Result<String> {
		if self.backup_bucket.is_empty() {
			return Ok(String::new());
		}
		let script = self.backup_script(stack)?;
		let (service, timer) = self.backup_units();
		format!(
			r#"# the nightly snapshot: the box holds the live database and network path, so
# the backup runs here rather than from whatever machine last deployed
cat > /usr/local/bin/{unit} <<'BACKUP_EOF'
{script}
BACKUP_EOF
chmod 0755 /usr/local/bin/{unit}

cat > /etc/systemd/system/{unit}.service <<'BACKUP_UNIT_EOF'
{service}
BACKUP_UNIT_EOF

cat > /etc/systemd/system/{unit}.timer <<'BACKUP_TIMER_EOF'
{timer}
BACKUP_TIMER_EOF
"#,
			unit = Self::BACKUP_UNIT
		)
		.xok()
	}

	/// The line that starts the backup timer, or nothing when there is none.
	fn backup_enable(&self) -> String {
		match self.backup_bucket.is_empty() {
			true => String::new(),
			false => {
				format!("systemctl enable --now {}.timer", Self::BACKUP_UNIT)
			}
		}
	}

	/// Returns the nightly cold-copy script at
	/// `/usr/local/bin/stalwart-cold-backup`.
	///
	/// Two remotes in one process: the live side answers to the instance
	/// profile and the cold side to the token the apply minted and parked,
	/// which is read out of parameter store into the environment and never
	/// reaches argv or a file.
	/// The newest snapshot is copied, read back from BOTH sides and compared
	/// byte for byte (a hash a store reports is a claim, a byte it serves is a
	/// fact, and egress from the cold side is free), then integrity-checked
	/// as a database; then every blob not already in the cold bucket is
	/// copied across.
	///
	/// Nothing here overwrites and nothing here deletes, which is a property
	/// of the script rather than of the credential: the parked token may do
	/// both. Every copy is `--ignore-existing`, so the bucket is append-only
	/// from this side and the [`R2BucketBlock`] lock is never the thing a
	/// nightly run discovers. A cold object that exists and differs is
	/// then the compare's failure, which names it, rather than a lock
	/// violation on a PUT, which names the api.
	fn cold_script(
		&self,
		stack: &ResolvedStack,
		cold: &R2BucketBlock,
	) -> Result<String> {
		let template = r#"#!/bin/bash
# Nightly copy of the newest database snapshot and every message blob into the
# off-account cold store. Copy, never sync: nothing here deletes, so a mistake
# upstream stops at the archive instead of reaching it.
set -euo pipefail
umask 077
get() { aws ssm get-parameter --region '__REGION__' --name "$1" --with-decryption --query Parameter.Value --output text; }
# the live side answers to the instance profile; the cold side to the bucket's
# own token, read into the environment and never onto argv or a file
export RCLONE_CONFIG=/dev/null
export RCLONE_CONFIG_LIVE_TYPE=s3
export RCLONE_CONFIG_LIVE_PROVIDER=AWS
export RCLONE_CONFIG_LIVE_ENV_AUTH=true
export RCLONE_CONFIG_LIVE_REGION='__REGION__'
export RCLONE_CONFIG_COLD_TYPE=s3
export RCLONE_CONFIG_COLD_PROVIDER=Cloudflare
export RCLONE_CONFIG_COLD_ENDPOINT='__ENDPOINT__'
export RCLONE_CONFIG_COLD_NO_CHECK_BUCKET=true
RCLONE_CONFIG_COLD_ACCESS_KEY_ID="$(get '__ACCESS_KEY_SECRET__')" || {
	echo "no cold credential at __ACCESS_KEY_SECRET__: __UNPARKED__" >&2
	exit 1
}
RCLONE_CONFIG_COLD_SECRET_ACCESS_KEY="$(get '__SECRET_KEY_SECRET__')" || {
	echo "no cold credential at __SECRET_KEY_SECRET__: __UNPARKED__" >&2
	exit 1
}
export RCLONE_CONFIG_COLD_ACCESS_KEY_ID RCLONE_CONFIG_COLD_SECRET_ACCESS_KEY
expected="$(mktemp /var/lib/stalwart/cold-expected.XXXXXX.db)"
readback="$(mktemp /var/lib/stalwart/cold-readback.XXXXXX.db)"
trap 'rm -f "$expected" "$readback"' EXIT
# the newest snapshot by name: the keys are date-ordered and only the backup
# timer writes them
newest="$(rclone lsf --files-only --recursive --include '*.db' 'live:__BACKUP_BUCKET__/__PREFIX__' | sort | tail -n 1)"
[ -n "$newest" ] || {
	echo "no snapshot under s3://__BACKUP_BUCKET__/__PREFIX__ to copy: the backup timer is what writes one" >&2
	exit 1
}
# `--ignore-existing` so this side only ever appends: a snapshot already there
# is read back and compared below like any other, never written over
rclone copyto --ignore-existing "live:__BACKUP_BUCKET__/__PREFIX__/$newest" "cold:__COLD_BUCKET__/__PREFIX__/$newest"
rclone copyto "live:__BACKUP_BUCKET__/__PREFIX__/$newest" "$expected"
rclone copyto "cold:__COLD_BUCKET__/__PREFIX__/$newest" "$readback"
cmp --silent "$expected" "$readback" || {
	echo "cold read verification differed from the live snapshot __PREFIX__/$newest" >&2
	exit 1
}
result="$(sqlite3 "$readback" 'PRAGMA integrity_check;')"
[ "$result" = "ok" ] || {
	echo "SQLite integrity check failed for the cold copy of __PREFIX__/$newest: $result" >&2
	exit 1
}
# every blob not already there, and never an overwrite or a delete: blobs are
# hash-keyed, so an object that exists at a key IS the object
rclone copy --ignore-existing --fast-list --transfers 8 --checkers 16 'live:__BLOB_BUCKET__' 'cold:__COLD_BUCKET__/__BLOBS_PREFIX__'
echo "cold copy: __PREFIX__/$newest read-verified in __COLD_BUCKET__ ($(stat -c %s "$readback") bytes), blobs $(rclone size 'cold:__COLD_BUCKET__/__BLOBS_PREFIX__' | tr '\n' ' ')"
"#;
		let backup_bucket = stack.resource_name(self.backup_bucket.clone());
		let blob_bucket = stack.resource_name(self.blob_bucket.clone());
		let cold_bucket = cold.bucket_name(stack);
		let endpoint = cold.endpoint(stack)?;
		let access_key = stack.secret_path(&cold.access_key_secret());
		let secret_key = stack.secret_path(&cold.secret_key_secret());
		[
			("__REGION__", stack.aws_region()?.as_str()),
			("__ENDPOINT__", endpoint.as_str()),
			("__ACCESS_KEY_SECRET__", access_key.as_str()),
			("__SECRET_KEY_SECRET__", secret_key.as_str()),
			("__UNPARKED__", R2BucketBlock::UNPARKED),
			("__BACKUP_BUCKET__", backup_bucket.as_str()),
			("__BLOB_BUCKET__", blob_bucket.as_str()),
			("__COLD_BUCKET__", cold_bucket.as_str()),
			("__PREFIX__", Self::BACKUP_PREFIX),
			("__BLOBS_PREFIX__", Self::COLD_BLOBS_PREFIX),
		]
		.iter()
		.fold(template.to_string(), |script, (token, value)| {
			script.replace(token, value)
		})
		.trim_end()
		.to_string()
		.xok()
	}

	/// The cold-copy unit and its timer, in the backup pair's shape, ordered
	/// after the backup unit so a night where both fire runs them in turn.
	fn cold_units(&self) -> (String, String) {
		let service = format!(
			r#"[Unit]
Description=Nightly cold copy of the mail snapshot and blobs into the off-account store
After=network-online.target {backup}.service
RequiresMountsFor=/var/lib/stalwart

[Service]
Type=oneshot
User=stalwart
Group=stalwart
ExecStart=/usr/local/bin/{unit}
StandardOutput=append:{log}
StandardError=append:{log}"#,
			backup = Self::BACKUP_UNIT,
			unit = Self::COLD_UNIT,
			log = Self::UNIT_LOG
		);
		let timer = format!(
			r#"[Unit]
Description=Nightly cold copy of the mail backups

[Timer]
OnCalendar={}
RandomizedDelaySec=900
Persistent=true

[Install]
WantedBy=timers.target"#,
			Self::COLD_SCHEDULE
		);
		(service, timer)
	}

	/// The cloud-init lines that install the pinned copier, or nothing when
	/// no cold store is declared. Checksummed like the server tarball: a
	/// package GitHub did not serve at pin time never reaches `dnf`.
	fn cold_install(&self, cold: Option<&R2BucketBlock>) -> String {
		if cold.is_none() {
			return String::new();
		}
		format!(
			r#"# the copier for the cold store, pinned and checksummed like the server
curl -sSLf --retry 5 --retry-all-errors --retry-delay 5 'https://github.com/rclone/rclone/releases/download/v{version}/{rpm}' -o /tmp/rclone.rpm
echo '{sha256}  /tmp/rclone.rpm' | sha256sum -c -
dnf install -y /tmp/rclone.rpm
rm /tmp/rclone.rpm
"#,
			version = Self::RCLONE_VERSION,
			rpm = Self::RCLONE_RPM,
			sha256 = Self::RCLONE_SHA256,
		)
	}

	/// The cloud-init stanza that installs the cold-copy script and its
	/// units, or nothing at all when no cold store is declared.
	fn cold_stanza(
		&self,
		stack: &ResolvedStack,
		cold: Option<&R2BucketBlock>,
	) -> Result<String> {
		let Some(cold) = cold else {
			return Ok(String::new());
		};
		let script = self.cold_script(stack, cold)?;
		let (service, timer) = self.cold_units();
		let unit = Self::COLD_UNIT;
		format!(
			r#"# the cold copy: the box already holds the live credential and the
# network path, so the off-account push runs here beside the snapshot
cat > /usr/local/bin/{unit} <<'COLD_EOF'
{script}
COLD_EOF
chmod 0755 /usr/local/bin/{unit}

cat > /etc/systemd/system/{unit}.service <<'COLD_UNIT_EOF'
{service}
COLD_UNIT_EOF

cat > /etc/systemd/system/{unit}.timer <<'COLD_TIMER_EOF'
{timer}
COLD_TIMER_EOF
"#
		)
		.xok()
	}

	/// The line that starts the cold timer, or nothing when there is none.
	fn cold_enable(&self, cold: Option<&R2BucketBlock>) -> String {
		match cold {
			None => String::new(),
			Some(_) => {
				format!("systemctl enable --now {}.timer", Self::COLD_UNIT)
			}
		}
	}

	/// The cloud-init script, ie the machine's identity. Installs the pinned
	/// release (refusing a tarball that fails the pinned checksum), the store
	/// config template, the secrets renderer, the unit and the log agent; then
	/// renders secrets once and starts the service. The first boot comes up in
	/// Stalwart's bootstrap mode, serving management only, until
	/// `StalwartProvision` applies the declarative config.
	fn build_user_data(
		&self,
		stack: &ResolvedStack,
		cold: Option<&R2BucketBlock>,
	) -> Result<SmolStr> {
		let hostname = &self.hostname;
		let ssh_trust = self.ssh_host().trust_stanza(stack)?;
		let version = Self::STALWART_VERSION;
		let tarball = Self::STALWART_TARBALL;
		let sha256 = Self::STALWART_SHA256;
		// keys sorted, as every json the user data carries: the user data is
		// the box's identity, so its text must not follow build order
		let store_template = self
			.data_store_config()
			.xtap(Value::sort_maps)
			.to_json_pretty();
		let secrets_script = self.secrets_script(stack)?;
		let unit = self.systemd_unit();
		let guards = self.memory_guards();
		let memory_setup = guards.setup_script();
		let cloudwatch = self
			.cloudwatch_config(stack)?
			.xtap(Value::sort_maps)
			.to_json_pretty();
		let backup = self.backup_stanza(stack)?;
		let backup_enable = self.backup_enable();
		let cold_install = self.cold_install(cold);
		let cold_stanza = self.cold_stanza(stack, cold)?;
		let cold_enable = self.cold_enable(cold);
		let data_mount = Self::DATA_MOUNT;
		let log_dir = Self::LOG_DIR;

		let script = format!(
			r#"#!/bin/bash
set -euo pipefail

# the box's own name, ie what its SMTP banner and HELO identify as
hostnamectl set-hostname '{hostname}'
{ssh_trust}
# Terraform may attach the data volume after cloud-init starts. Nitro exposes an
# EBS attachment by its volume id, not reliably by the requested /dev/sdf name,
# so wait for that exact by-id path and never risk formatting another disk.
dnf install -y e2fsprogs sqlite
data_volume_id='__DATA_VOLUME_ID__'
data_device="/dev/disk/by-id/nvme-Amazon_Elastic_Block_Store_${{data_volume_id//-/}}"
udevadm settle || true
for attempt in $(seq 1 300); do
	[ -b "$data_device" ] && break
	sleep 2
done
if [ ! -b "$data_device" ]; then
	echo "timed out waiting for Stalwart data volume $data_volume_id" >&2
	exit 1
fi

# A blank volume is first-deploy state; any known ext4 volume is persistent state.
# Refuse every other filesystem rather than turning a detection problem into loss.
# `blkid` exits 2 for "nothing found", ie a genuinely blank device; every other
# non-zero status is a failure to LOOK, which must never reach mkfs.
set +e
data_fs_type="$(blkid -s TYPE -o value "$data_device")"
data_fs_status=$?
set -e
if [ "$data_fs_status" -ne 0 ] && [ "$data_fs_status" -ne 2 ]; then
	echo "could not read the filesystem of Stalwart data volume $data_volume_id (blkid exit $data_fs_status)" >&2
	exit 1
fi
if [ -z "$data_fs_type" ]; then
	mkfs.ext4 -L stalwart-data "$data_device"
elif [ "$data_fs_type" != ext4 ]; then
	echo "Stalwart data volume $data_volume_id has unexpected filesystem $data_fs_type" >&2
	exit 1
fi
data_uuid="$(blkid -s UUID -o value "$data_device")"
if [ -z "$data_uuid" ]; then
	echo "Stalwart data volume $data_volume_id has no filesystem UUID" >&2
	exit 1
fi
mkdir -p '{data_mount}'
fstab_line="UUID=$data_uuid {data_mount} ext4 defaults,nofail,x-systemd.device-timeout=5min 0 2"
if grep -Eq '[[:space:]]{data_mount}[[:space:]]' /etc/fstab; then
	grep -qF "$fstab_line" /etc/fstab || {{
		echo "{data_mount} already has a different fstab entry" >&2
		exit 1
	}}
else
	printf '%s\n' "$fstab_line" >> /etc/fstab
fi
mountpoint -q '{data_mount}' || mount '{data_mount}'
findmnt -rn -S "UUID=$data_uuid" -T '{data_mount}' >/dev/null || {{
	echo "{data_mount} is not mounted from Stalwart data volume $data_volume_id" >&2
	exit 1
}}

# the service account and Stalwart's FHS layout
id stalwart >/dev/null 2>&1 || useradd --system --home {data_mount} --no-create-home --shell /usr/sbin/nologin stalwart
mkdir -p /etc/stalwart {data_mount} {log_dir}
chown -R stalwart:stalwart /etc/stalwart {data_mount} {log_dir}


# the pinned release: a tarball that does not hash to the pinned digest never
# reaches the disk, and the boot fails loudly instead. Retries cover a transient
# mid-transfer reset, which would otherwise dead-end the whole first boot: this
# script runs once per instance, so a flaky download costs a machine rebuild.
curl -sSLf --retry 5 --retry-all-errors --retry-delay 5 'https://github.com/stalwartlabs/stalwart/releases/download/v{version}/{tarball}' -o /tmp/stalwart.tar.gz
echo '{sha256}  /tmp/stalwart.tar.gz' | sha256sum -c -
tar -xzf /tmp/stalwart.tar.gz -C /usr/local/bin stalwart
chmod 0755 /usr/local/bin/stalwart
rm /tmp/stalwart.tar.gz

# the data store config as a TEMPLATE, never the file itself: config.json's
# absence is what puts the first boot in bootstrap mode, the server writes the
# real file when provision claims it, and every later start copies this static
# SQLite template back into place
cat > /etc/stalwart/config.json.template <<'CONFIG_EOF'
{store_template}
CONFIG_EOF
chown stalwart:stalwart /etc/stalwart/config.json.template

cat > /usr/local/bin/stalwart-secrets <<'SECRETS_EOF'
{secrets_script}
SECRETS_EOF
chmod 0755 /usr/local/bin/stalwart-secrets

{memory_setup}
cat > /etc/systemd/system/stalwart.service <<'UNIT_EOF'
{unit}
UNIT_EOF


# log forwarding into the block's own group, credentials from the instance role
dnf install -y amazon-cloudwatch-agent
cat > /opt/aws/amazon-cloudwatch-agent/etc/amazon-cloudwatch-agent.json <<'CW_EOF'
{cloudwatch}
CW_EOF
/opt/aws/amazon-cloudwatch-agent/bin/amazon-cloudwatch-agent-ctl -a fetch-config -m ec2 -s -c file:/opt/aws/amazon-cloudwatch-agent/etc/amazon-cloudwatch-agent.json

{backup}
{cold_install}
{cold_stanza}
# secrets rendered before the first start, and by ExecStartPre on every later
# one, so a roll is a restart rather than a rebuild
sudo -u stalwart /usr/local/bin/stalwart-secrets
systemctl daemon-reload
systemctl enable --now stalwart
{backup_enable}
{cold_enable}
"#
		);

		// terraform reads user_data as a string, so every literal `${..}` must
		// escape to `$${..}` BEFORE the deliberate terraform refs land.
		let script = script.replace("${", "$${");
		let script =
			script.replace("__DATA_VOLUME_ID__", &self.data_volume_id(stack));
		SshAuthority::interpolate(&script).xmap(SmolStr::from).xok()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The mail box as the plan declares it: label `mail`, metadata on its data
	/// volume and blobs in `mail-blobs`.
	fn mail_box() -> StalwartBlock {
		StalwartBlock::new("mail", "mail.beetmash.com")
			.with_blob_bucket("mail-blobs")
	}

	/// The blocks the box is deployed beside, whose grants it lowers.
	fn siblings() -> (VpcBlock, S3BucketBlock) {
		(
			VpcBlock::new("net"),
			// the mail blob store is the record, so it is versioned exactly
			// as the live declaration is
			S3BucketBlock::new("mail-blobs")
				.with_runtime_write(true)
				.with_object_versioning(true),
		)
	}

	/// Spawn `block` beside its [`siblings`], related to its network and serving
	/// one SES-relayed domain.
	fn spawn_stack(block: StalwartBlock, parent: &mut ChildSpawner) {
		spawn_relayed(block, RelayMode::Ses(SesRelay::default()), parent);
	}

	/// [`spawn_stack`] with the served domain relayed through `relay`, ie what
	/// decides whether the box declares a SES sending identity at all.
	fn spawn_relayed(
		block: StalwartBlock,
		relay: RelayMode,
		parent: &mut ChildSpawner,
	) {
		let (network, blobs) = siblings();
		let vpc = parent.spawn(network).id();
		parent.spawn((block, VpcRef(vpc)));
		parent.spawn(blobs);
		relay.insert(
			&mut parent.spawn(
				MailDomainBlock::new(
					"stalwart.beetmash.com",
					"mail.beetmash.com",
				)
				.with_records(MailRecords::None),
			),
		);
	}

	/// The config the whole set emits with its domain relayed through `relay`.
	fn build_config_relayed(
		block: &StalwartBlock,
		relay: RelayMode,
	) -> terra::Config {
		let block = block.clone();
		let (scope, _dir) =
			RenderScope::test_render_stack(sydney_stack(), |parent| {
				spawn_relayed(block, relay, parent);
			});
		scope.finish().unwrap().2
	}

	/// The Sydney stack every test renders against, zoned for `beetmash.com`
	/// with the account the box's cold store names.
	fn sydney_stack() -> (Stack, AwsRegion, CloudflareZone, CloudflareAccount) {
		sydney_stage("dev")
	}

	/// [`sydney_stack`] deployed to `stage`.
	fn sydney_stage(
		stage: &str,
	) -> (Stack, AwsRegion, CloudflareZone, CloudflareAccount) {
		(
			Stack::new(stack_name!("beet-infra"))
				.with_stage(StageName::parse(stage).unwrap()),
			AwsRegion::new(aws::region::AP_SOUTHEAST_2),
			CloudflareZone::new("beetmash.com", Stack::TEST_ZONE_ID),
			CloudflareAccount::new("acct123"),
		)
	}

	/// The resolved Sydney stack a script or a config template renders
	/// against outside a world, with the zone and the account the box's cold
	/// store names.
	fn sydney_resolved() -> (ResolvedStack, Deployment, TempDir) {
		let (stack, deployment, dir) = ResolvedStack::default_local();
		(
			stack
				.with_aws_region(aws::region::AP_SOUTHEAST_2)
				.with_cloudflare_zone(CloudflareZone::new(
					"beetmash.com",
					Stack::TEST_ZONE_ID,
				))
				.with_cloudflare_account(CloudflareAccount::new("acct123")),
			deployment,
			dir,
		)
	}

	/// The config the whole set emits against `stack`.
	fn build_config_at(
		block: &StalwartBlock,
		stack: impl Bundle,
	) -> (ResolvedStack, Deployment, terra::Config) {
		let block = block.clone();
		let (scope, _dir) = RenderScope::test_render_stack(stack, |parent| {
			spawn_stack(block, parent);
		});
		scope.finish().unwrap()
	}

	/// The config the whole set emits against a Sydney development stack.
	fn build_config(
		block: &StalwartBlock,
	) -> (ResolvedStack, Deployment, terra::Config) {
		build_config_at(block, sydney_stack())
	}

	/// The rendered user_data, ie the machine identity, with no cold store.
	fn user_data(block: &StalwartBlock) -> String {
		user_data_cold(block, None)
	}

	/// The mail box degrades rather than being killed, and leaves a reading
	/// behind either way.
	///
	/// A `t4g.small` is a 2 GB box with no swap: the same shape of box, and the
	/// same absence of headroom, that had `beet.org` OOM-killed on 2026-09-30.
	/// It carries the same three guards, sized for its own memory by
	/// [`MemoryGuards`], and its samples ride the agent beside the logs they
	/// explain. Stalwart is not a beet release, so a sample names no deploy.
	#[beet_core::test]
	fn the_mail_box_degrades_rather_than_being_killed() {
		let script = user_data_cold(
			&StalwartBlock::new("mail", "mail.beetmash.com"),
			None,
		);
		let script = script.as_str();
		// a spike has somewhere to go, and the sampler records the fall
		script
			.xpect_contains("mkswap /swapfile")
			.xpect_contains("stalwart-mem.timer")
			// the ceiling is sized for THIS box, not copied from another
			.xpect_contains("MemoryMax=1200M")
			.xpect_contains("MemoryHigh=800M")
			// and the unit it caps is Stalwart's, not beet's
			.xpect_contains("systemctl show stalwart -p MainPID")
			// nothing in it can abort the boot
			.xpect_contains("setup_memory || echo");
		// installed BEFORE the unit it caps, so Stalwart has swap from its first
		// second rather than from whenever cloud-init reaches the tail
		let (swap, unit) = (
			script.find("mkswap").unwrap(),
			script.find("/etc/systemd/system/stalwart.service").unwrap(),
		);
		swap.xpect_less_than(unit);
	}

	/// The rendered user_data beside the cold store it copies into.
	fn user_data_cold(
		block: &StalwartBlock,
		cold: Option<&R2BucketBlock>,
	) -> String {
		let (stack, _deployment, _dir) = sydney_resolved();
		block.build_user_data(&stack, cold).unwrap().to_string()
	}

	/// The cold store the plan declares beside the box.
	fn cold_store() -> R2BucketBlock {
		R2BucketBlock::new("cold-backups")
			.with_location("weur")
			.with_retain_days(30)
	}

	/// The box with both copies declared: a snapshot archive and the cold
	/// store the snapshot and the blobs are pushed to.
	fn cold_box() -> StalwartBlock {
		mail_box()
			.with_backup_bucket("archive")
			.with_cold_bucket("cold-backups")
	}

	/// The sole resource of `resource_type` in the rendered config.
	fn resource(config: &terra::Config, resource_type: &str) -> Value {
		config.to_json()["resource"][resource_type]
			.as_map()
			.unwrap()
			.values()
			.next()
			.unwrap()
			.clone()
	}

	/// The sole `aws_instance` in the rendered config.
	fn instance(config: &terra::Config) -> Value {
		resource(config, "aws_instance")
	}

	/// The script the instance boots, read out of the local its
	/// `user_data_base64` gzips.
	fn rendered_user_data(config: &terra::Config) -> String {
		let local = instance(config)["user_data_base64"]
			.as_str()
			.unwrap()
			.trim_start_matches("${base64gzip(local.")
			.trim_end_matches(")}")
			.to_string();
		config.to_json()["locals"][local.as_str()]
			.as_str()
			.unwrap()
			.to_string()
	}

	/// EC2 refuses user_data over 16 KiB before encoding, which the script
	/// outgrew, so the instance boots it gzipped out of a local: the plain
	/// `user_data` is never set, and the local still holds the volume ref.
	#[beet_core::test]
	fn user_data_rides_gzipped() {
		let (stack, _deployment, config) = build_config(&mail_box());
		let instance = instance(&config);
		instance["user_data"].is_null().xpect_true();
		instance["user_data_base64"]
			.as_str()
			.unwrap()
			.xpect_starts_with("${base64gzip(local.");
		rendered_user_data(&config)
			.xpect_starts_with("#!/bin/bash")
			.xpect_contains(&mail_box().data_volume_id(&stack));
	}

	/// A code-only deploy renders the identical config, so terraform plans no
	/// change and nothing rebuilds: the box's identity carries no deploy id,
	/// and every per-deploy value lives in SSM or in the database.
	#[beet_core::test]
	fn code_only_deploy_renders_one_box() {
		let (deployment, _dir) = Deployment::default_local();
		let second = deployment.clone().with_deploy_id(uuid_ext::now_v7());
		// [`RenderScope::test_render_stack`] mints its own deployment, so this
		// render seeds the schedule with the caller's directly
		let render = |deployment: &Deployment| {
			let mut world = InfraPlugin.into_world();
			world.insert_resource(deployment.clone());
			world.init_resource::<RuntimeConfig>();
			let root = world
				.spawn(sydney_stack())
				.with_children(|parent| {
					spawn_stack(mail_box(), parent);
				})
				.id();
			RenderScope::render(&mut world, root)
				.unwrap()
				.finish()
				.unwrap()
				.2
				.to_json_string()
		};
		render(&deployment).xpect_eq(render(&second));
		user_data(&mail_box())
			.as_str()
			.xnot()
			.xpect_contains(&deployment.deploy_id().to_string());
	}

	/// The box layer stands the box up with its volume and its address and no
	/// record naming it, so a store is restored before any mail can arrive.
	#[beet_core::test]
	fn the_box_layer_names_no_record() {
		let (_, _, config) = build_config(&mail_box());
		config
			.layer_targets(StalwartBlock::BOX_LAYER)
			.unwrap()
			.join("\n")
			.xpect_contains("aws_volume_attachment.")
			.xpect_contains("aws_eip_association.")
			.xnot()
			.xpect_contains("cloudflare_dns_record");
	}

	/// The rebuild rule is a terraform setting, not a convention: an edited
	/// user_data REPLACES the instance rather than mutating a live MTA.
	#[beet_core::test]
	fn machine_config_change_replaces_the_instance() {
		let (_stack, _deployment, config) = build_config(&mail_box());
		instance(&config)["user_data_replace_on_change"]
			.as_bool()
			.unwrap()
			.xpect_true();
		// ..and a changed hostname IS a changed machine
		user_data(&mail_box()).xpect_not_eq(user_data(
			&StalwartBlock::new("mail", "mx.beetmash.com")
				.with_blob_bucket("mail-blobs"),
		));
	}

	/// The install is pinned twice: the exact release in the url, and the
	/// digest the downloaded bytes must hash to. `sha256sum -c` failing aborts
	/// the boot under `set -e`, so a tampered or moved tarball is a dead box
	/// rather than a mystery MTA.
	#[beet_core::test]
	fn checksum_gates_the_install() {
		user_data(&mail_box())
			.as_str()
			.xpect_contains(&format!(
				"releases/download/v{}/{}",
				StalwartBlock::STALWART_VERSION,
				StalwartBlock::STALWART_TARBALL
			))
			.xpect_contains(&format!(
				"echo '{}  /tmp/stalwart.tar.gz' | sha256sum -c -",
				StalwartBlock::STALWART_SHA256
			));
	}

	/// No secret exists in machine config or transits it: the only terraform
	/// interpolations in rendered user_data are the data volume ID and the
	/// ssh user authority's PUBLIC half, while the script holds the bootstrap
	/// admin's and the host key's SSM parameter names, never their values.
	/// The SES SMTP secret appears only as the `aws_ssm_parameter` resource's
	/// interpolation, which is state-bound, never user_data-bound.
	#[beet_core::test]
	fn no_secret_material_in_machine_config() {
		let block = mail_box();
		let script = user_data(&block);
		let (stack, _deployment, _dir) = ResolvedStack::default_local();
		let volume = block
			.data_volume_id(&stack)
			.trim_end_matches('}')
			.to_string();
		script
			.match_indices("${")
			.filter(|(index, _)| !script[..*index].ends_with('$'))
			.map(|(index, _)| {
				script[index..].split('}').next().unwrap().to_string()
			})
			.collect::<Vec<_>>()
			.xpect_eq(vec!["${var.ssh_user_ca".to_string(), volume]);
		script
			.as_str()
			.xnot()
			.xpect_contains("ses_smtp_password_v4")
			.xnot()
			.xpect_contains("aws_iam_access_key")
			.xnot()
			.xpect_contains("AWS_ACCESS_KEY")
			.xnot()
			.xpect_contains("AWS_SECRET");
	}

	/// The boot script reads only the bootstrap admin password `EnsureSecret`
	/// creates. SQLite has no database credential to fetch or expose.
	#[beet_core::test]
	fn boot_reads_only_the_bootstrap_admin_parameter() {
		let block = mail_box();
		let (stack, _deployment, _dir) = sydney_resolved();
		user_data(&block)
			.as_str()
			.xpect_contains(&format!(
				"get '{}'",
				block.admin_secret_name(&stack)
			))
			.xnot()
			.xpect_contains("db-password")
			.xpect_contains("--with-decryption")
			.xpect_contains("STALWART_RECOVERY_ADMIN=admin:");
		block
			.admin_secret_name(&stack)
			.as_str()
			.xpect_eq("/beet-infra/dev/mail-admin-password");
	}

	/// The SES SMTP credential is derived by terraform and parked in
	/// SecureString parameters under the same stack prefix, named by the same
	/// methods provision will read them through; the password value is the
	/// access key's `ses_smtp_password_v4` and exists nowhere else.
	#[beet_core::test]
	fn ses_smtp_credential_is_terraform_derived() {
		let block = mail_box();
		let (stack, _deployment, config) = build_config(&block);
		let params = config.to_json()["resource"]["aws_ssm_parameter"]
			.as_map()
			.unwrap()
			.values()
			.cloned()
			.collect::<Vec<_>>();
		params.len().xpect_eq(2);
		let value_of = |name: &str| {
			params
				.iter()
				.find(|param| param["name"] == Value::from(name))
				.unwrap()
				.clone()
		};
		let user = value_of(&block.ses_smtp_user_secret_name(&stack));
		let password = value_of(&block.ses_smtp_password_secret_name(&stack));
		user["type"].as_str().unwrap().xpect_eq("SecureString");
		password["type"].as_str().unwrap().xpect_eq("SecureString");
		password["value"]
			.as_str()
			.unwrap()
			.xpect_contains(".ses_smtp_password_v4}");
		// both roll by replacing the access key, and say so
		for param in [&user, &password] {
			SecretMeta::parse_description(
				param["description"].as_str().unwrap(),
			)
			.roll
			.unwrap()
			.to_string()
			.xpect_starts_with("replace:aws_iam_access_key.");
		}
		// the sending user may send raw mail, and do nothing else
		let policy = config.to_json()["resource"]["aws_iam_user_policy"]
			.as_map()
			.unwrap()
			.values()
			.next()
			.unwrap()["policy"]
			.as_str()
			.unwrap()
			.to_string();
		policy
			.as_str()
			.xpect_contains("ses:SendRawEmail")
			.xnot()
			.xpect_contains("ses:*");
	}

	/// The SES sending identity exists exactly while some domain relays through
	/// SES: an IAM user holding a static credential is the one thing in this
	/// stack that exists only because a provider's protocol demands it, so a
	/// stack that relays through comail or delivers directly holds no static
	/// credential at all.
	#[beet_core::test]
	fn no_ses_domain_means_no_ses_sender() {
		for relay in
			[RelayMode::None, RelayMode::Comail(ComailRelay::default())]
		{
			build_config_relayed(&mail_box(), relay)
				.to_json_string()
				.as_str()
				.xnot()
				.xpect_contains("aws_iam_user")
				.xnot()
				.xpect_contains("aws_iam_access_key")
				.xnot()
				.xpect_contains("ses-smtp-user");
		}
		// ..and the box is still a box: the instance and its role are not the
		// relay's to take away
		build_config_relayed(&mail_box(), RelayMode::None)
			.to_json_string()
			.as_str()
			.xpect_contains("aws_instance")
			.xpect_contains("aws_iam_role");
	}

	/// The firewall is the port list and nothing else: one tcp ingress per
	/// mail service, one allow-all egress, and no management port. Bootstrap
	/// mode's 8080 is reached through the SSH port, never the internet.
	#[beet_core::test]
	fn firewall_is_exactly_the_port_list() {
		let (_stack, _deployment, config) = build_config(&mail_box());
		let rules = config.to_json()["resource"]["aws_security_group_rule"]
			.as_map()
			.unwrap()
			.values()
			.cloned()
			.collect::<Vec<_>>();
		let mut ingress = rules
			.iter()
			.filter(|rule| rule["type"].as_str().ok() == Some("ingress"))
			// the box's public rules, not the database's group-sourced one
			.filter(|rule| {
				rule["cidr_blocks"][0].as_str().ok() == Some("0.0.0.0/0")
			})
			.map(|rule| rule["from_port"].as_i64().unwrap())
			.collect::<Vec<_>>();
		ingress.sort();
		ingress.xpect_eq(vec![22, 25, 443, 465, 587, 993]);
		let egress = rules
			.iter()
			.filter(|rule| rule["type"].as_str().ok() == Some("egress"))
			.collect::<Vec<_>>();
		egress.len().xpect_eq(1);
		egress[0]["protocol"].as_str().unwrap().xpect_eq("-1");
		config
			.to_json_string()
			.as_str()
			.xnot()
			.xpect_contains("8080");
	}

	/// IMDSv2 required, encrypted gp3 root at the declared size, Graviton
	/// sizing, and the arm64 AMI pointer: the hardware half of the security
	/// practices list, pinned.
	#[beet_core::test]
	fn instance_hardening_is_not_default() {
		let (_stack, _deployment, config) = build_config(&mail_box());
		let instance = instance(&config);
		instance["metadata_options"][0]["http_tokens"]
			.as_str()
			.unwrap()
			.xpect_eq("required");
		let root = &instance["root_block_device"][0];
		root["encrypted"].as_bool().unwrap().xpect_true();
		root["volume_type"].as_str().unwrap().xpect_eq("gp3");
		root["volume_size"].as_i64().unwrap().xpect_eq(30);
		instance["instance_type"]
			.as_str()
			.unwrap()
			.xpect_eq("t4g.small");
		// the AMI rides the public AL2023 arm64 pointer, resolved per apply
		instance["ami"]
			.as_str()
			.unwrap()
			.xpect_contains("${data.aws_ssm_parameter.");
		config.to_json()["data"]["aws_ssm_parameter"]
			.as_map()
			.unwrap()
			.values()
			.next()
			.unwrap()["name"]
			.as_str()
			.unwrap()
			.xpect_eq(StalwartBlock::AMI_PARAMETER)
			.xpect_contains("al2023")
			.xpect_contains("arm64");
	}

	/// Production protects the persistent data volume and takes a final snapshot,
	/// while the attachment remains replaceable with the cattle box.
	#[beet_core::test]
	fn production_data_volume_and_replaceable_attachment_are_protected() {
		let (stack, _deployment, config) =
			build_config_at(&mail_box(), sydney_stage("prod"));
		let volume = resource(&config, "aws_ebs_volume");
		// the subnet's zone by reference, never a second literal: a volume in a
		// zone the box is not in is an attachment that fails at apply
		volume["availability_zone"].as_str().unwrap().xpect_eq(
			VpcBlock::new("net").subnet_availability_zone(
				&stack,
				SubnetTier::Public,
				"a",
			),
		);
		volume["encrypted"].as_bool().unwrap().xpect_true();
		volume["final_snapshot"].as_bool().unwrap().xpect_true();
		volume["type"].as_str().unwrap().xpect_eq("gp3");
		volume["size"].as_i64().unwrap().xpect_eq(20);
		volume["lifecycle"]["prevent_destroy"]
			.as_bool()
			.unwrap()
			.xpect_true();
		volume["tags"]["Name"]
			.as_str()
			.unwrap()
			.xpect_eq("mail--data");
		volume["tags"]["Project"]
			.as_str()
			.unwrap()
			.xpect_eq("beet-infra");

		let attachment = resource(&config, "aws_volume_attachment");
		attachment["device_name"]
			.as_str()
			.unwrap()
			.xpect_eq(StalwartBlock::DATA_DEVICE_NAME);
		attachment["stop_instance_before_detaching"]
			.as_bool()
			.unwrap()
			.xpect_true();
		attachment["volume_id"]
			.as_str()
			.unwrap()
			.xpect_eq(mail_box().data_volume_id(&stack));
		attachment["lifecycle"]["replace_triggered_by"][0]
			.as_str()
			.unwrap()
			.xpect_contains("aws_instance")
			.xpect_contains(".id");
	}

	/// The box admits its stack's ssh authority and no device: no key pair
	/// for EC2 to install, the user authority read into `user_data` as a
	/// content variable, and a grant on exactly the host key and certificate
	/// its sshd fetches at first boot, before anything else it installs.
	#[beet_core::test]
	fn trusts_only_its_ssh_authority() {
		let (stack, _deployment, config) = build_config(&mail_box());
		let json = config.to_json();
		json["resource"]["aws_key_pair"].is_null().xpect_true();
		instance(&config)["key_name"].is_null().xpect_true();
		json["variable"]["ssh_user_ca"]["default"]
			.is_null()
			.xpect_true();
		let script = rendered_user_data(&config);
		script
			.as_str()
			.xpect_contains("<<'SSH_CA_EOF'\n${var.ssh_user_ca}\nSSH_CA_EOF")
			.xpect_contains("AuthorizedKeysFile none");
		script
			.find("TrustedUserCAKeys")
			.unwrap()
			.xpect_less_than(script.find("dnf install").unwrap());
		runtime_statements(&config)
			.into_iter()
			.find(|statement| {
				statement["Sid"].as_str().ok() == Some("StackSecrets")
			})
			.unwrap()["Resource"]
			.xpect_eq(Value::new_list(
				mail_box().ssh_host().parameter_names(&stack).map(|name| {
					format!("arn:aws:ssm:ap-southeast-2:*:parameter{name}")
				}),
			));
		// the box boots reading those at once, so its profile waits on the
		// policy: a policy refused at the apply leaves the running box alone
		resource(&config, "aws_iam_instance_profile")["depends_on"][0]
			.as_str()
			.unwrap()
			.xpect_starts_with("aws_iam_role_policy.");
	}

	/// Every statement of the box's runtime policy.
	fn runtime_statements(config: &terra::Config) -> Vec<Value> {
		let policy = resource(config, "aws_iam_role_policy")["policy"]
			.as_str()
			.unwrap()
			.to_string();
		Value::parse_json(&policy).unwrap()["Statement"]
			.as_list()
			.unwrap()
			.clone()
	}

	/// Non-production stages are disposable by default so a restore drill can
	/// destroy the same declaration after proving the backup. An explicit override
	/// can make even production disposable for a purpose-built temporary stack.
	#[beet_core::test]
	fn data_volume_protection_follows_the_stage_unless_overridden() {
		let (_stack, _deployment, config) = build_config(&mail_box());
		let volume = resource(&config, "aws_ebs_volume");
		volume["final_snapshot"].as_bool().unwrap().xpect_false();
		volume["lifecycle"]["prevent_destroy"]
			.is_null()
			.xpect_true();

		let (_stack, _deployment, config) = build_config_at(
			&mail_box().with_data_volume_protected(false),
			sydney_stage("prod"),
		);
		let volume = resource(&config, "aws_ebs_volume");
		volume["final_snapshot"].as_bool().unwrap().xpect_false();
		volume["lifecycle"]["prevent_destroy"]
			.is_null()
			.xpect_true();
	}

	/// The mail store is the one thing on this box that cannot be rebuilt, so
	/// cloud-init waits for the volume BY ID, formats only a device it has
	/// positively established is blank, and mounts by filesystem UUID before
	/// anything else touches the directory.
	#[beet_core::test]
	fn cloud_init_formats_once_and_mounts_by_uuid_before_stalwart() {
		let block = mail_box().with_backup_bucket("archive");
		let script = user_data(&block);
		script
			.as_str()
			.xpect_contains(
				"nvme-Amazon_Elastic_Block_Store_$${data_volume_id//-/}",
			)
			.xpect_contains("if [ -z \"$data_fs_type\" ]; then\n\tmkfs.ext4")
			.xpect_contains("findmnt -rn -S \"UUID=$data_uuid\"")
			.xpect_contains("RequiresMountsFor=/var/lib/stalwart");
		let mount = script.find("mountpoint -q").unwrap();
		let user = script.find("useradd --system").unwrap();
		(mount < user).xpect_true();
		block
			.backup_units()
			.0
			.as_str()
			.xpect_contains("RequiresMountsFor=/var/lib/stalwart");
	}

	/// `blkid` exits 2 when it finds no filesystem and non-zero for every other
	/// reason, so an empty answer alone cannot be the format condition: a
	/// transient failure to READ a populated volume would otherwise mkfs the
	/// mail store. `set -e` would abort the script before the status could be
	/// examined, hence the guarded pair around exactly that one command.
	#[beet_core::test]
	fn a_failure_to_detect_a_filesystem_never_reaches_mkfs() {
		let script = user_data(&mail_box());
		let guarded = script
			.split_once("set +e")
			.unwrap()
			.1
			.split_once("set -e")
			.unwrap()
			.0;
		guarded
			.xpect_contains("blkid -s TYPE")
			.xpect_contains("data_fs_status=$?");
		script
			.as_str()
			.xpect_contains(
				"[ \"$data_fs_status\" -ne 0 ] && [ \"$data_fs_status\" -ne 2 ]",
			)
			.xnot()
			.xpect_contains("blkid -s TYPE -o value \"$data_device\" || true");
	}

	/// The mount is `nofail`: a volume that does not appear must leave a box
	/// that boots and can be reached over ssh, not one in an emergency shell
	/// with no way in. `RequiresMountsFor` is what keeps Stalwart from starting
	/// against a missing store, so the two are one decision.
	#[beet_core::test]
	fn a_missing_volume_leaves_a_reachable_box() {
		user_data(&mail_box())
			.as_str()
			.xpect_contains(
				"UUID=$data_uuid /var/lib/stalwart ext4 \
				 defaults,nofail,x-systemd.device-timeout=5min 0 2",
			)
			.xpect_contains("RequiresMountsFor=/var/lib/stalwart");
	}

	#[beet_core::test]
	fn public_subnet_eip_and_the_shared_group_label() {
		let (stack, _deployment, config) = build_config(&mail_box());
		instance(&config)["subnet_id"].as_str().unwrap().xpect_eq(
			VpcBlock::new("net").subnet_id(&stack, SubnetTier::Public, "a"),
		);
		config.to_json()["resource"]["aws_security_group"]
			.as_map()
			.unwrap()
			.contains_key(mail_box().security_group_ident(&stack).label())
			.xpect_true();
		// the eip waits on the gateway the vpc declares
		config.to_json()["resource"]["aws_eip"]
			.as_map()
			.unwrap()
			.values()
			.next()
			.unwrap()["depends_on"][0]
			.as_str()
			.unwrap()
			.xpect_contains("aws_internet_gateway");
		config.to_json()["resource"]["aws_eip_association"]
			.as_map()
			.unwrap()
			.len()
			.xpect_eq(1);
	}

	/// The role is lowered from what the siblings declared: its bootstrap-admin
	/// parameter, write access only on the blob bucket that declared it, its own
	/// log group, and no static credential anywhere.
	#[beet_core::test]
	fn role_lowers_the_declared_grants() {
		let (stack, _deployment, config) = build_config(&mail_box());
		let policy = config.to_json()["resource"]["aws_iam_role_policy"]
			.as_map()
			.unwrap()
			.values()
			.next()
			.unwrap()["policy"]
			.as_str()
			.unwrap()
			.to_string();
		policy
			.as_str()
			// the one parameter the box reads during bootstrap
			.xpect_contains(
				"arn:aws:ssm:ap-southeast-2:*:parameter/beet-infra/dev/mail-admin-password",
			)
			.xnot()
			.xpect_contains("parameter/beet-infra/dev/*")
			.xnot()
			.xpect_contains("db-password")
			// blob bucket readable and writable, by declaration
			.xpect_contains(&format!(
				"arn:aws:s3:::{}/*",
				stack.resource_name("mail-blobs")
			))
			.xpect_contains("s3:PutObject")
			.xpect_contains(&mail_box().log_group(&stack))
			// and never the account
			.xnot()
			.xpect_contains("\"Resource\":\"arn:aws:s3:::*\"");
		// grants scale with declarations: an undeclared write is not granted
		Value::parse_json(&policy).unwrap()["Statement"]
			.as_list()
			.unwrap()
			.iter()
			.filter(|statement| {
				statement["Sid"].as_str().ok() == Some("WriteStores")
			})
			.count()
			.xpect_eq(1);
	}

	/// The on-disk config template is Stalwart `0.16`'s `DataStore` object
	/// alone: an internally tagged SQLite store on the persistent volume, with no
	/// credential or other store in the file.
	#[beet_core::test]
	fn data_store_config_is_static_sqlite() {
		let config = mail_box().data_store_config();
		config["@type"].as_str().unwrap().xpect_eq("Sqlite");
		config["path"]
			.as_str()
			.unwrap()
			.xpect_eq(StalwartBlock::DATABASE_PATH);
		config.get("authSecret").is_none().xpect_true();
		for absent in
			["DataStore", "SearchStore", "InMemoryBlobStore", "BlobStore"]
		{
			config[absent].is_null().xpect_true();
		}
	}

	/// The recovery credential exists ONLY while the data store is unclaimed:
	/// once a `config.json` is on disk there is a real administrator account,
	/// and a second password that provisions the whole server over a plaintext
	/// port is a backdoor with no remaining purpose.
	#[beet_core::test]
	fn the_recovery_credential_retires_with_the_claim() {
		let (stack, _deployment, _dir) = ResolvedStack::default_local();
		let script = mail_box().secrets_script(&stack).unwrap();
		// the claimed branch renders the store and an EMPTY env file
		let (claimed, unclaimed) = script
			.split_once("else")
			.map(|(claimed, unclaimed)| {
				(claimed.to_string(), unclaimed.to_string())
			})
			.unwrap();
		claimed.as_str().xpect_contains("config.json.next");
		claimed
			.as_str()
			.xnot()
			.xpect_contains("STALWART_RECOVERY_ADMIN");
		unclaimed.as_str().xpect_contains("STALWART_RECOVERY_ADMIN");
	}

	/// A rebuilt box has a fresh root disk and an existing SQLite data store on
	/// its persistent volume, so bootstrap mode is a lie the missing file told.
	/// `render-store` is how provision tells the box otherwise.
	#[beet_core::test]
	fn the_store_render_can_be_forced() {
		let (stack, _deployment, _dir) = ResolvedStack::default_local();
		mail_box()
			.secrets_script(&stack)
			.unwrap()
			.as_str()
			.xpect_contains("render-store");
	}

	/// The agent tails BOTH files the box logs to: the unit's stdout, and the
	/// daily-rotated series the claimed server's own tracer writes, through a
	/// glob that cannot match the first.
	///
	/// REGRESSION: only `stalwart.log` was tailed, and a claimed server never
	/// writes to it. The log group held the bootstrap lines and the backup
	/// scripts' one-line summaries for the stack's whole first week, `watch`
	/// tailed nothing a session wrote, and every rebuild took the only copy of
	/// the server's log with the root volume.
	#[beet_core::test]
	fn the_agent_tails_the_unit_log_and_the_servers_rotated_log() {
		let (stack, _deployment, _dir) = sydney_resolved();
		let config = mail_box().cloudwatch_config(&stack).unwrap();
		let tails = config["logs"]["logs_collected"]["files"]["collect_list"]
			.as_list()
			.unwrap()
			.iter()
			.map(|tail| {
				(
					tail["file_path"].as_str().unwrap().to_string(),
					tail["log_stream_name"].as_str().unwrap().to_string(),
				)
			})
			.collect::<Vec<_>>();
		tails.xpect_eq(vec![
			(
				"/var/log/stalwart/stalwart.log".to_string(),
				"unit".to_string(),
			),
			(
				"/var/log/stalwart/stalwart.????-??-??".to_string(),
				"server".to_string(),
			),
			// the memory sampler, forwarded beside the logs it explains
			("/var/log/stalwart-mem.log".to_string(), "mem".to_string()),
		]);
		// the glob is the one file shape the tracer writes and never the
		// unit's, since the agent follows only the newest match. `?` is the
		// only wildcard in it, so the check is a character walk.
		let matches = |path: &str| {
			let glob = StalwartBlock::server_log_glob();
			glob.len() == path.len()
				&& glob.chars().zip(path.chars()).all(|(pattern, actual)| {
					pattern == '?' || pattern == actual
				})
		};
		matches("/var/log/stalwart/stalwart.2026-09-15").xpect_true();
		matches(StalwartBlock::UNIT_LOG).xpect_false();
		// both land in the one group `watch` tails
		for tail in config["logs"]["logs_collected"]["files"]["collect_list"]
			.as_list()
			.unwrap()
		{
			tail["log_group_name"]
				.as_str()
				.unwrap()
				.xpect_eq(&mail_box().log_group(&stack));
		}
		// and every unit appends its stdout to the same unit log
		user_data(&mail_box().with_backup_bucket("archive"))
			.matches("StandardOutput=append:/var/log/stalwart/stalwart.log")
			.count()
			.xpect_eq(2);
	}

	/// The stack's log group owns retention; the box's CloudWatch agent only
	/// ships lines.
	///
	/// An agent whose `collect_list` entry carries `retention_in_days` manages
	/// that retention itself, calling `logs:DescribeLogGroups` with a role never
	/// granted it: the `AccessDeniedException` the site box logged at every
	/// boot on 2026-10-15, from the same agent setting.
	#[beet_core::test]
	fn the_stack_owns_log_retention() {
		let (stack, _deployment, config) = build_config(&mail_box());
		rendered_user_data(&config)
			.xpect_contains("amazon-cloudwatch-agent.json")
			.xnot()
			.xpect_contains("retention_in_days");

		let json = config.to_json();
		json["resource"]["aws_cloudwatch_log_group"]
			.as_map()
			.unwrap()
			.values()
			.find(|group| {
				group["name"] == Value::from(mail_box().log_group(&stack))
			})
			.unwrap()["retention_in_days"]
			.as_i64()
			.unwrap()
			.xpect_eq(30);
		json.to_json_string()
			.xnot()
			.xpect_contains("logs:DescribeLogGroups")
			.xnot()
			.xpect_contains("logs:PutRetentionPolicy");
	}

	/// The nightly dump is opt-in and complete: no bucket, no timer, and no
	/// half-installed script that fails every night at half past two.
	#[beet_core::test]
	fn the_backup_timer_is_declared_or_absent() {
		user_data(&mail_box())
			.as_str()
			.xnot()
			.xpect_contains("stalwart-backup");
		user_data(&mail_box().with_backup_bucket("archive"))
			.as_str()
			.xpect_contains("/usr/local/bin/stalwart-backup")
			.xpect_contains("stalwart-backup.timer")
			.xpect_contains("sqlite3")
			.xpect_contains(StalwartBlock::BACKUP_SCHEDULE);
	}

	/// The online SQLite backup is checked before upload and again after S3
	/// readback, with byte equality between those two verified files.
	#[beet_core::test]
	fn backup_is_consistent_and_read_verified() {
		let (stack, _deployment, _dir) = sydney_resolved();
		mail_box()
			.with_backup_bucket("archive")
			.backup_script(&stack)
			.unwrap()
			.as_str()
			.xpect_contains(&format!(
				"database='{}'",
				StalwartBlock::DATABASE_PATH
			))
			.xpect_contains(".backup '$snapshot'")
			.xpect_contains("PRAGMA integrity_check;")
			.xpect_contains("cmp --silent")
			.xpect_contains(&format!(
				"s3://{}/{}/",
				stack.resource_name("archive"),
				StalwartBlock::BACKUP_PREFIX
			))
			.xpect_contains(".db");
	}

	/// The cold copy is the second timer, in the first one's shape: pinned
	/// copier, two remotes under two credentials, the parked token read into
	/// the environment rather than onto argv, and a unit that logs where the
	/// server does. Absent entirely when no cold store is declared, so a stack
	/// that keeps every copy in one account has said so rather than defaulted
	/// to it.
	#[beet_core::test]
	fn the_cold_timer_is_declared_or_absent() {
		user_data(&mail_box().with_backup_bucket("archive"))
			.xnot()
			.xpect_contains("stalwart-cold-backup")
			.xnot()
			.xpect_contains("rclone");
		user_data_cold(&cold_box(), Some(&cold_store()))
			.xpect_contains("/usr/local/bin/stalwart-cold-backup")
			.xpect_contains("stalwart-cold-backup.timer")
			.xpect_contains(
				"After=network-online.target stalwart-backup.service",
			)
			.xpect_contains(&format!(
				"rclone-v{}-linux-arm64.rpm",
				StalwartBlock::RCLONE_VERSION
			))
			.xpect_contains(StalwartBlock::RCLONE_SHA256)
			.xpect_contains("OnCalendar=*-*-* 15:30:00")
			.xpect_contains(
				"systemctl enable --now stalwart-cold-backup.timer",
			);
	}

	/// Copy, never sync. The script names both buckets by their composed
	/// names, dials the cold store at the account's endpoint, reads the token
	/// out of the two parked parameters, verifies the snapshot from BOTH
	/// sides byte for byte before checking it as a database, and copies blobs
	/// with `--ignore-existing`: never an overwrite, and no flag anywhere that
	/// deletes. The snapshot carries the same flag, so every write this side
	/// makes is an append and the bucket's lock is never what a nightly run
	/// discovers.
	#[beet_core::test]
	fn cold_copy_never_syncs() {
		let (stack, _deployment, _dir) = sydney_resolved();
		cold_box()
			.cold_script(&stack, &cold_store())
			.unwrap()
			.xpect_contains("live:beet-infra--dev--archive/sqlite")
			.xpect_contains("live:beet-infra--dev--mail-blobs")
			.xpect_contains("cold:beet-infra--dev--cold-backups/sqlite")
			.xpect_contains("cold:beet-infra--dev--cold-backups/blobs")
			.xpect_contains("https://acct123.r2.cloudflarestorage.com")
			.xpect_contains("/beet-infra/dev/cold-backups-access-key-id")
			.xpect_contains("/beet-infra/dev/cold-backups-secret-access-key")
			.xpect_contains("RCLONE_CONFIG_LIVE_ENV_AUTH=true")
			.xpect_contains("cmp --silent \"$expected\" \"$readback\"")
			.xpect_contains("PRAGMA integrity_check;")
			.xpect_contains("rclone copy --ignore-existing")
			.xpect_contains("rclone copyto --ignore-existing")
			.xnot()
			.xpect_contains("rclone sync")
			.xnot()
			.xpect_contains("--delete");
	}

	/// The token is read with the same parameter-store call the secrets
	/// script makes, and the script says what parks it when it is missing: a
	/// cold copy that silently skipped would be the bucket sitting empty with
	/// every check green, which is the failure this whole phase exists to
	/// close. It says so in the fixed pointer, never the deploy machine's
	/// wording, which may change without replacing the box.
	#[beet_core::test]
	fn a_missing_cold_credential_is_loud() {
		let (stack, _deployment, _dir) = sydney_resolved();
		let script = cold_box().cold_script(&stack, &cold_store()).unwrap();
		script
			.as_str()
			.xpect_contains("no cold credential at")
			.xpect_contains(R2BucketBlock::UNPARKED)
			.xpect_contains("exit 1");
		script
			.contains(&cold_store().missing_credential(&stack))
			.xpect_false();
	}

	/// A cold bucket with nothing to copy from is a declaration error, and a
	/// cold label naming no declared store fails at render rather than
	/// arming a timer pointed at nothing.
	#[beet_core::test]
	fn the_cold_store_must_exist() {
		mail_box()
			.with_cold_bucket("cold-backups")
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("no backup bucket");
		cold_box()
			.cold_store(std::iter::empty())
			.unwrap_err()
			.to_string()
			.xpect_contains("cold-backups");
		let store = cold_store();
		cold_box()
			.cold_store([&store].into_iter())
			.unwrap()
			.unwrap()
			.label()
			.as_str()
			.xpect_eq("cold-backups");
		mail_box()
			.cold_store(std::iter::empty())
			.unwrap()
			.xpect_none();
	}

	/// The box's policy grants the parked pair and nothing else new: R2
	/// answers to the token, so the cold store contributes exactly two
	/// parameter reads through the shared lowering.
	#[beet_core::test]
	fn the_cold_credential_is_granted_through_the_policy() {
		let block = cold_box();
		let (scope, _dir) =
			RenderScope::test_render_stack(sydney_stack(), |parent| {
				spawn_stack(block, parent);
				parent.spawn(
					S3BucketBlock::new("archive")
						.with_runtime_write(true)
						.with_object_versioning(true),
				);
				parent.spawn(cold_store());
			});
		let (_stack, _deployment, config) = scope.finish().unwrap();
		let policy = resource(&config, "aws_iam_role_policy")["policy"]
			.as_str()
			.unwrap()
			.to_string();
		policy
			.xpect_contains("DeclaredParameters")
			.xpect_contains(
				"parameter/beet-infra/dev/cold-backups-access-key-id",
			)
			.xpect_contains(
				"parameter/beet-infra/dev/cold-backups-secret-access-key",
			);
		// ..and the rendered box carries the copier
		rendered_user_data(&config).xpect_contains("stalwart-cold-backup");
	}

	/// The blob store the `Bootstrap` claim declares: the stack's bucket with
	/// no static key anywhere (every credential slot is `None`, so the S3
	/// client falls through its chain to the instance profile).
	#[beet_core::test]
	fn blob_store_config_holds_s3_and_no_secrets() {
		let block = mail_box();
		let (stack, _deployment, _dir) = sydney_resolved();
		let blob = block.blob_store_config(&stack).unwrap();
		blob["@type"].as_str().unwrap().xpect_eq("S3");
		blob["bucket"]
			.as_str()
			.unwrap()
			.xpect_eq(stack.resource_name("mail-blobs").as_str());
		blob["region"]["@type"]
			.as_str()
			.unwrap()
			.xpect_eq("ApSoutheast2");
		for slot in ["accessKey", "secretKey", "securityToken", "sessionToken"]
		{
			blob[slot]["@type"].as_str().unwrap().xpect_eq("None");
		}
	}

	/// The `A` record is the box's hostname at the EIP, DNS-only: an MTA
	/// behind a proxy is unreachable on 25 and cannot pass TLS-ALPN-01, so a
	/// proxied declaration fails at config time instead.
	#[beet_core::test]
	fn dns_is_an_unproxied_a_record() {
		let (_stack, _deployment, config) = build_config(&mail_box());
		let record = config.to_json()["resource"]["cloudflare_dns_record"]
			.as_map()
			.unwrap()
			.values()
			.next()
			.unwrap()
			.clone();
		record["type"].as_str().unwrap().xpect_eq("A");
		record["name"]
			.as_str()
			.unwrap()
			.xpect_eq("mail.beetmash.com");
		record["proxied"].as_bool().unwrap().xpect_false();
		record["content"]
			.as_str()
			.unwrap()
			.xpect_contains("aws_eip.")
			.xpect_contains(".public_ip}");
		mail_box()
			.with_dns(
				DnsProvider::cloudflare("mail.beetmash.com").with_proxied(true),
			)
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("must not be Cloudflare-proxied");
	}

	/// The box decrypts every `SecureString` it reads, and this states that
	/// grant instead of leaning on the `aws/ssm` key policy for it.
	///
	/// Whether it has to is genuinely unsettled. That key policy grants
	/// `kms:Decrypt` to `{"AWS": "*"}` under `kms:ViaService`, and AWS exempts
	/// a resource-based policy from a permissions boundary when it grants to
	/// the principal directly while enforcing the boundary when it delegates to
	/// the account root; a `"*"` principal is arguably the former, in which
	/// case this statement is redundant. `simulate-principal-policy` says
	/// redundant, but it also allows an account-root delegation under a
	/// boundary, which the documented rule forbids, so its resource-policy
	/// handling is not to be trusted here.
	///
	/// So this is belt and braces, and cheap: one action, conditioned on the
	/// one service that ever asks. It also keeps the derivation honest, since
	/// [`RuntimeBoundary`] is the union of what the stacks render and decrypting
	/// is a thing this runtime genuinely does. If it were needed and absent the
	/// failure would be delayed rather than loud — the box decrypts at boot, at
	/// provision, and on the cold-backup timer — which is the asymmetry that
	/// makes stating it the cheaper side of the bet.
	/// The statement above is only worth anything if the DERIVATION picks it up:
	/// the boundary is the ceiling, so a grant present in the role policy and
	/// absent from the boundary is denied by the intersection. That is the thing
	/// that would regress if the union ever stopped covering an inline policy.
	#[beet_core::test]
	fn the_boundary_carries_the_decrypt_grant() {
		let (stack, _deployment, config) = build_config(&mail_box());
		let boundary =
			RuntimeBoundary::new(stack.name().clone(), stack.stage().clone())
				.lower(&config)
				.unwrap()
				.to_json()
				.to_json_string();
		boundary
			.as_str()
			.xpect_contains("kms:Decrypt")
			.xpect_contains("kms:ViaService");
	}

	#[beet_core::test]
	fn the_box_may_decrypt_its_own_secure_strings() {
		let (_stack, _deployment, config) = build_config(&mail_box());
		let decrypt = runtime_statements(&config)
			.into_iter()
			.find(|statement| {
				statement["Sid"].as_str().ok() == Some("SsmSecureStringDecrypt")
			})
			.unwrap();
		decrypt["Action"]
			.to_json_string()
			.xpect_contains("kms:Decrypt");
		// bounded by the service that asks rather than by an arn, since the
		// account's `aws/ssm` key id is not knowable at render time
		decrypt["Condition"]["StringEquals"]["kms:ViaService"]
			.as_str()
			.unwrap()
			.xpect_contains("ssm.")
			.xpect_contains(".amazonaws.com");
	}

	/// The DANE pin is a `TLSA` at the box's own `_25._tcp` name whose content
	/// is the parked variable, present exactly when that variable is: the
	/// record carries a `count` on the value, the variable is optional content
	/// (every render reads it, absence is empty), and a box that does not
	/// declare `dane` renders neither. REGRESSION-shaped on purpose: a pin
	/// typed into the entry, or defaulted, is a refused session at every
	/// validating sender.
	#[beet_core::test]
	fn the_dane_pin_is_read_never_typed() {
		let (stack, _deployment, config) =
			build_config(&mail_box().with_dane(true));
		let json = config.to_json();
		let (label, record) = json["resource"]["cloudflare_dns_record"]
			.as_map()
			.unwrap()
			.iter()
			.find(|(_, record)| record["type"].as_str().ok() == Some("TLSA"))
			.unwrap();
		label.as_str().xpect_eq("beet_infra__dev__mail_tlsa");
		record["name"]
			.as_str()
			.unwrap()
			.xpect_eq("_25._tcp.mail.beetmash.com");
		record["data"]["usage"].as_u64().unwrap().xpect_eq(3);
		record["data"]["selector"].as_u64().unwrap().xpect_eq(1);
		record["data"]["matching_type"]
			.as_u64()
			.unwrap()
			.xpect_eq(1);
		record["data"]["certificate"]
			.as_str()
			.unwrap()
			.xpect_eq("${var.tlsa_mail}");
		record["count"]
			.as_str()
			.unwrap()
			.xpect_eq("${var.tlsa_mail == \"\" ? 0 : 1}");
		// declared as optional content, with no terraform default, beside the
		// ssh authority every box reads
		let variables = mail_box().with_dane(true).variables(&stack);
		variables.len().xpect_eq(2);
		variables[1].absent_is_empty().xpect_true();
		json["variable"]["tlsa_mail"]
			.as_map()
			.unwrap()
			.contains_key("default")
			.xpect_false();
		mail_box()
			.with_dane(true)
			.tlsa_secret()
			.xmap(|secret| stack.secret_path(&secret))
			.as_str()
			.xpect_eq("/beet-infra/dev/mail-tlsa");
		// off: nothing
		let (_stack, _deployment, config) = build_config(&mail_box());
		config
			.to_json_string()
			.as_str()
			.xnot()
			.xpect_contains("TLSA")
			.xnot()
			.xpect_contains("tlsa_mail");
		mail_box()
			.variables(&stack)
			.iter()
			.any(|variable| variable.key() == "tlsa_mail")
			.xpect_false();
	}

	/// A dual-stack network gives the box one address out of the subnet's
	/// `/64` and an `AAAA` beside the `A`, both read off the instance; a v4
	/// network renders neither, so nothing existing changes.
	#[beet_core::test]
	fn ipv6_follows_the_network() {
		let render = |ipv6: bool| {
			let block = mail_box();
			let (scope, _dir) =
				RenderScope::test_render_stack(sydney_stack(), |parent| {
					let (network, blobs) = siblings();
					let vpc = parent.spawn(network.with_ipv6(ipv6)).id();
					parent.spawn((block, VpcRef(vpc)));
					parent.spawn(blobs);
					RelayMode::Ses(SesRelay::default()).insert(
						&mut parent.spawn(
							MailDomainBlock::new(
								"stalwart.beetmash.com",
								"mail.beetmash.com",
							)
							.with_records(MailRecords::None),
						),
					);
				});
			scope.finish().unwrap().2.to_json()
		};
		let json = render(true);
		json["resource"]["aws_instance"]
			.as_map()
			.unwrap()
			.values()
			.next()
			.unwrap()["ipv6_address_count"]
			.as_u64()
			.unwrap()
			.xpect_eq(1);
		let aaaa = json["resource"]["cloudflare_dns_record"]
			.as_map()
			.unwrap()
			.values()
			.find(|record| record["type"].as_str().ok() == Some("AAAA"))
			.unwrap();
		aaaa["name"].as_str().unwrap().xpect_eq("mail.beetmash.com");
		aaaa["proxied"].as_bool().unwrap().xpect_false();
		aaaa["content"]
			.as_str()
			.unwrap()
			.xpect_contains("aws_instance.")
			.xpect_contains(".ipv6_addresses[0]}");
		json["output"]["mail_public_ipv6"].is_map().xpect_true();
		let json = render(false);
		json["resource"]["aws_instance"]
			.as_map()
			.unwrap()
			.values()
			.next()
			.unwrap()["ipv6_address_count"]
			.is_null()
			.xpect_true();
		json["resource"]["cloudflare_dns_record"]
			.as_map()
			.unwrap()
			.values()
			.any(|record| record["type"].as_str().ok() == Some("AAAA"))
			.xpect_false();
		json["output"]["mail_public_ipv6"].is_null().xpect_true();
	}

	/// A declaration that cannot serve mail fails before any resource exists,
	/// and a box with no network to sit in fails when its relation resolves.
	#[beet_core::test]
	fn invalid_declarations_fail_at_config_time() {
		StalwartBlock::new("mail", "mail.beetmash.com")
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("names no blob bucket");
		StalwartBlock::new("mail", "Mail.Beetmash.Com")
			.with_blob_bucket("mail-blobs")
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("hostname");
		let (scope, _dir) =
			RenderScope::test_render_stack(sydney_stack(), |parent| {
				parent.spawn(mail_box());
			});
		scope
			.finish()
			.unwrap_err()
			.to_string()
			.xpect_contains("declares no `VpcRef`");
	}

	/// The full stack through the real provider schemas: vpc, blob bucket and
	/// box in one config, related exactly as the markup relates them.
	/// Rendered-JSON assertions prove what the blocks meant; only tofu proves
	/// the schema accepts it and every cross-block interpolation resolves.
	///
	/// Drives the native tofu cli, so it cannot compile for wasm.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn validate() {
		let (scope, _dir) =
			RenderScope::test_render_stack(sydney_stack(), |parent| {
				spawn_stack(mail_box(), parent);
			});
		StateEncryption::ensure_test_passphrase();
		scope
			.resolve_project()
			.await
			.unwrap()
			.validate_offline()
			.await
			.unwrap();
	}
}
