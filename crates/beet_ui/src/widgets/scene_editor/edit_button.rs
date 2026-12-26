//! [`EditButton`]: opening the scene editor from anywhere, and the point and
//! edit gesture.
use crate::prelude::Button;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// Opens the [`SceneEditor`] from anywhere an author puts it, so a
/// documentation site's chrome carries one for its article: on the scene of
/// `document` where it names one, else it arms the point and edit gesture,
/// and the next thing pointed at, the chrome itself included, opens the
/// editor on the scene that built it ([`SceneTarget::of`]).
///
/// Reaching for it is reaching for edit mode, so it carries the mark a
/// served page booting on intent loads its wasm on ([`PreBoot::INTENT`]),
/// and a page holding one boots on intent ([`NeedsRuntime`]).
///
/// ```bsx
/// <EditButton document="routes/guide.md">"Edit this page"</EditButton>
/// <EditButton>"Point and edit"</EditButton>
/// ```
#[template]
pub fn EditButton(#[prop] document: Option<FwdPath>) -> impl Bundle {
	rsx! {
		<Button
			action=true
			variant={ButtonVariant::Text}
			{(EditAction(document), Attribute::bundle(PreBoot::INTENT, Value::Null))}
		>
			<slot/>
		</Button>
	}
}

/// A page holding one boots its runtime on intent, the click on it.
impl NeedsRuntime for EditButton {
	fn need(&self) -> RuntimeNeed { RuntimeNeed::full(BootPolicy::Intent) }
}

/// What an [`EditButton`] does when activated: open the editor on a
/// document's scene, or arm the gesture.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[component(on_add = hook_ext::observe(edit_on_activate))]
pub struct EditAction(pub Option<FwdPath>);

/// Armed by an [`EditButton`] naming no document: the next activation of
/// anything opens the editor on the scene that built it, and is consumed.
#[derive(Debug, Default, Clone, Copy, Resource)]
pub struct PointAndEdit;

/// Observer: an activated [`EditButton`] opens the editor, or arms the
/// gesture.
fn edit_on_activate(
	ev: On<PointerUp>,
	actions: Query<&EditAction>,
	mut commands: Commands,
) {
	// the event bubbles; act only at the button itself
	let Ok(EditAction(document)) = actions.get(ev.event_target()) else {
		return;
	};
	match document {
		Some(document) => {
			commands.trigger(OpenSceneEditor(SceneTarget::document(
				document.clone(),
			)));
		}
		None => commands.insert_resource(PointAndEdit),
	}
}

/// Observer: with the gesture armed, the next activation opens the editor on
/// the scene that built what it reached, disarming it; an entity no scene
/// built names why with a `warn!` and disarms too.
pub(super) fn point_and_edit(
	ev: On<PointerUp>,
	armed: Option<Res<PointAndEdit>>,
	world: &World,
	mut commands: Commands,
) {
	// once per press, at what it reached, not at every ancestor it bubbles to
	if armed.is_none() || ev.event_target() != ev.original_event_target() {
		return;
	}
	commands.remove_resource::<PointAndEdit>();
	match SceneTarget::of(world, ev.original_event_target()) {
		Ok(target) => commands.trigger(OpenSceneEditor(target)),
		Err(err) => warn!("{err}"),
	}
}
