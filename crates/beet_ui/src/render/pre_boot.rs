//! [`PreBoot`]: what a served page runs before its wasm arrives, and what
//! the world does with it once it has.
use super::js_ext;
use beet_core::prelude::*;
use bevy::platform::sync::LazyLock;

/// The pieces of a served page that run before the world exists, and their
/// counterparts once it does.
///
/// A classic inline script in the head, rendered by `<Wasm>` through
/// [`script`](Self::script), does only what must happen before the first
/// paint:
///
/// - it installs one capture listener queueing every `click`, and every
///   `submit` of a page a full runtime is coming to (prevented, so a form
///   never navigates away from the page about to serve it), under
///   `globalThis.beetPreBoot`, replayed against the
///   bound nodes once the world has adopted the page
///   ([`take_queue`](Self::take_queue)); a typed value needs no replay,
///   adoption reads it;
/// - a table cell a person may type in ([`EditableCell`](crate::prelude::EditableCell)) shows its formula
///   as it takes the focus, keeping what was served under
///   [`SERVED`](Self::SERVED), so adoption reads that too;
/// - it decides when the wasm loads, the page's [`BootPolicy`]: at once, or
///   on the first click or toggle of an element marked
///   [`INTENT`](Self::INTENT), or focus of a cell a person may type in.
///
/// A returning editor needs nothing here: the origin's service worker serves
/// the page from their fork, so the page they are served is already theirs.
/// All store logic stays in the world: the script queues events, nothing
/// more.
pub struct PreBoot;

impl PreBoot {
	/// The global the queue lives under until the world takes it.
	pub const GLOBAL: &'static str = "beetPreBoot";
	/// The attribute marking an element whose click or toggle is the intent
	/// to boot: reaching for edit mode loads the wasm.
	pub const INTENT: &'static str = "data-beet-boot";
	/// The property a table cell focused before the world existed keeps its
	/// served text under, its formula shown in its place.
	pub const SERVED: &'static str = "beetServed";

	/// The inline script of a page booting by `boot`: the queue, the cells
	/// where a full runtime serves any, and `loader`, the body of the module
	/// that boots it, `None` where the page has none. A page booting at once
	/// carries the module itself.
	pub fn script(boot: BootPolicy, loader: Option<&str>) -> String {
		static QUEUE: LazyLock<String> =
			LazyLock::new(|| js_ext::compact(include_str!("pre_boot.js")));
		static CELLS: LazyLock<String> = LazyLock::new(|| {
			format!(
				"const SERVED={:?},FORMULA={:?};\n{}",
				PreBoot::SERVED,
				html_ext::FORMULA_ATTRIBUTE,
				js_ext::compact(include_str!("pre_boot_cells.js"))
			)
		});
		let loader = match (boot, loader) {
			(BootPolicy::Immediate, _) => "\"\"".into(),
			(_, Some(module)) => js_ext::literal(module),
			(_, None) => "null".into(),
		};
		let cells = match boot {
			BootPolicy::Never => "const cells={};",
			_ => CELLS.as_str(),
		};
		format!(
			"(()=>{{const INTENT={intent:?},GLOBAL={global:?},LOADER={loader};\n\
			 {cells}\n{queue}}})()",
			intent = Self::INTENT,
			global = Self::GLOBAL,
			queue = *QUEUE,
		)
	}

	/// The events the page queued before the world existed, its capture
	/// listeners removed and the global gone: the world's own listeners take
	/// over from here, so nothing is delivered twice.
	#[cfg(target_arch = "wasm32")]
	pub fn take_queue() -> Vec<web_sys::Event> {
		use wasm_bindgen::JsCast;
		use wasm_bindgen::JsValue;
		let global = js_sys::global();
		let key = JsValue::from_str(Self::GLOBAL);
		let Some(pre_boot) = js_sys::Reflect::get(&global, &key)
			.ok()
			.filter(|value| value.is_object())
		else {
			return Vec::new();
		};
		let queue = js_sys::Reflect::get(&pre_boot, &"take".into())
			.ok()
			.and_then(|take| take.dyn_into::<js_sys::Function>().ok())
			.and_then(|take| take.call0(&pre_boot).ok())
			.map(|queue| js_sys::Array::from(&queue))
			.unwrap_or_default();
		queue
			.iter()
			.filter_map(|ev| ev.dyn_into::<web_sys::Event>().ok())
			.collect()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Each script names what boots the page, whatever the module holds.
	#[beet_core::test]
	fn names_what_boots_the_page() {
		for (boot, loader, literal) in [
			(BootPolicy::Never, None, "LOADER=null;"),
			(BootPolicy::Immediate, None, "LOADER=\"\";"),
			(
				BootPolicy::Intent,
				Some("await \"</script>\";"),
				"LOADER=\"await \\\"\\u003c/script>\\\";\";",
			),
		] {
			PreBoot::script(boot, loader)
				.as_str()
				.xpect_contains("GLOBAL=\"beetPreBoot\"")
				.xpect_contains("INTENT=\"data-beet-boot\"")
				.xpect_contains(literal);
		}
	}
}
