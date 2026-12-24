//! [`PreBoot`]: what a served page runs before its wasm arrives, and what
//! the world does with it once it has.
use beet_core::prelude::*;

/// The pieces of a served page that run before the world exists, and their
/// counterparts once it does.
///
/// A classic inline script in the head, rendered by `<Wasm>` through
/// [`script`](Self::script), does only what must happen before the first
/// paint:
///
/// - it installs one capture listener queueing every `click` and `submit`
///   (the latter prevented, so a form never navigates away from the page
///   about to serve it) under `globalThis.beetPreBoot`, replayed against the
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

	/// The inline script: the capture queue always and, booting on intent,
	/// the module `loader` body to inject on the first marked click or
	/// toggle.
	pub fn script(loader: Option<&str>) -> String {
		let global = Self::GLOBAL;
		let served = Self::SERVED;
		let formula = html_ext::FORMULA_ATTRIBUTE;
		let mut script = format!(
			"const q=[],c=e=>q.push(e),s=e=>{{e.preventDefault();q.push(e)}},\
			t=e=>e.target?.matches?.(\"td[contenteditable=plaintext-only],th[contenteditable=plaintext-only]\")?e.target:null,\
			v=d=>{{const o=d.getAttribute(\"{formula}\");return o===null||o.trimStart().startsWith(\"=\")?o:\"=\"+o}},\
			f=e=>{{const d=t(e);if(!d||d.{served}!==undefined)return;d.{served}=d.textContent;\
			const o=v(d);if(o!==null){{d.textContent=o;getSelection().selectAllChildren(d);getSelection().collapseToEnd()}}}},\
			o=e=>{{const d=t(e);if(d&&d.textContent===(v(d)??d.{served})){{d.textContent=d.{served};delete d.{served}}}}},\
			k=e=>{{if(e.key===\"Enter\"&&!e.isComposing&&t(e)){{e.preventDefault();e.target.blur()}}}},\
			l=[[\"click\",c],[\"submit\",s],[\"focusin\",f],[\"focusout\",o],[\"keydown\",k]];\
			for(const[n,h]of l)addEventListener(n,h,true);\
			globalThis.{global}={{q,off(){{for(const[n,h]of l)removeEventListener(n,h,true)}}}};"
		);
		if let Some(loader) = loader {
			let intent = Self::INTENT;
			script.push_str(&format!(
				"const b=()=>{{removeEventListener(\"click\",i,true);removeEventListener(\"toggle\",i,true);removeEventListener(\"focusin\",i,true);\
				const m=document.createElement(\"script\");m.type=\"module\";m.textContent={loader:?};document.head.appendChild(m)}},\
				i=e=>{{(e.target?.closest?.(\"[{intent}]\")||t(e))&&b()}};\
				addEventListener(\"click\",i,true);addEventListener(\"toggle\",i,true);addEventListener(\"focusin\",i,true)"
			));
		}
		format!("(()=>{{{script}}})()")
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
		if let Ok(off) = js_sys::Reflect::get(&pre_boot, &"off".into())
			&& let Some(off) = off.dyn_ref::<js_sys::Function>()
		{
			off.call0(&pre_boot).ok();
		}
		let queue = js_sys::Reflect::get(&pre_boot, &"q".into())
			.map(|queue| js_sys::Array::from(&queue))
			.unwrap_or_default();
		js_sys::Reflect::delete_property(
			global.unchecked_ref::<js_sys::Object>(),
			&key,
		)
		.ok();
		queue
			.iter()
			.filter_map(|ev| ev.dyn_into::<web_sys::Event>().ok())
			.collect()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The script carries the queue always, and the loader only on intent.
	#[beet_core::test]
	fn the_script_carries_what_the_page_names() {
		PreBoot::script(None)
			.as_str()
			.xpect_contains("globalThis.beetPreBoot=")
			.xpect_contains("[\"submit\",s]")
			.xnot()
			.xpect_contains("toggle");
		PreBoot::script(Some("await 1;"))
			.as_str()
			.xpect_contains("m.textContent=\"await 1;\"")
			.xpect_contains("[data-beet-boot]")
			.xpect_contains("addEventListener(\"toggle\",i,true)")
			.xnot()
			.xpect_contains("localStorage");
	}
}
