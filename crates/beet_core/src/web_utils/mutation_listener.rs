//! Mutation observer utilities for watching the DOM change.

use crate::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;
use web_sys::MutationObserver;
use web_sys::MutationObserverInit;
use web_sys::Node;

/// Wrapper around [`MutationObserver`] calling back once per burst of changes,
/// which it leaves to the callback to look at. Disconnected on drop.
pub struct MutationListener {
	observer: MutationObserver,
	/// Held for as long as the observer may call it.
	_closure: Closure<dyn FnMut()>,
}

impl MutationListener {
	/// Call `func` as `options` say `target` changed.
	pub fn new(
		target: &Node,
		options: &MutationObserverInit,
		func: impl 'static + FnMut(),
	) -> Result<Self> {
		let closure = Closure::wrap(Box::new(func) as Box<dyn FnMut()>);
		let observer =
			MutationObserver::new(closure.as_ref().unchecked_ref())
				.map_jserr()?;
		observer.observe_with_options(target, options).map_jserr()?;
		Self {
			observer,
			_closure: closure,
		}
		.xok()
	}

	/// Call `func` as anything at or below `target` changes: its nodes, their
	/// text or their attributes.
	pub fn deep(target: &Node, func: impl 'static + FnMut()) -> Result<Self> {
		let options = MutationObserverInit::new();
		options.set_subtree(true);
		options.set_child_list(true);
		options.set_character_data(true);
		options.set_attributes(true);
		Self::new(target, &options, func)
	}

	/// Call `func` as nodes are added or removed below `target`.
	pub fn nodes(target: &Node, func: impl 'static + FnMut()) -> Result<Self> {
		let options = MutationObserverInit::new();
		options.set_subtree(true);
		options.set_child_list(true);
		Self::new(target, &options, func)
	}
}

impl Drop for MutationListener {
	fn drop(&mut self) { self.observer.disconnect(); }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::web_utils::MutationListener;
	use crate::web_utils::document_ext;

	#[crate::test(browser)]
	async fn listens_until_dropped() {
		let parent = document_ext::create_div();
		let seen = Store::<usize>::default();
		let listener = MutationListener::nodes(&parent, {
			let seen = seen.clone();
			move || seen.set(seen.get() + 1)
		})
		.unwrap();
		// a burst is told once, what nobody asked after not at all
		parent
			.append_child(&document_ext::create_div())
			.unwrap();
		parent
			.append_child(&document_ext::create_div())
			.unwrap();
		time_ext::sleep(Duration::from_millis(5)).await;
		parent.set_attribute("class", "big").unwrap();
		time_ext::sleep(Duration::from_millis(5)).await;
		seen.get().xpect_eq(1);
		drop(listener);
		parent
			.append_child(&document_ext::create_div())
			.unwrap();
		time_ext::sleep(Duration::from_millis(5)).await;
		seen.get().xpect_eq(1);
	}
}
