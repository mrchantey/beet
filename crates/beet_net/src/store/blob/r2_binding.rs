use beet_core::prelude::*;

/// The Worker binding an R2 bucket is reached through, ie `ARCHIVE` in
/// `env.ARCHIVE`, spread on the bucket's declaration:
///
/// ```html
/// <R2BucketBlock bx:ref="archive" label="archive" retain_days=30 {R2Binding("ARCHIVE")}/>
/// ```
///
/// The bucket's two halves meet here. In a Worker, where nothing reaches R2
/// but a binding and the bucket's own declaration is not linked, this is
/// the bucket's store, an [`R2WorkersStore`] over the binding, so a
/// declaration naming the bucket by `bx:ref` (ie the analytics rollup's
/// archive) reads it there as it does anywhere. Elsewhere it is inert: the
/// bucket's declaration attaches the store a native process reads it
/// through, and the deploy binds the bucket to its stack's Worker under
/// this name, the package bucket the Worker boots its release from
/// included (`r2://PACKAGE`).
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component)]
#[component(on_insert = R2Binding::on_insert)]
pub struct R2Binding(pub SmolStr);

impl R2Binding {
	/// The binding name, ie `ARCHIVE`.
	pub fn name(&self) -> &SmolStr { &self.0 }

	/// Component hook landing the bucket's store over its binding in a
	/// Worker, nothing elsewhere.
	fn on_insert(mut world: DeferredWorld, cx: HookContext) {
		cfg_if! {
			if #[cfg(all(target_arch = "wasm32", feature = "cloudflare"))] {
				let Some(binding) = world.get::<Self>(cx.entity).cloned() else {
					return;
				};
				world
					.commands()
					.entity(cx.entity)
					.try_insert(crate::prelude::R2WorkersStore::new(binding.0));
			} else {
				let _ = (&mut world, cx);
			}
		}
	}
}
