//! The declared accounts a verb over a package acts as.
use beet::prelude::*;

/// Whose package a verb over one acts on, the package's folder's own local
/// account unless `--account` names a declared one.
#[derive(Default, Reflect)]
pub(crate) struct AccountParams {
	/// The declared `<AtprotoAccount/>` whose package it is, a person's or a
	/// group's, by handle or did. The folder's own `.beet/pds/` when absent.
	account: Option<SmolStr>,
	/// The declared account of the member working on a group's package, whose
	/// own repo within it holds their branches. The one other account that
	/// signs in when absent.
	member: Option<SmolStr>,
}

/// The accounts a verb over a package acts as.
pub(crate) struct PackageAccount {
	/// The account whose package it is.
	pub account: Pds,
	/// Whose own repo within a group's package it compiles into, `None` on a
	/// person's own.
	pub member: Option<Pds>,
}

impl PackageAccount {
	/// The accounts `params` names, `None` where it names none.
	///
	/// ## Errors
	/// Errors where one is not declared, and where the account is a group's
	/// and which member acts is left to guess.
	pub async fn of(
		cx: &ActionContext<RequestParts>,
		params: &AccountParams,
	) -> Result<Option<Self>> {
		let Some(name) = params.account.clone() else {
			return match &params.member {
				Some(member) => bevybail!(
					"`--member={member}` works on a group's package: name the \
					 group, `--account`"
				),
				None => Ok(None),
			};
		};
		let account = declared_account(cx, name.clone()).await?;
		// a member named needs no session of the group's own
		if let Some(member) = params.member.clone() {
			return Self {
				account,
				member: declared_account(cx, member).await?.xsome(),
			}
			.xsome()
			.xok();
		}
		let member = match account.is_group().await? {
			true => sole_other(cx, account.did().clone()).await?.xsome(),
			false => None,
		};
		Self { account, member }.xsome().xok()
	}
}

/// The repo handle of the declared account `name`, by handle or did.
pub(crate) async fn declared_account(
	cx: &ActionContext<RequestParts>,
	name: SmolStr,
) -> Result<Pds> {
	cx.world()
		.with_state::<(AtprotoAccountQuery, Query<&Pds>), _>(
			move |(accounts, repos)| {
				let (entity, ..) = accounts.by_handle(&name)?;
				repos.get(entity)?.clone().xok()
			},
		)
		.await
}

/// The one declared account but `group` that signs in: the member acting on
/// its package.
async fn sole_other(
	cx: &ActionContext<RequestParts>,
	group: Did,
) -> Result<Pds> {
	cx.world()
		.with_state::<(AtprotoAccountQuery, Query<&Pds>), _>(
			move |(accounts, repos)| {
				let others = accounts
					.iter()
					.filter(|(_, account, identity)| {
						account.secret().is_some() && identity.did != group
					})
					.collect::<Vec<_>>();
				let [(entity, ..)] = others.as_slice() else {
					bevybail!(
						"{group} is a group, whose members each compile into \
						 their own repo of its packages: name yours, \
						 `--member`, one of the declared accounts that sign \
						 in: {}",
						others
							.iter()
							.map(|(_, _, identity)| identity.handle.as_str())
							.collect::<Vec<_>>()
							.join(", ")
					);
				};
				repos.get(*entity)?.clone().xok()
			},
		)
		.await
}

#[cfg(all(test, feature = "infra", feature = "pds_host"))]
mod test {
	use beet::prelude::*;

	const PUBLISHER: &str = "actors/beetmania.md";
	const SESSION: SecretRef =
		SecretRef::new_static("BEETMANIA_BEET_ORG_OAUTH");

	/// A copy of Beetmania whose publisher is an account of `provider`'s,
	/// known by `handle`, its session kept in `secrets`: loaded as the binary
	/// loads it, its deploy machinery with it.
	async fn beetmania(
		provider: &TestPds,
		handle: &str,
		secrets: SecretStore,
	) -> Result<(World, TempDir)> {
		let dir = crate::commands::beetmania_copy();
		let edit = |path: &str, from: &str, to: &str| {
			let path = dir.path().join(path);
			let text = fs_ext::read_to_string(&path).unwrap();
			text.as_str().xpect_contains(from);
			fs_ext::write(path, text.replace(from, to)).unwrap();
		};
		edit(
			PUBLISHER,
			"did:plc:7bxw2ljdoqcny4rio7oiqsru",
			provider.did.as_str(),
		);
		edit(
			PUBLISHER,
			"handle = \"beetmania.beet.org\"",
			&format!("handle = \"{handle}\""),
		);
		// never this machine's own sessions
		edit("main.bsx", " session_store=\"User\"", "");
		edit("main.bsx", "\t<Secrets/>\n", "");

		let mut world = (
			AsyncPlugin,
			BsxDefaultsPlugin,
			RouterPlugin,
			VectorPlugin,
			InfraPlugin,
		)
			.into_world();
		world.insert_resource(provider.resolver());
		world.spawn(crate_registration!().with_skip_prefix());
		let store = BlobStore::new(FsStore::new(dir.path().clone()));
		world
			.run_async_local_then(async move |world| {
				entry_build::load_entry(
					&world,
					&ResolvedEntry::source(store, fwd_path!("main.bsx")),
					BlobCache::new(BlobStore::temp()),
					secrets,
				)
				.await
			})
			.await?;
		AsyncRunner::settle_async_tasks(&mut world).await;
		(world, dir).xok()
	}

	/// The declared account `handle`'s PDS.
	fn pds(world: &mut World, handle: &str) -> Pds {
		let handle = handle.to_string();
		world.with_state::<(AtprotoAccountQuery, Query<&Pds>), _>(
			move |(accounts, repos)| {
				let (entity, ..) = accounts.by_handle(&handle).unwrap();
				repos.get(entity).unwrap().clone()
			},
		)
	}

	/// The account an entry signs in as is its actor's: the session its
	/// secret names writes to the repo of the did the actor document holds,
	/// and an account never signed in is refused.
	#[beet::test]
	async fn signs_in_as_an_actor() {
		let provider = TestPds::spawn(
			Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap(),
		)
		.await;
		let secrets = SecretStore::new(MemorySecretStore::default());
		provider
			.login()
			.await
			.keep(&secrets, &SESSION)
			.await
			.unwrap()
			.xpect_none();
		let (mut world, _dir) = beetmania(&provider, "beetmania.beet.org", secrets)
			.await
			.unwrap();
		let collection = nsid!("org.beet.beetmania.note");
		let note = || {
			Rkeyed::new(
				Rkey::parse("harvest").unwrap(),
				AtprotoValue::from_wire(
					value!({ "$type": "org.beet.beetmania.note" }),
				)
				.unwrap(),
			)
		};
		let publisher = pds(&mut world, "beetmania.beet.org");
		publisher.put_record(&collection, note()).await.unwrap();
		provider
			.repo(&provider.did)
			.await
			.get_record(&collection, &note().rkey)
			.await
			.unwrap()
			.xpect_some();
		pds(&mut world, "beetlover.beet.org")
			.put_record(&collection, note())
			.await
			.unwrap_err();
	}

	/// The handle's DNS record, as the deploy renders it with nothing
	/// published, is the actor's handle and did.
	#[beet::test]
	async fn publishes_an_actors_handle() {
		let provider = TestPds::spawn(
			Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap(),
		)
		.await;
		let (mut world, _dir) = beetmania(
			&provider,
			"almanac.beet.org",
			SecretStore::new(MemorySecretStore::default()),
		)
		.await
		.unwrap();
		let social = world
			.query_once::<(Entity, &Stack)>()
			.into_iter()
			.find(|(_, stack)| stack.name().as_str() == "beetmania-social")
			.map(|(entity, _)| entity)
			.unwrap();
		let config = RenderStage::scoped(
			&mut world,
			&StageName::parse("prod").unwrap(),
			|world| RenderScope::render(world, social),
		)
		.unwrap()
		.finish()
		.unwrap()
		.2
		.to_json();
		let mut records = config["resource"]["cloudflare_dns_record"]
			.as_map()
			.unwrap()
			.values()
			.map(|record| {
				(
					record["name"].as_str().unwrap().to_string(),
					record["content"].as_str().unwrap().to_string(),
				)
			})
			.collect::<Vec<_>>();
		records.sort();
		let did = format!("did={}", provider.did);
		records.xpect_eq(vec![
			("_atproto.almanac.beet.org".into(), did.clone()),
			(
				"_atproto.beetlover.beet.org".into(),
				"did=did:plc:xfhml5eyathkdgloyiresv4d".into(),
			),
			("_lexicon.beetmania.beet.org".into(), did.clone()),
			("_lexicon.net.beetmania.beet.org".into(), did.clone()),
			("_lexicon.space.beetmania.beet.org".into(), did),
		]);
	}
}
