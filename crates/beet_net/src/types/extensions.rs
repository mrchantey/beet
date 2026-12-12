//! Typed values a request or response carries from one handler to the next.
use alloc::sync::Arc;
use beet_core::prelude::*;
use core::any::Any;
use core::any::TypeId;

/// Values a [`Request`](crate::prelude::Request) or a
/// [`ResponseParts`](crate::prelude::ResponseParts) carries between the
/// handlers it threads through in one process, one per type, ie the dry
/// repos every step of a dry run writes to
/// ([`DryRunRepos`](crate::prelude::DryRunRepos)), the surface a navigator
/// builds its page for (`beet_router`'s `LiveSurface`), or a response's
/// [`Answer`](crate::prelude::Answer).
///
/// - **State a handler made, never config.** A value a caller could set is a
///   param, declared by the extractor that takes it so `--help` documents
///   it, and an instruction every transport honors (ie
///   [`Redirects`](crate::prelude::Redirects)) is a field of the request
///   itself. An extension's type is one the request knows nothing about.
/// - **Never sent.** A transport reads only the parts and the body, so a
///   request forwarded to another process arrives without its extensions,
///   and no client can claim one: what an extension says is the process's
///   own word.
/// - **A request's are dropped by
///   [`into_parts`](crate::prelude::Request::into_parts).** A handler that
///   takes the request apart and rebuilds it carries them over itself; a
///   response's ride in its parts.
/// - **Cheap to clone.** Each value is shared, so a render's context keeps a
///   copy of its request's (`beet_router`'s `RequestContext`); a clone
///   written through [`get_or_default`](Self::get_or_default) copies the one
///   value it writes, leaving the other clone as it was.
#[derive(Default, Clone)]
pub struct Extensions(HashMap<TypeId, Arc<dyn Any + Send + Sync>>);

impl core::fmt::Debug for Extensions {
	fn fmt(&self, formatter: &mut core::fmt::Formatter) -> core::fmt::Result {
		formatter
			.debug_struct("Extensions")
			.field("len", &self.0.len())
			.finish()
	}
}

impl Extensions {
	/// The `T` carried, if any.
	pub fn get<T: 'static + Send + Sync>(&self) -> Option<&T> {
		self.0
			.get(&TypeId::of::<T>())
			.and_then(|value| value.downcast_ref())
	}

	/// The `T` carried, a default one inserted first when there is none, and
	/// copied first when another clone shares it.
	pub fn get_or_default<T: 'static + Send + Sync + Default + Clone>(
		&mut self,
	) -> &mut T {
		let value = self
			.0
			.entry(TypeId::of::<T>())
			.or_insert_with(|| Arc::new(T::default()));
		if Arc::get_mut(value).is_none() {
			let copy = value
				.downcast_ref::<T>()
				.expect("an extension is keyed by its own type id")
				.clone();
			*value = Arc::new(copy);
		}
		Arc::get_mut(value)
			.and_then(|value| value.downcast_mut())
			.expect("an extension just copied is held once")
	}

	/// Carry `value`, replacing any `T` carried.
	pub fn insert<T: 'static + Send + Sync>(&mut self, value: T) {
		self.0.insert(TypeId::of::<T>(), Arc::new(value));
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A clone written through keeps the original as it was.
	#[beet_core::test]
	fn copies_on_write() {
		let mut original = Extensions::default();
		original.insert(1u32);
		let mut clone = original.clone();
		*clone.get_or_default::<u32>() += 1;
		original.get::<u32>().xpect_eq(Some(&1));
		clone.get::<u32>().xpect_eq(Some(&2));
	}
}
