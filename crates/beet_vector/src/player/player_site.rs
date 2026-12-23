//! [`PlayerSite`], the instance a [`BakedPlayer`] shows, baked out of sight
//! whenever what it was built from changes.
use crate::prelude::*;
use beet_core::exports::bevy::ecs::lifecycle::HookContext;
use beet_core::exports::bevy::ecs::world::DeferredWorld;
use core::time::Duration;

/// The site a player's document is built at, on the player.
///
/// Its timeline is baked from a twin, the same instance of the same props
/// built apart from the page in the site's scope ([`ScopeOf`]), so a run
/// never shows, and a timeline's targets are places in the document, so the
/// twin's is sampled at the site. A change to the site's props or its
/// document bakes again once it has [paused](Self::PAUSE), one bake at a
/// time, from what the site then holds.
#[derive(Debug, Component)]
#[component(on_remove = PlayerSite::on_remove)]
pub(super) struct PlayerSite {
	/// Where the document is built.
	site: Entity,
	/// What the last bake begun was of, `None` before the first.
	baked: Option<SiteState>,
	/// What the site has held since it changed from that, and from when.
	changed: Option<(SiteState, Duration)>,
	/// Whether a bake is running.
	baking: bool,
}

/// What an instance was built from, which its timeline follows.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SiteState {
	/// The document instantiated.
	document: DocPath,
	/// The scene its document compiled to.
	pub cid: Cid,
	/// The props it reads, `None` for a document declaring no field, which
	/// takes none.
	props: Option<Value>,
}

impl SiteState {
	/// What the instance at `site` is built from now, `None` before it is.
	fn at(world: &World, site: Entity) -> Option<Self> {
		let activation = world.get::<Activation>(site)?;
		Self {
			document: activation.instance.document.clone(),
			cid: activation.cid.clone(),
			props: world
				.get::<DocumentSchema>(site)
				.and_then(|_| world.get::<Props>(site))
				.map(|props| props.0.clone()),
		}
		.xsome()
	}
}

impl PlayerSite {
	/// How long a player's document has to load.
	const DEADLINE: Duration = Duration::from_secs(30);

	/// How long a change holds before it is baked, so a slider dragged bakes
	/// where it rests.
	const PAUSE: Duration = Duration::from_millis(200);

	/// The document built at `site`, not yet baked.
	pub fn new(site: Entity) -> Self {
		Self {
			site,
			baked: None,
			changed: None,
			baking: false,
		}
	}

	/// A site still apart from the page goes with its player.
	fn on_remove(mut world: DeferredWorld, cx: HookContext) {
		let site = world.get::<Self>(cx.entity).unwrap().site;
		if world.get::<ChildOf>(site).is_none() {
			world.commands().entity(site).try_despawn();
		}
	}

	/// System: bakes each player's site changed since its last bake, once
	/// nothing it reads is still arriving.
	pub fn follow(world: &mut World) {
		let now = world.resource::<Time>().elapsed();
		let sites = world
			.query::<(Entity, &Self)>()
			.iter(world)
			.filter(|(_, player_site)| !player_site.baking)
			.filter_map(|(player, player_site)| {
				let state = SiteState::at(world, player_site.site)?;
				(player_site.baked.as_ref() != Some(&state)).then_some((
					player,
					player_site.site,
					state,
				))
			})
			.collect::<Vec<_>>();
		for (player, site, state) in sites {
			if Self::arriving(world, site) {
				continue;
			}
			let mut player_site = world.get_mut::<Self>(player).unwrap();
			// the first has nothing playing to wait behind
			let paused = match &player_site.changed {
				_ if player_site.baked.is_none() => true,
				Some((held, since)) if *held == state => {
					now.saturating_sub(*since) >= Self::PAUSE
				}
				_ => {
					player_site.changed = Some((state.clone(), now));
					false
				}
			};
			if paused {
				player_site.baked = Some(state.clone());
				player_site.changed = None;
				player_site.baking = true;
				Self::bake(world, player, site, state);
			}
		}
	}

	/// Bakes again as if nothing had been.
	#[cfg(test)]
	pub fn rebake(&mut self) { self.baked = None; }

	/// Whether anything the instance at `site` reads is still arriving: its
	/// own content, or a reader above it, ie the script answering its props.
	fn arriving(world: &mut World, site: Entity) -> bool {
		world
			.with_state::<(AncestorQuery<(), With<Loading>>, Query<&Children>), _>(
				|(loading, children)| {
					loading.contains(site)
						|| children
							.iter_descendants(site)
							.any(|child| loading.contains(child))
				},
			) || TemplatePending::subtree_pending(world, site)
	}

	/// Bakes a twin of `player`'s `site` as `state` holds it, handing the
	/// player its timeline.
	fn bake(world: &mut World, player: Entity, site: Entity, state: SiteState) {
		let instance = Instance {
			document: state.document.clone(),
			props: state.props.clone(),
		};
		let anchor = world
			.get::<ChildOf>(site)
			.map(ChildOf::parent)
			.unwrap_or(player);
		let media = ReadMedia::of_site(world, site);
		// inert, so only the bake runs its verbs, and in its scope before its
		// instance, which reads its package from there
		let twin = world.spawn((ScopeOf(anchor), Inert, media)).id();
		world.entity_mut(twin).insert(instance);
		// a task of the twin's, so one whose player goes still ends it
		world.entity_mut(twin).run_async_local(
			async move |twin: AsyncEntity| {
				let baked = Self::bake_twin(&twin).await;
				let entity = twin.id();
				twin.world()
					.with(move |world: &mut World| {
						world.entity_mut(entity).despawn();
						let Some(mut player_site) =
							world.get_mut::<Self>(player)
						else {
							return;
						};
						player_site.baking = false;
						let document = state.document.clone();
						if let Err(err) = baked.and_then(|baked| {
							BakedPlayer::land(world, player, site, state, baked)
						}) {
							world.handle_command_error::<BakedPlayer>(
								bevyhow!("playing `{document}`: {err}"),
							);
						}
					})
					.await;
			},
		);
	}

	/// The timeline of the document built at `twin`.
	async fn bake_twin(twin: &AsyncEntity) -> Result<BakedTimeline> {
		TemplatePending::settle_tree_before(twin, Self::DEADLINE).await?;
		TimelineBaker::default().bake(twin.world(), twin.id()).await
	}
}
