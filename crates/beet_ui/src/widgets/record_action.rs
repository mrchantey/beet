//! [`RecordAction`]: a control asking the record it is bound to for one verb.
use crate::prelude::*;
use beet_core::prelude::*;

/// A control asking for one of a record's verbs when activated, from the
/// control itself, so the verb finds the record, row, list or draft as a
/// script's `target.<verb>()` would from the same element. The Rust form of
/// `bx:event:click="target.open_record()"`:
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_ui::prelude::*;
/// let open = rsx! {
/// 	<Button variant=ButtonVariant::Text action=true {RecordAction::Open}>"Open"</Button>
/// };
/// ```
///
/// A verb naming a key or a file ([`CreateRecord`], [`RenameRecord`],
/// [`SaveRecordAs`], [`CommitRecord`], [`CaptureRecord`]) names none, so it
/// takes the list's [`RecordNameField`] where that holds a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, NeedsRuntime)]
#[component(
	on_add = hook_ext::observe(RecordAction::on_activate),
	on_insert = RecordAction::show_held
)]
pub enum RecordAction {
	/// [`OpenRecord`]: open the listed row in every editor bound to its list.
	Open,
	/// [`SaveDraft`]: save the draft the control is beneath.
	SaveDraft,
	/// [`DiscardDraft`]: discard the draft the control is beneath.
	DiscardDraft,
	/// [`CreateRecord`]: create a record of the list's collection from its
	/// fields' defaults, and open it.
	Create,
	/// [`SaveRecordAs`]: save the open value as a new record.
	SaveAs,
	/// [`ResetRecord`]: reset the record to its defaults.
	Reset,
	/// [`RenameRecord`]: rename the user's record.
	Rename,
	/// [`RevertRecord`]: put the row back as upstream holds it.
	Revert,
	/// [`CommitRecord`]: write the row into the package as its author's.
	Commit,
	/// [`DeleteRecord`]: delete the record, undone from its toast, shown
	/// where it is the package's only to who may ([`HeldVerb`]).
	Delete,
	/// [`ApplyRecord`]: apply the row to the component its collection
	/// stores, ie a named palette to the page's theme.
	Apply,
	/// [`CaptureRecord`]: save the component the list's collection stores,
	/// as it stands, as a new record.
	Capture,
	/// [`ShareUrl`]: copy a link showing the record as it stands, to anyone,
	/// to the [`Clipboard`] of whoever the surface is shown to.
	Share,
}

/// A page holding one boots its runtime at once, which makes the verb.
impl NeedsRuntime for RecordAction {}

impl RecordAction {
	/// Hook: a delete is shown only to who holds it.
	fn show_held(mut world: DeferredWorld, cx: HookContext) {
		#[cfg(feature = "serde")]
		if let Some(Self::Delete) = world.get::<Self>(cx.entity) {
			world
				.commands()
				.entity(cx.entity)
				.insert_if_new(HeldVerb::new(RecordVerb::Delete));
		}
		#[cfg(not(feature = "serde"))]
		let _ = (&mut world, cx);
	}

	/// Observer: an activated control triggers its verb from itself.
	fn on_activate(
		ev: On<PointerUp>,
		actions: Query<&RecordAction>,
		mut commands: Commands,
	) {
		let entity = ev.event_target();
		let Ok(action) = actions.get(entity) else {
			return;
		};
		let mut target = commands.entity(entity);
		match action {
			Self::Open => target.trigger(|entity| OpenRecord { entity }),
			Self::SaveDraft => target.trigger(|entity| SaveDraft { entity }),
			Self::DiscardDraft => {
				target.trigger(|entity| DiscardDraft { entity })
			}
			Self::Create => {
				target.queue(|mut entity: EntityWorldMut| -> Result {
					let entity_id = entity.id();
					entity.world_scope(|world| Self::create(world, entity_id))
				});
				return;
			}
			Self::Share => {
				target.queue_async(Self::share);
				return;
			}
			Self::SaveAs => {
				target.trigger(|entity| SaveRecordAs { entity, key: None })
			}
			Self::Reset => target.trigger(|entity| ResetRecord { entity }),
			Self::Rename => {
				target.trigger(|entity| RenameRecord { entity, key: None })
			}
			Self::Revert => target.trigger(|entity| RevertRecord { entity }),
			Self::Commit => {
				target.trigger(|entity| CommitRecord { entity, name: None })
			}
			Self::Delete => target.trigger(|entity| DeleteRecord { entity }),
			Self::Apply => target.trigger(|entity| ApplyRecord { entity }),
			Self::Capture => {
				target.trigger(|entity| CaptureRecord { entity, key: None })
			}
		};
	}

	/// Create a record of the collection of the list `control` acts on from
	/// its fields' defaults.
	#[cfg(feature = "scene")]
	fn create(world: &mut World, control: Entity) -> Result {
		use beet_scene::prelude::RecordRows;
		let Some(collection) = RecordRows::list_of(world, control)
			.and_then(|(list, _)| world.get::<RecordRows>(list))
			.and_then(|rows| rows.collection.clone())
		else {
			bevybail!(
				"{control} acts on no list of a collection to create a \
				 record of"
			);
		};
		world.entity_mut(control).trigger(|entity| CreateRecord {
			entity,
			collection,
			value: Value::Map(default()),
			key: None,
		});
		OK
	}

	/// No list holds a collection without the scene.
	#[cfg(not(feature = "scene"))]
	fn create(_world: &mut World, control: Entity) -> Result {
		bevybail!("{control} acts on no list of a collection")
	}

	/// Copy the share link of the record `control` acts on.
	async fn share(control: AsyncEntity) -> Result {
		let (reply, link) = EventReply::new();
		let asked = reply.clone();
		control
			.with_world(move |world, control| {
				world.entity_mut(control).trigger(|entity| ShareUrl {
					entity,
					reply: asked,
				});
			})
			.await?;
		if !reply.is_claimed() {
			bevybail!("nothing here answers a share link");
		}
		let link = link.wait().await?;
		let link = SmolStr::new(link.as_str()?);
		control
			.with_world(move |world, control| {
				let surface = world.with_state::<SurfaceQuery, _>(|surfaces| {
					surfaces.render_root(control)
				});
				Clipboard::copy(&mut world.commands(), surface, link);
				world.flush();
			})
			.await
	}
}
