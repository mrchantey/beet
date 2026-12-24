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
/// A verb naming a key or a file ([`RenameRecord`], [`SaveRecordAs`],
/// [`CommitRecord`], [`CaptureRecord`]) names none, so it takes the list's
/// [`RecordNameField`] where that holds a name.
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
	/// [`SaveRecordAs`]: save the open value as a new record.
	SaveAs,
	/// [`ResetRecord`]: reset the record to its defaults.
	Reset,
	/// [`RenameRecord`]: rename the user's record.
	Rename,
	/// [`RevertRecord`]: remove the user's patch over a file.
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
}
