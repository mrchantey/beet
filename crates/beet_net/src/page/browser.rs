use crate::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::Arc;

/// A browser, whoever drives it.
///
/// Landed on an entity, its tabs are that entity's children, each a [`Tab`]
/// with its [`Page`], spawned as the tab opens and despawned as it closes or its
/// user takes it back. Once the browser itself closes they go, and so does this
/// component.
///
/// A declaration lands it, ie `<WebDriverBrowser/>`, whose browser starts with its first tab, and a caller reaches it
/// from the entity it is given or by ancestry, an `AncestorQuery<&Browser>`.
#[derive(Clone, Component)]
#[component(on_add = hook_ext::entity_hook(|entity| entity.queue_async(Browser::follow_tabs)))]
pub struct Browser {
	provider: Arc<dyn BrowserProvider>,
}

impl core::fmt::Debug for Browser {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_tuple("Browser").field(&self.describe()).finish()
	}
}

/// One tab of a [`Browser`], a child of its entity, beside the tab's [`Page`].
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component)]
pub struct Tab {
	/// The provider's id for it.
	pub id: TabId,
	/// Where it is.
	pub url: Url,
	/// Its document's title as it loaded.
	pub title: SmolStr,
}

impl Browser {
	/// The erased handle over `provider`.
	pub fn new(provider: impl BrowserProvider) -> Self {
		Self {
			provider: Arc::new(provider),
		}
	}

	/// The kind of provider, ie `webdriver`.
	pub fn id(&self) -> SmolStr { self.provider.id() }

	/// The browser as a log names it.
	pub fn describe(&self) -> String { self.provider.describe() }

	/// Open a tab at `url`, resolving once it has loaded, in front of its user
	/// where `focus` is set.
	pub async fn open(
		&self,
		url: impl Into<Url>,
		focus: bool,
	) -> Result<TabId> {
		self.provider.open(&url.into(), focus).await
	}

	/// Close `tab`.
	pub async fn close(&self, tab: &TabId) -> Result {
		self.provider.close(tab).await
	}

	/// The tabs open now, then every change to them, see
	/// [`BrowserProvider::changes`]. On an entity this is already followed, its
	/// children the tabs.
	pub async fn changes(&self) -> Result<TabChanges> {
		self.provider.changes().await
	}

	/// Keep the children of `browser`'s entity to its tabs until it closes.
	async fn follow_tabs(browser: AsyncEntity) -> Result {
		let mut changes = browser.get_cloned::<Self>().await?.changes().await?;
		while let Some(change) = AsyncSpawner::idle(changes.next()).await {
			let change = change?;
			browser
				.with_world(|world, entity| change.apply(world, entity))
				.await?;
		}
		browser
			.with_world(|world, entity| {
				for tab in TabChange::tabs(world, entity) {
					world.entity_mut(tab.0).despawn();
				}
				world.entity_mut(entity).remove::<Self>();
			})
			.await
	}
}

impl TabChange {
	/// Bring the children of `browser` up to this change.
	fn apply(self, world: &mut World, browser: Entity) {
		let find = |world: &mut World, id: &TabId| {
			Self::tabs(world, browser)
				.into_iter()
				.find(|(_, tab)| tab == id)
				.map(|(entity, _)| entity)
		};
		match self {
			Self::Opened { tab, page } => {
				world.spawn((tab, page, ChildOf(browser)));
			}
			Self::Moved(tab) => {
				if let Some(entity) = find(world, &tab.id) {
					world.entity_mut(entity).insert(tab);
				}
			}
			Self::Closed(id) | Self::TakenBack(id) => {
				if let Some(entity) = find(world, &id) {
					world.entity_mut(entity).despawn();
				}
			}
		}
	}

	/// The tabs of `browser`, each with its id.
	fn tabs(world: &mut World, browser: Entity) -> Vec<(Entity, TabId)> {
		world.with_state::<(Query<&Children>, Query<(Entity, &Tab)>), _>(
			|(children, tabs)| {
				children
					.get(browser)
					.into_iter()
					.flatten()
					.filter_map(|child| tabs.get(*child).ok())
					.map(|(entity, tab)| (entity, tab.id.clone()))
					.collect()
			},
		)
	}
}
