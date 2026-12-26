use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The sites this extension's user shares with it now, beside its
/// [`Browser`].
///
/// The browser holds which they are. They are read from it as the world starts
/// and each time one is shared or taken back, so an extension its browser
/// stopped meanwhile misses nothing. What was read on a site is kept apart from
/// any other's ([`with_tables`](Self::with_tables)) and removed whole as it is
/// taken back.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct SharedSites(pub Vec<SitePattern>);

#[cfg(any(test, target_arch = "wasm32"))]
/// A site the package keeps something of, so one taken back while nothing ran
/// is known for one.
#[derive(
	Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, TypePath,
)]
struct KeptSite {
	pattern: SitePattern,
}

#[cfg(any(test, target_arch = "wasm32"))]
impl TableStoreRow for KeptSite {
	fn key(&self) -> TableKey { self.pattern.partition().into() }
}

impl SharedSites {
	/// Whether `site` is shared.
	pub fn holds(&self, site: &SitePattern) -> bool {
		self.find(site).is_some()
	}

	/// The shared site `site` is one of.
	fn find(&self, site: &SitePattern) -> Option<&SitePattern> {
		self.0.iter().find(|shared| shared.covers(site))
	}

	/// Run `func` over what is kept of the shared site `site` is one of, the
	/// site tables ([`SharedSiteTableStore`]) of the package `browser` is of, a
	/// partition of its own.
	///
	/// What `func` keeps is removed again where the site was taken back while it
	/// ran.
	///
	/// ## Errors
	/// Errors where the site is not shared, before `func` runs or after, and as
	/// `func` does.
	pub async fn with_tables<T, Fut>(
		browser: &AsyncEntity,
		site: &SitePattern,
		func: impl FnOnce(TableStore) -> Fut,
	) -> Result<T>
	where
		Fut: Future<Output = Result<T>>,
	{
		let kept = SharedSiteTableStore::resolve(browser).await?;
		let sites = browser.get_cloned::<Self>().await?;
		let Some(shared) = sites.find(site) else {
			bevybail!("{site} is not shared with this extension");
		};
		let tables = kept.partition(shared.partition())?;
		let answer = func(tables.clone()).await;
		// the sites are told of before any is cleared, so a write lands before
		// the clearing or is seen here
		if !browser.get_cloned::<Self>().await?.0.contains(shared) {
			tables.store_remove().await?;
			bevybail!("{site} was taken back");
		}
		answer
	}
}

/// What only an extension's own runtime does, as its browser tells of a site.
#[cfg(any(test, target_arch = "wasm32"))]
impl SharedSites {
	/// Note in `tables` that something may be kept of each of these.
	async fn note(&self, tables: &TableStore) -> Result {
		for pattern in &self.0 {
			tables
				.table::<KeptSite>()
				.put(KeptSite {
					pattern: pattern.clone(),
				})
				.await?;
		}
		Ok(())
	}

	/// Remove what `tables` keep of every site no longer here.
	async fn clear_others(&self, tables: &TableStore) -> Result {
		let kept = tables.table::<KeptSite>();
		for site in kept.get_all().await? {
			if !self.0.contains(&site.pattern) {
				let partition = site.pattern.partition();
				tables.partition(&partition)?.store_remove().await?;
				// last, so one cut short is done again
				kept.remove(partition).await?;
			}
		}
		Ok(())
	}
}

#[cfg(target_arch = "wasm32")]
mod follow {
	use super::*;
	use crate::extension::ExtensionApi;
	use crate::extension::KnownSites;
	use beet_core::exports::async_channel;

	impl SharedSites {
		/// Keep these on the entity of `browser`, and the pages of each telling
		/// this extension as they load, for as long as it is there. Each is
		/// `known` once it is on the entity.
		pub(crate) async fn follow(
			browser: AsyncEntity,
			known: KnownSites,
		) -> Result {
			let (ticker, ticks) = async_channel::bounded(1);
			// the first look is owed at once
			ticker.try_send(()).ok();
			let _listeners = ExtensionApi::on_sites(move || {
				ticker.try_send(()).ok();
			});
			while AsyncSpawner::idle(ticks.recv()).await.is_ok() {
				let shared = ExtensionApi::shared().await?;
				ExtensionApi::register_file("page.js", &shared).await?;
				let shared = shared
					.iter()
					.map(|site| SitePattern::parse(site))
					.collect::<Result<Vec<_>>>()?
					.xmap(Self);
				let tables = Self::tables(&browser).await;
				if let Ok(Some(tables)) = &tables {
					shared.note(tables).await?;
				}
				// told of before any is cleared, see `with_tables`
				browser.insert(shared.clone()).await?;
				known.set(shared.clone());
				match tables {
					Ok(Some(tables)) => shared.clear_others(&tables).await?,
					Ok(None) => {}
					// what a site taken back had may be there still
					Err(err) => {
						browser.world().handle_command_error::<Self>(err).await
					}
				}
				ExtensionPanel::show_again();
			}
			Ok(())
		}

		/// The tables of its package's shared sites, `None` where the entry
		/// declares none and so keeps nothing.
		async fn tables(browser: &AsyncEntity) -> Result<Option<TableStore>> {
			type Tables<'w, 's> =
				DesignatedTablesQuery<'w, 's, SharedSiteTableStore>;
			let is_declared = browser
				.with_state::<Tables, _>(|entity, tables| {
					tables.designated(entity).is_some()
				})
				.await?;
			match is_declared {
				true => {
					SharedSiteTableStore::resolve(browser).await?.xsome().xok()
				}
				false => None.xok(),
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	const GARDEN: &str = "https://garden.example/*";
	const MARKET: &str = "https://*.market.example/*";

	fn sites<const N: usize>(patterns: [&str; N]) -> SharedSites {
		SharedSites(patterns.map(SitePattern::new).into())
	}

	/// A browser holding both sites, and the site tables of its package.
	fn browser() -> (World, Entity, TableStore) {
		let mut world = (AsyncPlugin, StorePlugin).into_world();
		let tables = TableStore::new(InMemoryTableStore::new());
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		world.spawn((ChildOf(root), tables.clone(), SharedSiteTableStore));
		let browser =
			world.spawn((ChildOf(root), sites([GARDEN, MARKET]))).id();
		(world, browser, tables)
	}

	async fn count(tables: &TableStore, pattern: &str) -> usize {
		tables
			.partition(SitePattern::new(pattern).partition())
			.unwrap()
			.table::<TableItem<u32>>()
			.get_all()
			.await
			.unwrap()
			.len()
	}

	async fn keep(tables: TableStore) -> Result {
		tables.table().push(TableItem::new(1u32)).await?;
		Ok(())
	}

	/// What was read on a site goes with it, and another's stays.
	#[beet_core::test]
	async fn forgets_a_site_taken_back() {
		let (mut world, browser, tables) = browser();
		sites([GARDEN, MARKET]).note(&tables).await.unwrap();
		world
			.run_async_local_then(async move |world| {
				let browser = world.entity(browser);
				// a site below the one shared is kept with it
				for site in [GARDEN, "https://www.market.example/*"] {
					let site = SitePattern::new(site);
					SharedSites::with_tables(&browser, &site, keep)
						.await
						.unwrap();
				}
			})
			.await;
		sites([MARKET]).clear_others(&tables).await.unwrap();
		count(&tables, GARDEN).await.xpect_eq(0);
		count(&tables, MARKET).await.xpect_eq(1);
	}

	/// What is read as its site is taken back is not kept, however late it is
	/// written.
	#[beet_core::test]
	async fn keeps_nothing_read_too_late() {
		let (mut world, browser, tables) = browser();
		world
			.run_async_local_then(async move |world| {
				let browser = world.entity(browser);
				let site = SitePattern::new(GARDEN);
				SharedSites::with_tables(&browser, &site, async |tables| {
					browser.insert(sites([MARKET])).await?;
					keep(tables).await
				})
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("was taken back");
				SharedSites::with_tables(&browser, &site, keep)
					.await
					.unwrap_err()
					.to_string()
					.xpect_contains("is not shared");
			})
			.await;
		count(&tables, GARDEN).await.xpect_eq(0);
	}
}
