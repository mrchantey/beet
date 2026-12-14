//! What the zone holds, against what the stack declared.
use crate::actions::CloudflareDnsRecords;
use crate::actions::cloudflare_api_ext;
use crate::actions::cloudflare_api_ext::API_BASE;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// How much of the world a [`ZoneAudit`] renders before diffing it against the
/// zone.
///
/// A zone is one namespace and several stacks publish into it, so "what should
/// be here?" is a question only the whole world can answer. The default stays
/// stack-scoped because that is what every existing audit means, and because a
/// stack's own deploy tail should not fail on a sibling stack it cannot see.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Reflect,
)]
#[reflect(Default)]
pub enum ZoneAuditScope {
	/// Diff the zone against the nearest ancestor `<Stack>` alone. Every record
	/// another stack declares must then be an allowlist entry, which is a second
	/// copy of a declaration that already exists.
	#[default]
	Stack,
	/// Diff the zone against EVERY `<Stack>` in the world, unioning the records
	/// each declares into this zone and the allowlists each carries.
	///
	/// The scope an entry-level audit wants: the zone is the unit, so the audit
	/// belongs to no stack and a sibling stack's records are declarations rather
	/// than strays.
	Zone,
}

/// One record the audit expects to find without this stack declaring it.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Get, Serialize, Deserialize, Reflect,
)]
#[reflect(Default)]
pub struct AllowedRecord {
	/// The record name, ie `beetmash.com`, matched as a glob: a `*` matches
	/// any run of characters, dots included, so a computed selector is
	/// allowed without pinning its token and `*.x.com` covers every name
	/// beneath `x.com`.
	name: SmolStr,
	/// The record type, or empty for every type at this name.
	record_type: SmolStr,
	/// Why it is allowed, printed beside it so an audit reads as an inventory
	/// rather than as a list of exceptions.
	reason: SmolStr,
}

impl AllowedRecord {
	pub fn new(
		name: impl Into<SmolStr>,
		record_type: impl Into<SmolStr>,
		reason: impl Into<SmolStr>,
	) -> Self {
		Self {
			name: name.into(),
			record_type: record_type.into(),
			reason: reason.into(),
		}
	}

	fn matches(&self, name: &str, record_type: &str) -> bool {
		if !self.record_type.is_empty() && self.record_type != record_type {
			return false;
		}
		name_matches(&self.name, name)
	}
}

impl ZoneAudit {
	/// Diff against every stack in the world rather than this one, see
	/// [`ZoneAuditScope::Zone`].
	pub fn zone_scoped() -> Self {
		Self {
			scope: ZoneAuditScope::Zone,
			..default()
		}
	}
}

impl ZoneAudit {
	/// Allow one record.
	pub fn with_allowed(
		mut self,
		name: impl Into<SmolStr>,
		record_type: impl Into<SmolStr>,
		reason: impl Into<SmolStr>,
	) -> Self {
		self.allowed
			.push(AllowedRecord::new(name, record_type, reason));
		self
	}

	/// Allow every record at `name`, whatever its type. For a name owned
	/// wholesale by something else, ie a worker's custom domain.
	pub fn with_allowed_name(
		self,
		name: impl Into<SmolStr>,
		reason: impl Into<SmolStr>,
	) -> Self {
		self.with_allowed(name, "", reason)
	}

	/// Allow the records a mail provider serving `domain`'s apex owns: its
	/// exchangers, the `SPF` that authorises them, and its DKIM selectors.
	///
	/// The set every hosted-mail provider publishes, named once here because an
	/// audit that screams about live third-party mail is an audit nobody runs.
	/// It retires with the cutover that replaces them.
	pub fn with_third_party_mail(
		self,
		domain: &str,
		reason: impl Into<SmolStr> + Clone,
	) -> Self {
		self.with_allowed(domain, "MX", reason.clone())
			.with_allowed(domain, "TXT", reason.clone())
			.with_allowed(format!("*._domainkey.{domain}"), "CNAME", reason)
	}
}

/// Enumerates the zone, diffs it and reports. `--fix` deletes the strays.
/// `<ZoneAudit/>` — assert that the Cloudflare zone contains exactly the
/// records this stack declares, plus the ones it was told to expect.
///
/// Terraform converges the records it owns and is blind to everything else, so
/// a record created by hand during an incident, or left behind by a provider
/// that was migrated away from, sits in the zone indefinitely. For most stacks
/// that is untidy; for mail it is an outage waiting to happen, because a
/// leftover `MX` or a second `SPF` record at one name is not merged by
/// receivers, it is a permanent error.
///
/// The declared set is read from the config the blocks emit rather than
/// restated here, so a block that adds a record does not also have to be added
/// to an audit. Records whose NAME is only known after apply are matched as
/// patterns on the part that IS known, which covers both shapes a relay
/// produces: a SES selector, whose token is computed by the apply
/// (`<token>._domainkey.<domain>`), and a comail selector, whose date-based
/// stem was minted at enrolment and arrives as a variable
/// (`atmos<YYYYMMDD>r._domainkey.<domain>`).
///
/// Reports by default and deletes only when asked, since the audit's own
/// allowlist is the thing most likely to be wrong the first time it runs.
#[action]
#[derive(Default, Component, Reflect)]
#[reflect(Component, Default)]
// lists every record in the zone and deletes the unaccounted ones
#[require(CloudflareAccess = CloudflareAccess::new::<Self>(&[
	TokenPermission::DNS_WRITE,
]))]
pub async fn ZoneAudit(
	/// Records the zone is expected to carry that this stack does not declare:
	/// another stack's, a third party's, or a provider's own.
	///
	/// Every entry is a decision with a reason, which is why they are declared
	/// rather than inferred. The apex mail records of a provider still serving
	/// the domain belong here until its cutover; so does the record wrangler
	/// creates for a custom domain of a Worker this entry does not declare.
	/// A declared Worker's are its `<DnsRecord>` children, counted as
	/// declared though terraform never sees them.
	///
	/// The list belongs to the STACK rather than to the verb that reads it: an
	/// audit run at the tail of a deploy and one run on its own are asking the
	/// same question of the same zone, and a second copy of these rows is a
	/// second thing to update when the cutover retires them. So the action
	/// gathers every `ZoneAudit` declared under the stack, and one of them
	/// carrying the list is enough for all of them.
	#[field(no_clone)]
	allowed: Vec<AllowedRecord>,
	/// How much of the world this audit renders before diffing, see
	/// [`ZoneAuditScope`].
	#[field(no_clone)]
	scope: ZoneAuditScope,
	/// The names this audit answers for, globs matched as an
	/// [`AllowedRecord`]'s are, every name in the zone when empty.
	///
	/// For a zone several entries publish into: each entry audits the names it
	/// owns (`["beetmania.beet.org", "*.beetmania.beet.org"]`), so a record
	/// under them that none of its stacks declares is its stray, and another
	/// entry's records are never its to judge or delete.
	#[field(no_clone)]
	names: Vec<SmolStr>,
	/// Delete the stray records instead of only reporting them.
	#[param]
	fix: bool,
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	// resolved first: a zone-scoped render filters the declarations it unions by
	// the zone they target, so the id is an input to the render, not just to the
	// listing that follows it.
	let access = CloudflareAccess::resolve(&cx.caller).await?;
	let (zone, token) = access.zone_auth(&cx.caller).await?;
	let zone_id = zone.id;
	let audited = zone_id.clone();
	let (declared, allowed, names) = cx
		.caller
		.with_world(move |world, entity| audit_inputs(world, entity, &audited))
		.await??;

	let live = list_records(&zone_id, &token)
		.await?
		.into_iter()
		.filter(|record| answers_for(&names, &record.name))
		.collect::<Vec<_>>();
	info!(
		"zone holds {} record(s){}; the stack declares {}",
		live.len(),
		match names.is_empty() {
			true => String::new(),
			false => format!(" under {}", names.join(", ")),
		},
		declared.len()
	);

	let strays = strays(&live, &declared, &allowed);

	for allowed in &allowed {
		let count = live
			.iter()
			.filter(|record| allowed.matches(&record.name, &record.kind))
			.count();
		info!(
			"allowed: {} {} ({}) - {count} present",
			allowed.record_type(),
			allowed.name(),
			allowed.reason()
		);
	}

	if strays.is_empty() {
		info!("zone is clean: nothing present that is not declared or allowed");
		return Pass(cx.input).xok();
	}
	for stray in &strays {
		error!("stray: {} {} -> {}", stray.kind, stray.name, stray.content);
	}
	if !fix {
		bevybail!(
			"{} stray record(s) in the zone. Each is either a record a block \
			should declare, an entry the audit's allowlist should carry, or a \
			leftover to delete with `--fix`.",
			strays.len()
		);
	}
	for stray in &strays {
		delete_record(&zone_id, &token, &stray.id).await?;
		info!("deleted {} {}", stray.kind, stray.name);
	}
	Pass(cx.input).xok()
}

/// Whether a live record named `name` is one an audit limited to `names`
/// answers for, every name when `names` is empty.
fn answers_for(names: &[SmolStr], name: &str) -> bool {
	names.is_empty() || names.iter().any(|glob| name_matches(glob, name))
}

/// Every record of `live` neither `declared` nor `allowed`.
fn strays<'a>(
	live: &'a [ZoneRecord],
	declared: &[DeclaredRecord],
	allowed: &[AllowedRecord],
) -> Vec<&'a ZoneRecord> {
	live.iter()
		.filter(|record| {
			!declared
				.iter()
				.any(|pattern| pattern.matches(&record.name, &record.kind))
				&& !allowed
					.iter()
					.any(|allowed| allowed.matches(&record.name, &record.kind))
		})
		.collect()
}

/// What the audit diffs the zone against: every record the audited scope
/// declares, every allowlist entry that scope carries, and the names the
/// audit answers for ([`ZoneAudit::names`]).
///
/// Split out of the action because it is the whole of the scoping decision and
/// the only part of an audit that can be exercised without a zone to call.
fn audit_inputs(
	world: &mut World,
	entity: Entity,
	zone_id: &str,
) -> Result<(Vec<DeclaredRecord>, Vec<AllowedRecord>, Vec<SmolStr>)> {
	let (scope, names) = world
		.entity(entity)
		.get::<ZoneAudit>()
		.map(|audit| (audit.scope, audit.names.clone()))
		.unwrap_or_default();
	let (declared, allowed) = match scope {
		ZoneAuditScope::Stack => {
			let (.., config) = RenderScope::render(world, entity)?.finish()?;
			// every audit declared under this stack, so the list is stated
			// once wherever it reads best
			let allowed = world
				.with_state::<(StackQuery, Query<&ZoneAudit>), _>(
					|(stacks, audits)| -> Result<_> {
						stacks
							.declared(entity)?
							.into_iter()
							.filter_map(|child| audits.get(child).ok())
							.flat_map(|audit| audit.allowed.iter().cloned())
							.collect::<Vec<_>>()
							.xok()
					},
				)?;
			// unfiltered: a stack-scoped audit is asking about its own records,
			// and it has always answered for whichever zone they name.
			let mut declared = declared_records(&config, None);
			declared.extend(worker_domains(world, Some(entity), None)?);
			(declared, allowed)
		}
		ZoneAuditScope::Zone => {
			// every stack in the world, each seeded its own scope, so a block
			// still contributes to the stack it was authored under.
			let mut declared = Vec::new();
			for scope in RenderScope::render_all(world)? {
				let (.., config) = scope.finish()?;
				declared.extend(declared_records(&config, Some(zone_id)));
			}
			declared.extend(worker_domains(world, None, Some(zone_id))?);
			// and every allowlist in the world, for the same reason the stack
			// scope reads every audit under its stack: an entry is a decision
			// about the ZONE, so it counts wherever it reads best.
			let allowed = world.with_state::<Query<&ZoneAudit>, _>(|audits| {
				audits
					.iter()
					.flat_map(|audit| audit.allowed.iter().cloned())
					.collect::<Vec<_>>()
			});
			(declared, allowed)
		}
	};
	(declared, allowed, names).xok()
}

/// One record as the zone holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ZoneRecord {
	id: String,
	name: String,
	kind: String,
	content: String,
}

/// One record as the stack declares it: a name that may carry an interpolation,
/// and a type, empty for any.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DeclaredRecord {
	name: String,
	kind: String,
}

impl DeclaredRecord {
	fn matches(&self, name: &str, kind: &str) -> bool {
		(self.kind.is_empty() || self.kind == kind)
			&& name_matches(&self.name, name)
	}
}

/// The hosts each `CloudflareWorkerBlock` publishes as custom domains, its
/// [`DnsRecord`] children the stage names, which the apply never emits:
/// wrangler creates each with the upload, of whatever type it chooses, so a
/// declared host matches any. Those under `scope`'s stack when given, those
/// whose stack's zone is `zone_id` when given.
fn worker_domains(
	world: &mut World,
	scope: Option<Entity>,
	zone_id: Option<&str>,
) -> Result<Vec<DeclaredRecord>> {
	cfg_if! {
		if #[cfg(feature = "cloudflare_block")] {
			world.with_state::<(
				StackQuery,
				DnsRecords,
				Query<Entity, With<CloudflareWorkerBlock>>,
			), _>(|(stacks, records, workers)| -> Result<_> {
				let in_scope = scope
					.map(|entity| stacks.declared(entity))
					.transpose()?;
				workers
					.iter()
					.filter(|worker| {
						in_scope.as_ref().is_none_or(|set| set.contains(worker))
					})
					.filter(|worker| {
						zone_id.is_none_or(|zone_id| {
							stacks
								.resolve(*worker)
								.cloudflare_zone()
								.is_ok_and(|zone| zone.id == zone_id)
						})
					})
					.flat_map(|worker| records.published(worker))
					.map(|record| DeclaredRecord {
						name: record.authority.to_string(),
						kind: String::new(),
					})
					.collect::<Vec<_>>()
					.xok()
			})
		} else {
			let _ = (world, scope, zone_id);
			Vec::new().xok()
		}
	}
}

/// Every Cloudflare record the config emits.
///
/// Read off the emitted config rather than restated, so the audit and the apply
/// cannot disagree about what this stack owns: a block that adds a record is
/// audited the moment it is declared, with nothing else to remember.
///
/// `zone_id` filters the declarations to the zone being audited, which a
/// zone-scoped run needs: it unions every stack in the world, and a stack
/// publishing into a DIFFERENT zone declares nothing about this one. `None`
/// takes them all, which is what a stack-scoped run has always done.
fn declared_records(
	config: &terra::Config,
	zone_id: Option<&str>,
) -> Vec<DeclaredRecord> {
	CloudflareDnsRecords::of(config, zone_id)
		.iter()
		.filter_map(|record| {
			Some(DeclaredRecord {
				name: to_pattern(record["name"].as_str().ok()?),
				kind: record["type"].as_str().ok()?.to_string(),
			})
		})
		.collect()
}

/// Turn a declared name into a match pattern: an interpolation whose value is
/// only known after apply (a computed or enrolment-minted DKIM selector)
/// becomes a `*` label.
///
/// The alternative is reading the applied state to resolve them, which would
/// make the audit useless before the first apply, which is exactly when a stray
/// record does the most damage.
fn to_pattern(name: &str) -> String {
	let mut pattern = String::with_capacity(name.len());
	let mut rest = name;
	while let Some(start) = rest.find("${") {
		pattern.push_str(&rest[..start]);
		pattern.push('*');
		match rest[start..].find('}') {
			Some(end) => rest = &rest[start + end + 1..],
			None => return pattern,
		}
	}
	pattern.push_str(rest);
	pattern
}

/// Whether `name` matches `pattern`, through the shared [`GlobPattern`] engine
/// rather than a wildcard matcher of the audit's own.
///
/// Both sides are normalised first, because Cloudflare returns names in its
/// normalisation (`MAIL.beetmash.com.`) and a declaration writes them in ours.
///
/// [`GlobPattern::new`] rejects exactly one thing, an unterminated `[` character
/// class, which no DNS name and no terraform-derived pattern can contain.
fn name_matches(pattern: &str, name: &str) -> bool {
	GlobPattern::new(&normalize(pattern)).matches(&normalize(name))
}

/// A record name as matching sees it: lowercase and without the root label.
fn normalize(name: &str) -> String {
	name.trim_end_matches('.').to_ascii_lowercase()
}

/// Every record in the zone, paged through to the end. Paging is not optional:
/// the default page is 100 and a zone that outgrew it would report every record
/// past the first page as absent and every one in it as fine.
async fn list_records(zone_id: &str, token: &str) -> Result<Vec<ZoneRecord>> {
	const PER_PAGE: usize = 100;
	let mut records = Vec::new();
	for page in 1.. {
		let json = cloudflare_api_ext::send(
			Request::get(format!(
				"{API_BASE}/zones/{zone_id}/dns_records?per_page={PER_PAGE}&page={page}"
			))
			.with_auth_bearer(token),
			&format!("listing zone {zone_id}"),
		)
		.await?;
		let page_records = json["result"]
			.as_list()
			.ok()
			.cloned()
			.unwrap_or_default()
			.iter()
			.map(|record| ZoneRecord {
				id: record["id"].as_str().ok().unwrap_or_default().to_string(),
				name: record["name"]
					.as_str()
					.ok()
					.unwrap_or_default()
					.to_string(),
				kind: record["type"]
					.as_str()
					.ok()
					.unwrap_or_default()
					.to_string(),
				content: record["content"]
					.as_str()
					.ok()
					.unwrap_or_default()
					.to_string(),
			})
			.collect::<Vec<_>>();
		let complete = page_records.len() < PER_PAGE;
		records.extend(page_records);
		if complete {
			break;
		}
	}
	Ok(records)
}

async fn delete_record(zone_id: &str, token: &str, id: &str) -> Result {
	cloudflare_api_ext::send_optional(
		Request::delete(format!("{API_BASE}/zones/{zone_id}/dns_records/{id}"))
			.with_auth_bearer(token),
		&format!("deleting record {id}"),
	)
	.await
	.map(|_| ())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn staging() -> MailDomainBlock {
		MailDomainBlock::new("stalwart.beetmash.com", "mail.beetmash.com")
			.with_mailbox(Mailbox::new("pete"))
	}

	/// A second mail domain, for the sibling stack a zone-scoped audit must see.
	fn news() -> MailDomainBlock {
		MailDomainBlock::new("news.beetmash.com", "mail.beetmash.com")
			.with_mailbox(Mailbox::new("pete"))
	}

	/// The `beetmash.com` zone with `id`, as a stack declares it.
	fn zone(id: &str) -> CloudflareZone {
		CloudflareZone::new("beetmash.com", id)
	}

	/// A world with the plugin, the launch and a package identity: the same seeding
	/// `RenderScope::test_render_stack` does, for a test that needs SEVERAL
	/// stack roots rather than one.
	fn infra_world() -> (World, TempDir) {
		let (deployment, dir) = Deployment::default_local();
		let mut world = InfraPlugin.into_world();
		world.insert_resource(deployment);
		world.init_resource::<RuntimeConfig>();
		(world, dir)
	}

	/// Two sibling stacks, the second publishing into `news_zone`, plus a
	/// zone-scoped audit sitting OUTSIDE both — the entry-level shape, where the
	/// zone belongs to no stack.
	fn two_stacks(news_zone: &str) -> (World, Entity, TempDir) {
		let (mut world, dir) = infra_world();
		world.spawn((
			Stack::new(stack_name!("beetmash-mail")),
			AwsRegion::new(Stack::TEST_AWS_REGION),
			zone("zone1"),
			children![(staging(), SesRelay::default())],
		));
		world.spawn((
			Stack::new(stack_name!("beetmash-news")),
			AwsRegion::new(Stack::TEST_AWS_REGION),
			zone(news_zone),
			children![(news(), SesRelay::default())],
		));
		let audit = world.spawn(ZoneAudit::zone_scoped()).id();
		world.flush();
		(world, audit, dir)
	}

	/// Whether `records` covers `name`/`kind`.
	fn covers(records: &[DeclaredRecord], name: &str, kind: &str) -> bool {
		records.iter().any(|record| record.matches(name, kind))
	}

	/// A `Zone`-scoped audit unions every stack in the world, so a sibling
	/// stack's records are DECLARATIONS rather than strays — and the allowlist
	/// that used to restate them can be empty.
	#[beet_core::test]
	fn zone_scope_sees_every_stack() {
		let (mut world, audit, _dir) = two_stacks("zone1");
		let (declared, allowed, names) =
			audit_inputs(&mut world, audit, "zone1").unwrap();
		names.xpect_empty();
		covers(&declared, "stalwart.beetmash.com", "MX").xpect_true();
		covers(&declared, "news.beetmash.com", "MX").xpect_true();
		// nothing had to be allowlisted to get there
		allowed.is_empty().xpect_true();
	}

	/// An audit limited to its names answers for nothing outside them: a
	/// record another entry owns is never its stray, and one under its names
	/// that no stack declares is.
	#[beet_core::test]
	fn names_limit_what_an_audit_answers_for() {
		let (mut world, audit, _dir) = two_stacks("zone1");
		world.entity_mut(audit).insert(ZoneAudit {
			names: vec![
				"news.beetmash.com".into(),
				"*.news.beetmash.com".into(),
			],
			..ZoneAudit::zone_scoped()
		});
		let (declared, allowed, names) =
			audit_inputs(&mut world, audit, "zone1").unwrap();
		let record = |name: &str, kind: &str| ZoneRecord {
			id: name.into(),
			name: name.into(),
			kind: kind.into(),
			content: "x".into(),
		};
		let live = [
			// declared, under its names
			record("news.beetmash.com", "MX"),
			// a stray under its names
			record("old.news.beetmash.com", "A"),
			// another entry's, unrecorded here and never its to judge
			record("www.beetmash.com", "A"),
		]
		.into_iter()
		.filter(|record| answers_for(&names, &record.name))
		.collect::<Vec<_>>();
		strays(&live, &declared, &allowed)
			.into_iter()
			.map(|record| record.name.as_str())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["old.news.beetmash.com"]);
		// unlimited, the other entry's record is a stray too
		answers_for(&[], "www.beetmash.com").xpect_true();
	}

	/// The default scope is unchanged: an audit under a stack sees that stack
	/// and no other, which is what every existing deploy tail means by it.
	#[beet_core::test]
	fn stack_scope_sees_only_its_own_stack() {
		let (mut world, _dir) = infra_world();
		let mail = world
			.spawn((
				Stack::new(stack_name!("beetmash-mail")),
				AwsRegion::new(Stack::TEST_AWS_REGION),
				zone("zone1"),
				children![(staging(), SesRelay::default())],
			))
			.id();
		// the audit sits UNDER the mail stack, the deploy-tail shape
		let audit = world.spawn((ChildOf(mail), ZoneAudit::default())).id();
		world.spawn((
			Stack::new(stack_name!("beetmash-news")),
			AwsRegion::new(Stack::TEST_AWS_REGION),
			zone("zone1"),
			children![(news(), SesRelay::default())],
		));
		world.flush();
		let (declared, ..) = audit_inputs(&mut world, audit, "zone1").unwrap();
		covers(&declared, "stalwart.beetmash.com", "MX").xpect_true();
		// the sibling stack's domain is invisible, hence the allowlist rows the
		// zone scope exists to retire.
		covers(&declared, "news.beetmash.com", "MX").xpect_false();
	}

	/// A stack publishing into a DIFFERENT zone declares nothing about this
	/// one, so its records neither count as declared nor silence a stray.
	#[beet_core::test]
	fn zone_scope_ignores_other_zones() {
		let (mut world, audit, _dir) = two_stacks("zone2");
		let (declared, ..) = audit_inputs(&mut world, audit, "zone1").unwrap();
		covers(&declared, "stalwart.beetmash.com", "MX").xpect_true();
		covers(&declared, "news.beetmash.com", "MX").xpect_false();
	}

	/// An allowlist entry is a decision about the ZONE, so a zone-scoped audit
	/// gathers every one in the world rather than only its own.
	#[beet_core::test]
	fn zone_scope_gathers_every_allowlist() {
		let (mut world, audit, _dir) = two_stacks("zone1");
		world.spawn(
			ZoneAudit::default()
				.with_allowed_name("mta-sts.beetmash.com", "wrangler"),
		);
		world.flush();
		let (_, allowed, _) = audit_inputs(&mut world, audit, "zone1").unwrap();
		allowed
			.iter()
			.any(|allowed| allowed.matches("mta-sts.beetmash.com", "CNAME"))
			.xpect_true();
	}

	fn declared() -> Vec<DeclaredRecord> {
		let (scope, _dir) =
			RenderScope::test_render_zoned("beetmash.com", |parent| {
				// relayed through SES, whose selector tokens are the computed names
				// this pattern matching exists for
				parent.spawn((staging(), SesRelay::default()));
			});
		declared_records(&scope.finish().unwrap().2, None)
	}

	/// The declared set comes off the emitted config, so a block that adds a
	/// record is audited without the audit being edited.
	#[beet_core::test]
	fn the_declared_set_is_read_from_the_config() {
		let declared = declared();
		let matches = |name: &str, kind: &str| {
			declared.iter().any(|record| record.matches(name, kind))
		};
		matches("stalwart.beetmash.com", "MX").xpect_true();
		matches("stalwart.beetmash.com", "TXT").xpect_true();
		matches("_dmarc.stalwart.beetmash.com", "TXT").xpect_true();
		matches("_jmap._tcp.stalwart.beetmash.com", "SRV").xpect_true();
		// never the apex: a stack that declared one would be taking mail off
		// whoever serves it today.
		matches("beetmash.com", "MX").xpect_false();
	}

	/// A DKIM selector's token is computed by SES and unknown until apply, so
	/// the name is matched on the part that IS known. Without this the audit is
	/// useless before the first apply, which is when a stray record is most
	/// dangerous.
	#[beet_core::test]
	fn computed_selectors_match_as_patterns() {
		let declared = declared();
		declared
			.iter()
			.any(|record| {
				record.matches(
					"abcdef123._domainkey.stalwart.beetmash.com",
					"CNAME",
				)
			})
			.xpect_true();
		// and the pattern is a label, not a free-for-all across the zone
		declared
			.iter()
			.any(|record| record.matches("anything.beetmash.com", "CNAME"))
			.xpect_false();
	}

	/// A comail selector's stem is minted at enrolment rather than computed by
	/// the apply, but it reaches the config the same way (as a variable
	/// reference) and so matches by the same wildcard. The two selectors are
	/// `TXT` and differ by ONE letter before the label break, which is exactly
	/// the case a pattern that swallowed the whole label would get wrong.
	#[beet_core::test]
	fn enrolled_selectors_match_as_patterns() {
		let (scope, _dir) =
			RenderScope::test_render_zoned("beetmash.com", |parent| {
				parent.spawn((staging(), ComailRelay::default()));
			});
		let declared = declared_records(&scope.finish().unwrap().2, None);
		for name in [
			"atmos20260904r._domainkey.stalwart.beetmash.com",
			"atmos20260904e._domainkey.stalwart.beetmash.com",
		] {
			declared
				.iter()
				.any(|record| record.matches(name, "TXT"))
				.xpect_true();
		}
		// ..and the stem is not a licence for every selector in the zone: an
		// incumbent provider's own selector is still a stray
		declared
			.iter()
			.any(|record| {
				record.matches("fm1._domainkey.stalwart.beetmash.com", "TXT")
			})
			.xpect_false();
	}

	/// An interpolation collapses to a wildcard wherever it appears, including
	/// several in one name.
	#[beet_core::test]
	fn interpolations_become_wildcards() {
		to_pattern("${a}._domainkey.x.com").xpect_eq("*._domainkey.x.com");
		to_pattern("plain.x.com").xpect_eq("plain.x.com");
		to_pattern("${a}.${b}.x.com").xpect_eq("*.*.x.com");
	}

	/// Matching is case- and trailing-dot-insensitive, since Cloudflare returns
	/// names in its own normalisation and a declaration writes them in ours.
	#[beet_core::test]
	fn names_match_regardless_of_case_or_root_label() {
		name_matches("mail.beetmash.com", "MAIL.beetmash.com.").xpect_true();
		name_matches("mail.beetmash.com", "other.beetmash.com").xpect_false();
	}

	/// Matching runs on the shared glob engine rather than a matcher of the
	/// audit's own, so the allowlist accepts what every other beet glob does.
	/// `*` crosses label boundaries there, which widens `*.x.com` from one label
	/// to any depth — deliberate, since an allowlist entry is a decision about a
	/// NAME and a deeper name under it is the same decision.
	#[beet_core::test]
	fn matching_is_glob() {
		name_matches("_*.beetmash.com", "_dmarc.beetmash.com").xpect_true();
		name_matches("fm?._domainkey.x.com", "fm1._domainkey.x.com")
			.xpect_true();
		name_matches("fm?._domainkey.x.com", "fm12._domainkey.x.com")
			.xpect_false();
		// a star crosses the dot: a subdomain of an allowed name is allowed
		name_matches("*.beetmash.com", "a.b.beetmash.com").xpect_true();
		// but the literal parts still have to be there
		name_matches("*._domainkey.beetmash.com", "www.beetmash.com")
			.xpect_false();
	}

	/// The allowlist is what keeps an audit during staging silent rather than
	/// screaming about the third party's live mail. It is scoped: their apex
	/// records are allowed, a stray one at a name they do not own is not.
	#[beet_core::test]
	fn third_party_mail_is_allowed_only_where_it_lives() {
		let audit = ZoneAudit::default().with_third_party_mail(
			"beetmash.com",
			"fastmail, live until cutover",
		);
		let allows = |name: &str, kind: &str| {
			audit
				.allowed
				.iter()
				.any(|allowed| allowed.matches(name, kind))
		};
		allows("beetmash.com", "MX").xpect_true();
		allows("beetmash.com", "TXT").xpect_true();
		allows("fm1._domainkey.beetmash.com", "CNAME").xpect_true();
		// their selectors, not a licence for every cname in the zone
		allows("dev.beetmash.com", "CNAME").xpect_false();
		// and not our own mail domain's records, which the stack must declare
		allows("stalwart.beetmash.com", "MX").xpect_false();
	}

	/// A name owned wholesale by something terraform never sees (a worker's
	/// custom domain, provisioned by wrangler with its own certificate) is
	/// allowed by name rather than by type.
	#[beet_core::test]
	fn a_name_can_be_allowed_whatever_its_type() {
		let audit = ZoneAudit::default().with_allowed_name(
			"mta-sts.stalwart.beetmash.com",
			"wrangler custom domain",
		);
		let allowed = &audit.allowed[0];
		allowed
			.matches("mta-sts.stalwart.beetmash.com", "CNAME")
			.xpect_true();
		allowed
			.matches("mta-sts.stalwart.beetmash.com", "AAAA")
			.xpect_true();
		allowed
			.matches("mta-sts.news.beetmash.com", "CNAME")
			.xpect_false();
	}
}
