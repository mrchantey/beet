use crate::bindings::*;
use crate::prelude::*;
use crate::terra::ResourceDef;
use beet_core::prelude::*;

/// A DNS record provider, embedded in a block that needs to publish a hostname
/// (a [`LambdaBlock`] gateway, a [`FargateBlock`] load balancer, a
/// [`LightsailBlock`] static IP). It emits a single record pointing its
/// `authority` at a target: a `CNAME` via [`emit`] for hostname targets, an
/// `A`/`AAAA` via [`emit_address`] for IP targets, plus any auxiliary records
/// (eg ACM DNS-validation) via [`emit_cname`].
///
/// [`emit`]: Self::emit
/// [`emit_address`]: Self::emit_address
///
/// [`emit_cname`]: Self::emit_cname
#[derive(Debug, Clone, Serialize, Deserialize, Reflect)]
pub enum DnsProvider {
	/// A record in the stack's [`CloudflareZone`], resolved at render from
	/// the declaring entity's ancestry (the zone must hold `authority`).
	/// Authenticates from the `CLOUDFLARE_API_TOKEN` environment variable at
	/// apply time.
	#[cfg(feature = "cloudflare_dns")]
	Cloudflare {
		/// Fully-qualified record name, eg `dev.beet.org`.
		authority: SmolStr,
		/// Whether to proxy through Cloudflare's edge. DNS-only (`false`) is
		/// required when the origin must be reached directly, eg raw TCP ssh
		/// or terminating TLS at the origin.
		proxied: bool,
	},
	/// A record in a Route53 hosted zone.
	Route53 {
		/// Fully-qualified record name.
		authority: SmolStr,
		/// The Route53 hosted zone id.
		zone_id: SmolStr,
	},
}

impl DnsProvider {
	/// Names a declaration may never claim as a label in the zone, because the
	/// names people are given and the names the stack needs for itself share one
	/// zone: a member called `mail` would own `mail.beetmash.com`, which is the
	/// box.
	///
	/// Kept deliberately wider than the names in use, since the cost of
	/// reserving a name nobody wanted is nothing and the cost of handing out one
	/// the stack later needs is a rename of a live identity.
	pub const RESERVED_HOSTNAMES: &'static [&'static str] = &[
		"admin",
		"api",
		"app",
		"autoconfig",
		"autodiscover",
		"blog",
		"bounce",
		"cdn",
		"dev",
		"docs",
		"imap",
		"jmap",
		"mail",
		"mta-sts",
		"news",
		"pds",
		"smtp",
		"stalwart",
		"staging",
		"static",
		"status",
		"support",
		"www",
	];

	/// Reject anything that is not a legal single DNS label: lowercase
	/// alphanumerics and inner hyphens, at most 63 characters. `context` names
	/// what is being validated, so the error says which declaration to fix.
	pub fn validate_label(label: &str, context: &str) -> Result {
		if label.is_empty() || label.len() > 63 {
			bevybail!("{context} '{label}' must be 1 to 63 characters");
		}
		if label.starts_with('-') || label.ends_with('-') {
			bevybail!(
				"{context} '{label}' must not start or end with a hyphen"
			);
		}
		if let Some(bad) = label.chars().find(|char| {
			!char.is_ascii_lowercase() && !char.is_ascii_digit() && *char != '-'
		}) {
			bevybail!(
				"{context} '{label}' contains '{bad}': only lowercase letters, digits and hyphens are legal in a hostname"
			);
		}
		Ok(())
	}

	/// A Cloudflare record in the stack's declared zone, DNS-only (not
	/// proxied) by default.
	#[cfg(feature = "cloudflare_dns")]
	pub fn cloudflare(authority: impl Into<SmolStr>) -> Self {
		Self::Cloudflare {
			authority: authority.into(),
			proxied: false,
		}
	}

	/// A Route53 record.
	pub fn route53(
		authority: impl Into<SmolStr>,
		zone_id: impl Into<SmolStr>,
	) -> Self {
		Self::Route53 {
			authority: authority.into(),
			zone_id: zone_id.into(),
		}
	}

	/// Proxy a Cloudflare record through the edge (no effect on Route53).
	#[cfg(feature = "cloudflare_dns")]
	pub fn with_proxied(mut self, value: bool) -> Self {
		if let Self::Cloudflare { proxied, .. } = &mut self {
			*proxied = value;
		}
		self
	}

	/// The record name this provider publishes, eg `dev.beet.org`.
	pub fn authority(&self) -> &SmolStr {
		match self {
			#[cfg(feature = "cloudflare_dns")]
			Self::Cloudflare { authority, .. } => authority,
			Self::Route53 { authority, .. } => authority,
		}
	}

	/// The zone id the records are emitted into: a Route53 provider's own,
	/// a Cloudflare provider's the stack's [`CloudflareZone`] holding its
	/// [`authority`](Self::authority), an error naming both when none does.
	pub fn zone_id(&self, stack: &ResolvedStack) -> Result<SmolStr> {
		match self {
			#[cfg(feature = "cloudflare_dns")]
			Self::Cloudflare { authority, .. } => {
				stack.cloudflare_zone_holding(authority)?.id.clone().xok()
			}
			Self::Route53 { zone_id, .. } => {
				let _ = stack;
				zone_id.clone().xok()
			}
		}
	}

	/// Emit a `CNAME` pointing [`authority`](Self::authority) at `alias_target`
	/// (a terra field-ref like a load balancer's `dns_name` or an api gateway's
	/// `api_endpoint`). `label` is the resource label suffix.
	pub fn emit(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		label: &str,
		alias_target: &str,
	) -> Result {
		self.emit_record(
			stack,
			config,
			label,
			self.authority(),
			alias_target,
			self.proxied(),
			"CNAME",
		)?;
		Ok(())
	}

	/// Emit an address record pointing [`authority`](Self::authority) at
	/// `address` (a terra field-ref resolving to an IP, eg a Lightsail static
	/// IP's `ip_address`): an `AAAA` when `ipv6`, else an `A`.
	pub fn emit_address(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		label: &str,
		address: &str,
		ipv6: bool,
	) -> Result {
		self.emit_record(
			stack,
			config,
			label,
			self.authority(),
			address,
			self.proxied(),
			if ipv6 { "AAAA" } else { "A" },
		)?;
		Ok(())
	}

	/// Whether records emit proxied through Cloudflare's edge.
	fn proxied(&self) -> bool {
		#[cfg(feature = "cloudflare_dns")]
		return matches!(self, Self::Cloudflare { proxied: true, .. });
		#[cfg(not(feature = "cloudflare_dns"))]
		false
	}

	/// Emit a `CNAME` at an explicit `name` (always unproxied), pointing it at
	/// `target`. Both may be terra field-refs, which is how an ACM validation
	/// record reads its pair off `domain_validation_options` and how a mail
	/// domain's DKIM records read their selector off the SES identity. Returns
	/// the terraform resource address, for a `depends_on`.
	///
	/// Distinct from [`emit`](Self::emit), which publishes this provider's own
	/// [`authority`](Self::authority) and honors its proxy setting.
	pub fn emit_cname(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		label: &str,
		name: &str,
		target: &str,
	) -> Result<String> {
		self.emit_record(stack, config, label, name, target, false, "CNAME")
	}

	/// Emit a `TXT` record (SPF, DKIM, DMARC, MTA-STS, TLS-RPT, `_atproto`, …).
	/// Cloudflare takes the raw text; Route53 additionally requires the value
	/// double-quoted, the usual Route53 TXT convention (an already-quoted
	/// `value` is passed through unchanged).
	pub fn emit_txt(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		label: &str,
		name: &str,
		value: &str,
	) -> Result<String> {
		let content = match self {
			#[cfg(feature = "cloudflare_dns")]
			Self::Cloudflare { .. } => value.to_string(),
			Self::Route53 { .. } => quote_txt_value(value),
		};
		self.emit_record(stack, config, label, name, &content, false, "TXT")
	}

	/// Emit an `MX` record. Cloudflare carries `priority` as its own field
	/// alongside `content`; Route53 has no such field, so `priority target` is
	/// folded into the one content string it does have.
	pub fn emit_mx(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		label: &str,
		name: &str,
		priority: u16,
		target: &str,
	) -> Result<String> {
		match self {
			#[cfg(feature = "cloudflare_dns")]
			Self::Cloudflare { .. } => self.emit_record_with_priority(
				stack,
				config,
				label,
				name,
				target,
				false,
				"MX",
				Some(priority as i64),
			),
			Self::Route53 { .. } => self.emit_record(
				stack,
				config,
				label,
				name,
				&format!("{priority} {target}"),
				false,
				"MX",
			),
		}
	}

	/// Emit an `SRV` record. `name` is the full service name, eg
	/// `_jmap._tcp.stalwart.beetmash.com` (matching the "Name" column the DNS
	/// spec already writes it as); `target` is the resolving hostname.
	///
	/// Cloudflare carries an SRV's priority TWICE: inside `data`, where the
	/// record's own priority belongs, and at the top level, the field MX and URI
	/// records are configured through. Both are set here because the api returns
	/// the top-level one for an SRV whether or not it was sent, so leaving it
	/// unset is a config saying `null` against a state saying `0`: a diff that
	/// re-plans identically after every apply and never converges.
	pub fn emit_srv(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		label: &str,
		name: &str,
		priority: u16,
		weight: u16,
		port: u16,
		target: &str,
	) -> Result<String> {
		let ident = stack.resource_ident(label);
		let zone_id = self.zone_id(stack)?;
		let address = match self {
			#[cfg(feature = "cloudflare_dns")]
			Self::Cloudflare { .. } => {
				ensure_cloudflare_provider(config)?;
				let record = ResourceDef::new_secondary(
					ident,
					CloudflareDnsRecordDetails {
						name: name.into(),
						ttl: 1,
						r#type: "SRV".into(),
						zone_id,
						data: Some(CloudflareDnsRecordData {
							priority: Some(priority as i64),
							weight: Some(weight as i64),
							port: Some(port as i64),
							target: Some(target.into()),
							..default()
						}),
						// the same value the api returns at the top level, see
						// above
						priority: Some(priority as i64),
						proxied: Some(false),
						..default()
					},
				);
				let address =
					format!("cloudflare_dns_record.{}", record.ident().label());
				config.add_resource(&record)?;
				address
			}
			Self::Route53 { .. } => {
				let record = ResourceDef::new_secondary(
					ident,
					AwsRoute53RecordDetails {
						name: name.into(),
						r#type: "SRV".into(),
						zone_id,
						ttl: Some(60),
						records: Some(vec![
							format!("{priority} {weight} {port} {target}")
								.into(),
						]),
						..default()
					},
				);
				let address =
					format!("aws_route53_record.{}", record.ident().label());
				config.add_resource(&record)?;
				address
			}
		};
		Ok(address)
	}

	/// Emit a `TLSA` record, ie a DANE pin at `name` (`_25._tcp.<host>`) on
	/// whatever `certificate` is: the hex digest (or full data) the
	/// `usage`/`selector`/`matching_type` triple describes, so `3 1 1` pins
	/// the SHA-256 of the served leaf's public key. May be an interpolation.
	///
	/// Cloudflare carries the four fields in `data`; Route53 folds them into
	/// the one content string as the presentation format writes them.
	pub fn emit_tlsa(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		label: &str,
		name: &str,
		usage: u8,
		selector: u8,
		matching_type: u8,
		certificate: &str,
	) -> Result<String> {
		let ident = stack.resource_ident(label);
		let zone_id = self.zone_id(stack)?;
		let address = match self {
			#[cfg(feature = "cloudflare_dns")]
			Self::Cloudflare { .. } => {
				ensure_cloudflare_provider(config)?;
				let record = ResourceDef::new_secondary(
					ident,
					CloudflareDnsRecordDetails {
						name: name.into(),
						ttl: 1,
						r#type: "TLSA".into(),
						zone_id,
						data: Some(CloudflareDnsRecordData {
							usage: Some(usage as i64),
							selector: Some(selector as i64),
							matching_type: Some(matching_type as i64),
							certificate: Some(certificate.into()),
							..default()
						}),
						proxied: Some(false),
						..default()
					},
				);
				let address =
					format!("cloudflare_dns_record.{}", record.ident().label());
				config.add_resource(&record)?;
				address
			}
			Self::Route53 { .. } => {
				let record = ResourceDef::new_secondary(
					ident,
					AwsRoute53RecordDetails {
						name: name.into(),
						r#type: "TLSA".into(),
						zone_id,
						ttl: Some(60),
						records: Some(vec![
							format!(
								"{usage} {selector} {matching_type} {certificate}"
							)
							.into(),
						]),
						..default()
					},
				);
				let address =
					format!("aws_route53_record.{}", record.ident().label());
				config.add_resource(&record)?;
				address
			}
		};
		Ok(address)
	}

	/// Emit one record of `record_type` into this provider's zone, returning its
	/// terraform resource address (eg `cloudflare_dns_record.<label>`).
	fn emit_record(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		label: &str,
		name: &str,
		content: &str,
		proxied: bool,
		record_type: &str,
	) -> Result<String> {
		self.emit_record_with_priority(
			stack,
			config,
			label,
			name,
			content,
			proxied,
			record_type,
			None,
		)
	}

	/// [`Self::emit_record`], with an optional MX-style `priority` set on the
	/// Cloudflare record (Route53 has no such field: a caller that needs
	/// priority there folds it into `content` instead).
	fn emit_record_with_priority(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		label: &str,
		name: &str,
		content: &str,
		proxied: bool,
		record_type: &str,
		#[cfg_attr(not(feature = "cloudflare_dns"), allow(unused))]
		priority: Option<i64>,
	) -> Result<String> {
		let ident = stack.resource_ident(label);
		let zone_id = self.zone_id(stack)?;
		let address = match self {
			#[cfg(feature = "cloudflare_dns")]
			Self::Cloudflare { .. } => {
				ensure_cloudflare_provider(config)?;
				let record = ResourceDef::new_secondary(
					ident,
					CloudflareDnsRecordDetails {
						name: name.into(),
						ttl: 1,
						r#type: record_type.into(),
						zone_id,
						content: Some(content.into()),
						proxied: Some(proxied),
						priority,
						..default()
					},
				);
				let address =
					format!("cloudflare_dns_record.{}", record.ident().label());
				config.add_resource(&record)?;
				address
			}
			Self::Route53 { .. } => {
				let record = ResourceDef::new_secondary(
					ident,
					AwsRoute53RecordDetails {
						name: name.into(),
						r#type: record_type.into(),
						zone_id,
						ttl: Some(60),
						records: Some(vec![content.into()]),
						..default()
					},
				);
				let address =
					format!("aws_route53_record.{}", record.ident().label());
				config.add_resource(&record)?;
				address
			}
		};
		Ok(address)
	}
}

/// Route53 TXT record values must be double-quoted; an already-quoted value
/// is passed through unchanged.
fn quote_txt_value(value: &str) -> String {
	if value.starts_with('"') && value.ends_with('"') && value.len() >= 2 {
		value.to_string()
	} else {
		format!("\"{}\"", value.replace('"', "\\\""))
	}
}

/// A hostname a compute block publishes at its address, declared as a child
/// of the block, a record in the stack's [`CloudflareZone`]:
///
/// ```bsx
/// <LightsailBlock allow_ssh=true>
/// 	<DnsRecord authority="example.org" proxied=true stage="prod"/>
/// 	<DnsRecord authority="dev.example.org" proxied=true stage="dev"/>
/// </LightsailBlock>
/// ```
///
/// A record naming a [`stage`](Self::stage) is published by that stage
/// alone, so a `dev` deploy never takes a production name; one naming none
/// is published by every stage. Read by the block's render through
/// [`DnsRecords`], after the block's own [`DnsProvider`]s.
///
/// The parent decides the lowering: a record under a box is the apply's,
/// an `A` record at its address, while one under a `CloudflareWorkerBlock`
/// is a custom domain its upload creates and certifies, always proxied, so
/// [`proxied`](Self::proxied) is not read there. Either way one authority
/// is published by one compute at a stage ([`DnsRecords::assert_one_owner`]),
/// so the cutover of a host is its record moving from one parent to another.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub struct DnsRecord {
	/// Fully-qualified record name, eg `dev.example.org`.
	pub authority: SmolStr,
	/// Proxy through Cloudflare's edge, which caches what the origin allows.
	/// DNS-only (`false`) where the origin must be reached directly, ie raw
	/// TCP ssh.
	pub proxied: bool,
	/// The one stage that publishes this record, every stage when absent.
	pub stage: Option<StageName>,
}

impl DnsRecord {
	/// Whether a deploy at `stage` publishes this record.
	pub fn published_at(&self, stage: &StageName) -> bool {
		self.stage.as_ref().is_none_or(|owner| owner == stage)
	}

	/// The provider this record publishes through.
	///
	/// ## Errors
	/// Errors in a binary built without `cloudflare_dns`, which has no zone
	/// to publish it into.
	pub fn provider(&self) -> Result<DnsProvider> {
		#[cfg(feature = "cloudflare_dns")]
		return DnsProvider::cloudflare(self.authority.clone())
			.with_proxied(self.proxied)
			.xok();
		#[cfg(not(feature = "cloudflare_dns"))]
		bevybail!(
			"`<DnsRecord authority=\"{}\"/>` is a Cloudflare record, and this binary lacks `cloudflare_dns`",
			self.authority
		)
	}
}

/// The [`DnsRecord`] children of a compute block that its stack's stage
/// publishes, in declaration order.
#[derive(SystemParam)]
pub struct DnsRecords<'w, 's> {
	stacks: StackQuery<'w, 's>,
	children: Query<'w, 's, &'static Children>,
	records: Query<'w, 's, &'static DnsRecord>,
}

impl DnsRecords<'_, '_> {
	/// The records declared beneath `block` that its stack's stage
	/// publishes, in declaration order.
	pub fn published(&self, block: Entity) -> Vec<&DnsRecord> {
		let stack = self.stacks.resolve(block);
		self.children
			.get(block)
			.into_iter()
			.flatten()
			.filter_map(|child| self.records.get(*child).ok())
			.filter(|record| record.published_at(stack.stage()))
			.collect()
	}

	/// The providers of the records declared beneath `block` that its
	/// stack's stage publishes.
	///
	/// ## Errors
	/// Errors where a published record has no provider, see
	/// [`DnsRecord::provider`].
	pub fn of(&self, block: Entity) -> Result<Vec<DnsProvider>> {
		self.published(block)
			.into_iter()
			.map(DnsRecord::provider)
			.collect()
	}

	/// Render-set: one authority is published by one compute at a stage.
	/// Two records naming it in one stack would publish two answers, two
	/// boxes' `A` records round-robin, or a Worker's custom domain
	/// overriding a box's record silently without a terminal, leaving the
	/// apply's state naming a record the zone no longer holds: refused,
	/// naming both parents.
	pub(crate) fn assert_one_owner(
		mut scopes: AncestorQuery<&mut RenderScope>,
		stacks: StackQuery,
		records: Query<(Entity, &DnsRecord, &ChildOf)>,
		blocks: Query<&ErasedBlock>,
		// a Worker deploys through wrangler, so it is no tofu block
		#[cfg(feature = "cloudflare_block")] workers: Query<
			&crate::prelude::CloudflareWorkerBlock,
		>,
	) {
		let label = |entity: Entity| -> String {
			if let Ok(block) = blocks.get(entity) {
				return format!("`{}`", block.label);
			}
			#[cfg(feature = "cloudflare_block")]
			if let Ok(worker) = workers.get(entity) {
				return format!("`{}`", worker.label());
			}
			format!("{entity}")
		};
		let mut owners = HashMap::<(Entity, SmolStr), Entity>::default();
		let mut clashes = Vec::new();
		for (record, decl, parent) in records.iter() {
			let Ok((root, stack)) = stacks.root(record) else {
				continue;
			};
			if !decl.published_at(stack.stage()) {
				continue;
			}
			let key = (root, decl.authority.clone());
			match owners.get(&key) {
				Some(first) => clashes.push((
					record,
					decl.authority.clone(),
					*first,
					parent.parent(),
					stack.stage().clone(),
				)),
				None => {
					owners.insert(key, parent.parent());
				}
			}
		}
		for (record, authority, first, second, stage) in clashes {
			let Ok(mut scope) = scopes.get_mut(record) else {
				continue;
			};
			scope.error(bevyhow!(
				"`{authority}` is published twice at `{stage}`: by {} and by \
				 {}, each `<DnsRecord authority=\"{authority}\"/>`. One \
				 compute publishes a host at a stage, so move the record \
				 rather than declaring it again, or name another `stage` on \
				 one of them",
				label(first),
				label(second),
			));
		}
	}
}

/// Ensure the Cloudflare terraform provider is configured. The block stays
/// empty: the provider authenticates from `CLOUDFLARE_API_TOKEN` in the
/// environment (inherited by the tofu subprocess), keeping the secret out of
/// `main.tf.json`.
#[cfg(feature = "cloudflare_dns")]
pub(crate) fn ensure_cloudflare_provider(config: &mut terra::Config) -> Result {
	config.ensure_provider_config(&terra::Provider::CLOUDFLARE, &value!({}))?;
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The test stack with the zone every Cloudflare record here lands in.
	#[cfg(feature = "cloudflare_dns")]
	fn zoned() -> (ResolvedStack, Deployment, TempDir) {
		let (stack, deployment, dir) = ResolvedStack::default_local();
		(
			stack.with_cloudflare_zone(CloudflareZone::new(
				"beetmash.com",
				"zone123",
			)),
			deployment,
			dir,
		)
	}

	/// TXT content rides straight through for Cloudflare, whose `content` field
	/// takes arbitrary text.
	#[cfg(feature = "cloudflare_dns")]
	#[beet_core::test]
	fn cloudflare_txt_is_unquoted() {
		let (stack, deployment, _dir) = zoned();
		let mut config = deployment.create_config(&stack);
		DnsProvider::cloudflare("stalwart.beetmash.com")
			.emit_txt(
				&stack,
				&mut config,
				"spf",
				"stalwart.beetmash.com",
				"v=spf1 include:amazonses.com -all",
			)
			.unwrap();
		config
			.to_json_string()
			.xpect_contains("\"type\":\"TXT\"")
			.xpect_contains("v=spf1 include:amazonses.com -all")
			.xnot()
			.xpect_contains("\\\"v=spf1");
	}

	/// Route53 TXT values must be double-quoted, the usual Route53 convention;
	/// an unquoted `-all` SPF-style value is quoted going in.
	#[beet_core::test]
	fn route53_txt_is_quoted() {
		let (stack, deployment, _dir) = ResolvedStack::default_local();
		let mut config = deployment.create_config(&stack);
		DnsProvider::route53("stalwart.beetmash.com", "zone123")
			.emit_txt(
				&stack,
				&mut config,
				"spf",
				"stalwart.beetmash.com",
				"v=spf1 include:amazonses.com -all",
			)
			.unwrap();
		config
			.to_json_string()
			.xpect_contains("\\\"v=spf1 include:amazonses.com -all\\\"");
	}

	/// Cloudflare carries MX priority as its own field, separate from `content`.
	#[cfg(feature = "cloudflare_dns")]
	#[beet_core::test]
	fn cloudflare_mx_sets_priority_field() {
		let (stack, deployment, _dir) = zoned();
		let mut config = deployment.create_config(&stack);
		DnsProvider::cloudflare("stalwart.beetmash.com")
			.emit_mx(
				&stack,
				&mut config,
				"mx",
				"stalwart.beetmash.com",
				10,
				"mail.beetmash.com",
			)
			.unwrap();
		let json = config.to_json_string();
		json.xpect_contains("\"type\":\"MX\"")
			.xpect_contains("\"priority\":10")
			.xpect_contains("\"content\":\"mail.beetmash.com\"");
	}

	/// Route53 has no priority field, so `priority target` is folded into the
	/// one content string it does have.
	#[beet_core::test]
	fn route53_mx_folds_priority_into_content() {
		let (stack, deployment, _dir) = ResolvedStack::default_local();
		let mut config = deployment.create_config(&stack);
		DnsProvider::route53("stalwart.beetmash.com", "zone123")
			.emit_mx(
				&stack,
				&mut config,
				"mx",
				"stalwart.beetmash.com",
				10,
				"mail.beetmash.com",
			)
			.unwrap();
		config
			.to_json_string()
			.xpect_contains("\"10 mail.beetmash.com\"");
	}

	/// Both halves of a Cloudflare SRV's priority: the one inside `data`, which
	/// is the record's, and the top-level one the api returns for an SRV
	/// regardless. Leaving the second unset is what made the plan report
	/// `priority = 0 -> null` on every run forever.
	#[cfg(feature = "cloudflare_dns")]
	#[beet_core::test]
	fn cloudflare_srv_uses_data_block() {
		let (stack, deployment, _dir) = zoned();
		let mut config = deployment.create_config(&stack);
		DnsProvider::cloudflare("mail.beetmash.com")
			.emit_srv(
				&stack,
				&mut config,
				"jmap",
				"_jmap._tcp.stalwart.beetmash.com",
				0,
				1,
				443,
				"mail.beetmash.com",
			)
			.unwrap();
		let json = config.to_json_string();
		json.as_str()
			.xpect_contains("\"type\":\"SRV\"")
			.xpect_contains("\"weight\":1")
			.xpect_contains("\"port\":443")
			.xpect_contains("\"target\":\"mail.beetmash.com\"");
		// once in `data`, once at the top level
		json.matches("\"priority\":0").count().xpect_eq(2);
	}

	/// A Cloudflare TLSA carries its four fields in `data`, and the pin may be
	/// an interpolation: the value is parked by a deploy step and read as a
	/// variable, never typed.
	#[cfg(feature = "cloudflare_dns")]
	#[beet_core::test]
	fn cloudflare_tlsa_uses_data_block() {
		let (stack, deployment, _dir) = zoned();
		let mut config = deployment.create_config(&stack);
		DnsProvider::cloudflare("mail.beetmash.com")
			.emit_tlsa(
				&stack,
				&mut config,
				"tlsa",
				"_25._tcp.mail.beetmash.com",
				3,
				1,
				1,
				"${var.mail_tlsa}",
			)
			.unwrap();
		let json = config.to_json_string();
		json.as_str()
			.xpect_contains("\"type\":\"TLSA\"")
			.xpect_contains("\"usage\":3")
			.xpect_contains("\"selector\":1")
			.xpect_contains("\"matching_type\":1")
			.xpect_contains("\"certificate\":\"${var.mail_tlsa}\"");
	}

	/// A Cloudflare record resolves its zone from the stack, and a name the
	/// declared zone does not hold is refused naming both.
	#[cfg(feature = "cloudflare_dns")]
	#[beet_core::test]
	fn cloudflare_zone_resolves_from_the_stack() {
		let (stack, deployment, _dir) = zoned();
		let mut config = deployment.create_config(&stack);
		DnsProvider::cloudflare("mail.beetmash.com")
			.emit_txt(&stack, &mut config, "spf", "mail.beetmash.com", "v=spf1")
			.unwrap();
		config
			.to_json_string()
			.xpect_contains("\"zone_id\":\"zone123\"");
		DnsProvider::cloudflare("mail.example.org")
			.emit_txt(&stack, &mut config, "spf2", "mail.example.org", "v=spf1")
			.unwrap_err()
			.to_string()
			.xpect_contains("mail.example.org")
			.xpect_contains("beetmash.com");
		let (bare, deployment, _dir) = ResolvedStack::default_local();
		DnsProvider::cloudflare("mail.beetmash.com")
			.emit_txt(
				&bare,
				&mut deployment.create_config(&bare),
				"spf",
				"mail.beetmash.com",
				"v=spf1",
			)
			.unwrap_err()
			.to_string()
			.xpect_contains("CloudflareZone");
	}

	/// Route53 folds the same four fields into presentation format.
	#[beet_core::test]
	fn route53_tlsa_folds_fields_into_content() {
		let (stack, deployment, _dir) = ResolvedStack::default_local();
		let mut config = deployment.create_config(&stack);
		DnsProvider::route53("zone.example", "zone123")
			.emit_tlsa(
				&stack,
				&mut config,
				"tlsa",
				"_25._tcp.mail.beetmash.com",
				3,
				1,
				1,
				"abcd",
			)
			.unwrap();
		config.to_json_string().xpect_contains("\"3 1 1 abcd\"");
	}

	/// Route53 has no `data` block, so `priority weight port target` is folded
	/// into the one content string it does have.
	#[beet_core::test]
	fn route53_srv_folds_fields_into_content() {
		let (stack, deployment, _dir) = ResolvedStack::default_local();
		let mut config = deployment.create_config(&stack);
		DnsProvider::route53("zone.example", "zone123")
			.emit_srv(
				&stack,
				&mut config,
				"jmap",
				"_jmap._tcp.stalwart.beetmash.com",
				0,
				1,
				443,
				"mail.beetmash.com",
			)
			.unwrap();
		config
			.to_json_string()
			.xpect_contains("\"0 1 443 mail.beetmash.com\"");
	}
}
