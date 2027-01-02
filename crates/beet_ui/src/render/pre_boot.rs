//! [`PreBoot`]: what a served page runs before its wasm arrives, and what
//! the world does with it once it has.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::LazyLock;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsValue;

/// The pieces of a served page that run before the world exists, and their
/// counterparts once it does.
///
/// A classic inline script in the head, rendered by `<Wasm>` through
/// [`script`](Self::script), does only what must happen before the first
/// paint:
///
/// - it installs one capture listener queueing every `click`, and every
///   `submit` of a page a full runtime is coming to (prevented, so a form
///   never navigates away from the page about to serve it, but for a server
///   island's, which the browser sends), under
///   `globalThis.beetPreBoot`, replayed against the
///   bound nodes once the world has adopted the page
///   ([`take_queue`](Self::take_queue)); a typed value needs no replay,
///   adoption reads it;
/// - a table cell a person may type in ([`EditableCell`](crate::prelude::EditableCell)) shows its formula
///   as it takes the focus, keeping what was served under
///   [`SERVED`](Self::SERVED), so adoption reads that too;
/// - a key an element claims clicks it ([`KeyShortcuts`]), whatever answers
///   the click;
/// - on a page booting at once, a key it claims an intent by
///   ([`KeyIntents`](crate::prelude::KeyIntents)) is queued, with each pressed
///   after it, since the first may move the focus the rest are typed at;
/// - it decides when the wasm loads, the page's [`BootPolicy`]: at once, or
///   on the first click or toggle of an element marked
///   [`INTENT`](Self::INTENT), or focus of a cell a person may type in.
///
/// A returning editor needs nothing here: the origin's service worker serves
/// the page from their fork, so the page they are served is already theirs.
/// All store logic stays in the world: the script queues events, nothing
/// more.
pub struct PreBoot;

/// Marks a page booting its full runtime at once, beside the script that holds
/// its events for it ([`PreBoot`]): the renderer writes the keys its elements
/// claim for that script to judge by.
#[derive(Debug, Default, Clone, Copy, Component)]
#[cfg_attr(not(feature = "template"), allow(dead_code))]
pub(crate) struct AwaitsRuntime;

impl PreBoot {
	/// The global the queue lives under until the world takes it.
	pub const GLOBAL: &'static str = "beetPreBoot";
	/// The attribute marking an element whose click or toggle is the intent
	/// to boot: reaching for edit mode loads the wasm.
	pub const INTENT: &'static str = "data-beet-boot";
	/// The value of [`INTENT`](Self::INTENT) on an element a script answers, ie
	/// a [`ColorSchemeToggle`](crate::prelude::ColorSchemeToggle): the intent to
	/// boot only on a page no thin runtime serves whole.
	pub const SCRIPTED: &'static str = "script";
	/// The property a table cell focused before the world existed keeps its
	/// served text under, its formula shown in its place.
	pub const SERVED: &'static str = "beetServed";

	/// The inline script of a page booting by `boot`: the queue, the cells
	/// where a full runtime serves any, and `loader`, the body of the module
	/// that boots it, `None` where the page has none. A page booting at once
	/// carries the module itself. `is_thin` is whether a thin runtime answers
	/// every script of the page, so an element one answers
	/// ([`SCRIPTED`](Self::SCRIPTED)) boots nothing, and `shortcuts` whether
	/// an element of the page claims a key.
	pub fn script(
		boot: BootPolicy,
		loader: Option<&str>,
		is_thin: bool,
		shortcuts: bool,
	) -> String {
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
		static KEYS: LazyLock<String> = LazyLock::new(|| {
			format!(
				"const SHORTCUTS={:?},OWNS_KEYS={:?};\n{}\n",
				KeyShortcuts::ATTRIBUTE,
				KeyShortcuts::OWNS_KEYS,
				js_ext::compact(include_str!("pre_boot_keys.js"))
			)
		});
		let loader = match (boot, loader) {
			(BootPolicy::Immediate, _) => "\"\"".into(),
			(_, Some(module)) => js_ext::literal(module),
			(_, None) => "null".into(),
		};
		let cells = match boot {
			BootPolicy::Never => "const extras={};",
			_ => CELLS.as_str(),
		};
		let keys = match shortcuts {
			true => KEYS.as_str(),
			false => "",
		};
		#[cfg(all(feature = "style", feature = "serde"))]
		let keys = match boot {
			BootPolicy::Immediate => {
				static INTENTS: LazyLock<String> = LazyLock::new(|| {
					format!(
						"const KEY_INTENTS={:?},MODIFIERS={:?},OWNS={:?};\n{}\n",
						KeyIntents::ATTRIBUTE,
						KeyIntents::MODIFIERS,
						KeyShortcuts::OWNS_KEYS,
						js_ext::compact(include_str!("pre_boot_intents.js"))
					)
				});
				format!("{keys}{}", *INTENTS)
			}
			_ => keys.to_string(),
		};
		let intent = match is_thin {
			true => format!("[{}='']", Self::INTENT),
			false => format!("[{}]", Self::INTENT),
		};
		format!(
			"(()=>{{const INTENT={intent:?},GLOBAL={global:?},LOADER={loader};\n\
			 {cells}\n{keys}{queue}}})()",
			global = Self::GLOBAL,
			queue = *QUEUE,
		)
	}

	/// Have the page's thin runtime leave it, resolving once it has: what it was
	/// storing is stored, and any event it had not finished answering is on the
	/// queue for the world. A page it has not started on is never its own.
	///
	/// Awaited before the page is adopted, which nothing else changes from here.
	#[cfg(target_arch = "wasm32")]
	pub async fn settle() -> Result {
		use wasm_bindgen::JsCast;
		let page = JsValue::from_str("page");
		let Some(pre_boot) = Self::global() else {
			return Ok(());
		};
		let left = js_sys::Reflect::get(&pre_boot, &page).map_jserr()?;
		js_sys::Reflect::delete_property(&pre_boot, &page).map_jserr()?;
		if !left.is_object() {
			return Ok(());
		}
		let Ok(stop) = js_sys::Reflect::get(&left, &"stop".into())
			.map_jserr()?
			.dyn_into::<js_sys::Function>()
		else {
			return Ok(());
		};
		js_sys::Promise::from(stop.call0(&left).map_jserr()?)
			.xmap(wasm_bindgen_futures::JsFuture::from)
			.await
			.map_jserr()?;
		Ok(())
	}

	/// What the page's script left on [`GLOBAL`](Self::GLOBAL), `None` once
	/// taken or on a page with none.
	#[cfg(target_arch = "wasm32")]
	fn global() -> Option<js_sys::Object> {
		use wasm_bindgen::JsCast;
		js_sys::Reflect::get(&js_sys::global(), &Self::GLOBAL.into())
			.ok()?
			.dyn_into()
			.ok()
	}

	/// The events the page queued before the world existed, its capture
	/// listeners removed and the global gone: the world's own listeners take
	/// over from here, so nothing is delivered twice.
	#[cfg(target_arch = "wasm32")]
	pub fn take_queue() -> Vec<web_sys::Event> {
		use wasm_bindgen::JsCast;
		let Some(pre_boot) = Self::global() else {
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
			PreBoot::script(boot, loader, false, false)
				.as_str()
				.xpect_contains("GLOBAL=\"beetPreBoot\"")
				.xpect_contains("INTENT=\"[data-beet-boot]\"")
				.xpect_contains(literal);
		}
	}
}
