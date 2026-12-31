//! `<AtprotoLexiconBlock/>`: the DNS records naming the account that
//! publishes beet's lexicons under a domain.
//!
//! A lexicon resolves by its NSID's authority: `org.beet.scene`'s is
//! `beet.org`, and `_lexicon.beet.org` holding `did=did:plc:...` names the
//! account whose public repo holds the lexicon as a
//! `com.atproto.lexicon.schema` record. A resolver never walks up to a parent
//! domain, so every authority a set's lexicons are named under takes its own
//! record, the space types' `_lexicon.space.beet.org` and the
//! analytics tables' `_lexicon.net.beet.org` beside it.
//! The block declares them, `<AtprotoLexiconPublish/>` writes the lexicons,
//! and `<AtprotoLexiconProbe/>` resolves each the way a stranger does.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Beet's lexicons named under `domain` ([`LexiconSet::beet`]), its
/// analytics tables' among them ([`AnalyticsStore::collections`]), each
/// authority's `_lexicon` TXT record naming the declared account:
///
/// ```html
/// <AtprotoAccount bx:ref="beetmania" actor="actors/beetmania.md"/>
/// <AtprotoLexiconBlock domain="beetmania.beet.org" stage="prod" account=$entity:beetmania/>
/// ```
///
/// `beet.org` names beet's own `org.beet.*`; any other domain the same
/// lexicons under its reversed authority, `beetmania.beet.org` the rehearsal's
/// `org.beet.beetmania.*`, which resolve through `_lexicon.beetmania.beet.org`,
/// `_lexicon.net.beetmania.beet.org` and `_lexicon.space.beetmania.beet.org`.
#[derive(Debug, Clone, Get, SetWith, Component, Reflect, MapEntities)]
#[reflect(Component, Default, MapEntities)]
#[component(immutable, on_insert = ErasedBlock::on_insert::<Self>,
	on_remove = ErasedBlock::on_remove
)]
pub struct AtprotoLexiconBlock {
	/// The domain the lexicons are named under, reversed, ie `beet.org` for
	/// `org.beet.*`.
	domain: SmolStr,
	/// The `<AtprotoAccount/>` whose public repo publishes them.
	#[entities]
	#[set_with(skip)]
	account: Entity,
	/// The zone the records are published into, see
	/// [`AtprotoHandleBlock`]'s.
	#[get(skip)]
	#[set_with(unwrap_option)]
	dns: Option<DnsProvider>,
	/// The stage that owns these names, the one whose deploy may publish
	/// them: a second stage publishing a second `did=` record at a name is a
	/// lexicon that resolves to neither. Empty means no guard.
	#[set_with(unwrap_option, into)]
	stage: Option<StageName>,
}

impl Default for AtprotoLexiconBlock {
	fn default() -> Self {
		Self {
			domain: default(),
			account: Entity::PLACEHOLDER,
			dns: None,
			stage: None,
		}
	}
}

impl AtprotoLexiconBlock {
	/// The resource-label prefix every lexicon record composes under, ie the
	/// `lexicon-space` behind `beet-org--lexicon-space`.
	pub const RECORD_LABEL: &'static str = "lexicon";

	/// Beet's lexicons under `domain`, published by the account declared on
	/// `account`.
	pub fn new(domain: impl Into<SmolStr>, account: Entity) -> Self {
		Self {
			domain: domain.into(),
			account,
			..default()
		}
	}

	/// The lexicons this block names the publisher of: beet's, and the
	/// analytics tables', whose crate `beet_core` cannot name.
	pub fn lexicons(&self) -> Result<LexiconSet> {
		LexiconSet::beet(&self.domain, AnalyticsStore::collections())
	}

	/// The authority the lexicons are named under, ie `org.beet` of
	/// `beet.org`: every id this block publishes lies under it.
	pub fn authority(&self) -> String { Nsid::authority_of(&self.domain) }

	/// The provider the records are published through: the declared one,
	/// else Cloudflare records in the stack's `CloudflareZone` holding the
	/// domain.
	pub fn resolved_dns(&self) -> DnsProvider {
		self.dns
			.clone()
			.unwrap_or_else(|| DnsProvider::cloudflare(self.domain.clone()))
	}

	/// Whether this stage may publish these names.
	pub fn owns_names(&self, stack: &ResolvedStack) -> bool {
		self.stage
			.as_ref()
			.is_none_or(|owner| owner == stack.stage())
	}

	/// The domain with its dots as hyphens, ie `beet-org`.
	pub fn slug(&self) -> String { self.domain.replace('.', "-") }

	/// The declared account, an error naming the domain when the entity is
	/// none.
	pub fn publisher<'a>(
		&self,
		accounts: &'a Query<&AtprotoIdentity>,
	) -> Result<&'a AtprotoIdentity> {
		accounts.get(self.account).map_err(|_| {
			bevyhow!(
				"'{}' names entity {} as its lexicons' publisher, which holds \
				 no `AtprotoIdentity`: name an `<AtprotoAccount/>`, whose \
				 `actor`'s document or its own tag gives one",
				self.domain,
				self.account
			)
		})
	}

	/// Each `_lexicon` record and the terraform label it composes under,
	/// one per authority the lexicons are named under.
	pub fn records(&self) -> Result<Vec<(String, String)>> {
		DnsProvider::validate_label(&self.slug(), "lexicon domain")?;
		let suffix = format!(".{}", self.domain);
		self.lexicons()?
			.lexicon_records()
			.into_iter()
			.map(|record| {
				let sub = record
					.strip_prefix("_lexicon.")
					.and_then(|name| name.strip_suffix(&suffix))
					.map(|sub| sub.replace('.', "-"));
				let label = match sub {
					Some(sub) => {
						format!("{}--{}-{sub}", self.slug(), Self::RECORD_LABEL)
					}
					None => format!("{}--{}", self.slug(), Self::RECORD_LABEL),
				};
				(label, record)
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// The [`DeployRender`] render system, registered by [`InfraPlugin`]:
	/// one TXT record per authority for each block whose stage owns it.
	pub(crate) fn render(
		mut scopes: AncestorQuery<&mut RenderScope>,
		stacks: StackQuery,
		blocks: Query<(Entity, &AtprotoLexiconBlock)>,
		accounts: Query<&AtprotoIdentity>,
	) {
		for (entity, block) in blocks.iter() {
			let Ok(mut scope) = scopes.get_mut(entity) else {
				continue;
			};
			let stack = stacks.resolve(entity);
			let (_deployment, config) = scope.cx();
			if let Err(err) = block
				.publisher(&accounts)
				.and_then(|account| block.emit(&stack, config, &account.did))
			{
				scope.error(bevyhow!(
					"AtprotoLexiconBlock '{}': {err}",
					block.domain
				));
			}
		}
	}

	/// One TXT record per authority, or none for a stage that does not own
	/// these names.
	fn emit(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		did: &Did,
	) -> Result {
		let records = self.records()?;
		if !self.owns_names(stack) {
			warn!(
				"stage '{}' does not own '{}', so its lexicon records are not \
				 published",
				stack.stage(),
				self.domain
			);
			return Ok(());
		}
		let dns = self.resolved_dns();
		for (label, name) in records {
			dns.emit_txt(stack, config, &label, &name, &format!("did={did}"))?;
		}
		Ok(())
	}
}

impl Block for AtprotoLexiconBlock {
	/// The name this block is known by is its domain.
	fn label(&self) -> &SmolStr { &self.domain }
}

/// The deploy tree a lexicon step reads: the stack traversal, the blocks
/// naming each set's publisher, and the accounts they name.
#[derive(SystemParam)]
pub struct AtprotoLexiconQuery<'w, 's> {
	stacks: StackQuery<'w, 's>,
	blocks: Query<'w, 's, &'static AtprotoLexiconBlock>,
	accounts: Query<'w, 's, &'static AtprotoIdentity>,
	pds: PdsQuery<'w, 's>,
}

/// One block's lexicons as a step sees them: the set, the authority it lies
/// under, its publisher's did and public repo, and whether this stage
/// publishes its records.
#[derive(Clone)]
pub struct DeclaredLexicons {
	/// The lexicons.
	pub lexicons: LexiconSet,
	/// The authority every id lies under, ie `org.beet`.
	pub authority: String,
	/// The publisher.
	pub did: Did,
	/// The publisher's public repo.
	pub pds: Pds,
	/// Whether this stage owns the `_lexicon` records, so a probe asserts
	/// they resolve.
	pub owned: bool,
}

impl AtprotoLexiconQuery<'_, '_> {
	/// Every block declared under `entity`'s stack, shaped to pass directly
	/// to [`AsyncEntity::with_world`].
	pub fn declared(
		world: &mut World,
		entity: Entity,
	) -> Result<Vec<DeclaredLexicons>> {
		world
			.with_state::<AtprotoLexiconQuery, _>(|query| query.resolve(entity))
	}

	fn resolve(&self, entity: Entity) -> Result<Vec<DeclaredLexicons>> {
		let (_, stack) = self.stacks.root(entity)?;
		let mut declared = Vec::new();
		for block in self
			.stacks
			.declared(entity)?
			.iter()
			.filter_map(|child| self.blocks.get(*child).ok())
		{
			let account = block.publisher(&self.accounts)?;
			declared.push(DeclaredLexicons {
				lexicons: block.lexicons()?,
				authority: block.authority(),
				did: account.did.clone(),
				pds: self.pds.get(block.account)?,
				owned: block.owns_names(&stack),
			});
		}
		declared.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	const PUBLISHER: &str = "did:plc:7bxw2ljdoqcny4rio7oiqsru";

	/// The `(label, name, content)` of every record `domain`'s block renders
	/// under `stack`, sorted by name.
	fn rendered(
		stack: Stack,
		domain: &str,
		block: impl FnOnce(AtprotoLexiconBlock) -> AtprotoLexiconBlock,
	) -> Vec<(String, String, String)> {
		let domain = domain.to_string();
		let (scope, _dir) = RenderScope::test_render_stack(
			(
				stack,
				AwsRegion::new("us-west-2"),
				CloudflareZone::new("beet.org", "zone123"),
			),
			|parent| {
				let account = parent
					.spawn((
						AtprotoAccount::default(),
						AtprotoIdentity::new(
							"beetmania.beet.org",
							Did::parse(PUBLISHER).unwrap(),
						),
					))
					.id();
				parent.spawn(block(AtprotoLexiconBlock::new(domain, account)));
			},
		);
		let json = scope.finish().unwrap().2.to_json();
		let Some(Value::Map(records)) = json
			.get("resource")
			.and_then(|resource| resource.get("cloudflare_dns_record"))
		else {
			return Vec::new();
		};
		let mut records = records
			.iter()
			.map(|(label, record)| {
				let field = |key: &str| {
					record
						.get(key)
						.and_then(|item| item.as_str().ok())
						.unwrap_or_default()
						.to_string()
				};
				(label.to_string(), field("name"), field("content"))
			})
			.collect::<Vec<_>>();
		records.sort_by(|a, b| a.1.cmp(&b.1));
		records
	}

	/// Every lexicon the rehearsal publishes resolves through a record the
	/// block declares, naming the publisher: `org.beet.beetmania.scene`
	/// through `_lexicon.beetmania.beet.org`, the space type
	/// `org.beet.beetmania.space.package` through its own.
	#[beet_core::test]
	fn every_lexicon_resolves_through_a_declared_record() {
		let records = rendered(
			Stack::new(stack_name!("social")).with_stage(StageName::PROD),
			"beetmania.beet.org",
			|block| block.with_stage(StageName::PROD),
		);
		records
			.iter()
			.map(|(label, name, content)| {
				(label.as_str(), name.as_str(), content.as_str())
			})
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				(
					"social__prod__beetmania_beet_org_lexicon",
					"_lexicon.beetmania.beet.org",
					"did=did:plc:7bxw2ljdoqcny4rio7oiqsru",
				),
				(
					"social__prod__beetmania_beet_org_lexicon_net",
					"_lexicon.net.beetmania.beet.org",
					"did=did:plc:7bxw2ljdoqcny4rio7oiqsru",
				),
				(
					"social__prod__beetmania_beet_org_lexicon_space",
					"_lexicon.space.beetmania.beet.org",
					"did=did:plc:7bxw2ljdoqcny4rio7oiqsru",
				),
			]);
		let names = records
			.iter()
			.map(|(_, name, _)| name.clone())
			.collect::<Vec<_>>();
		let lexicons =
			AtprotoLexiconBlock::new("beetmania.beet.org", Entity::PLACEHOLDER)
				.lexicons()
				.unwrap();
		for doc in lexicons.docs() {
			names.contains(&doc.id.lexicon_record()).xpect_true();
		}
		for id in [
			"org.beet.beetmania.space.package",
			"org.beet.beetmania.space.home",
			"org.beet.beetmania.net.analyticsEvent",
			"org.beet.beetmania.net.analyticsRollup",
		] {
			lexicons.get(id).xpect_some();
		}
	}

	/// Only the owning stage publishes the records.
	#[beet_core::test]
	fn only_the_owning_stage_publishes() {
		let owned =
			|block: AtprotoLexiconBlock| block.with_stage(StageName::PROD);
		rendered(
			Stack::new(stack_name!("social")).with_stage(StageName::DEV),
			"beet.org",
			owned,
		)
		.xpect_eq(Vec::new());
		rendered(
			Stack::new(stack_name!("social")).with_stage(StageName::PROD),
			"beet.org",
			owned,
		)
		.into_iter()
		.map(|(_, name, _)| name)
		.collect::<Vec<_>>()
		.xpect_eq(vec![
			"_lexicon.beet.org".to_string(),
			"_lexicon.net.beet.org".to_string(),
			"_lexicon.space.beet.org".to_string(),
		]);
	}

	/// The block authors from markup, its account named by `bx:ref`.
	#[beet_core::test]
	fn spawns_by_tag() {
		let mut world =
			(AsyncPlugin, ScenePlugin, RecordPlugin, InfraPlugin).into_world();
		BsxParser::spawn(
			&mut world,
			&format!(
				r#"<Entity>
					<AtprotoAccount bx:ref="beetmania" {{AtprotoIdentity{{handle:"beetmania.beet.org", did:"{PUBLISHER}"}}}}/>
					<AtprotoLexiconBlock domain="beetmania.beet.org" stage="prod" account=$entity:beetmania/>
					<AtprotoLexiconPublish/>
					<AtprotoLexiconProbe/>
				</Entity>"#
			),
		)
		.unwrap();
		world.flush();
		let block = world
			.query::<&AtprotoLexiconBlock>()
			.single(&world)
			.unwrap()
			.clone();
		block.authority().xpect_eq("org.beet.beetmania");
		world
			.run_system_once(move |accounts: Query<&AtprotoIdentity>| {
				block.publisher(&accounts).unwrap().did.clone()
			})
			.unwrap()
			.xpect_eq(Did::parse(PUBLISHER).unwrap());
		world
			.query::<&AtprotoLexiconPublish>()
			.single(&world)
			.unwrap();
		world
			.query::<&AtprotoLexiconProbe>()
			.single(&world)
			.unwrap();
	}
}
