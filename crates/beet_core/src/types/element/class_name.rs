//! The class names of an element, its `class` attribute's and those held
//! in [`Classes`].
use crate::prelude::*;

/// A class name assigned to an element entity.
///
/// In addition to the `class` attribute, classes may be stored directly on an
/// element via the [`Classes`] component, allowing for efficient and ergonomic
/// runtime class addition and removal.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ClassName {
	/// An arbitrary string for a class name.
	String(SmolStr),
	/// A one-off rule's class, a hash of what the rule declares, so equal
	/// declarations share one class and the name is stable across builds.
	Inline(u64),
}

impl ClassName {
	/// A `const`-constructible class name from a static string, for declaring
	/// the shared class-name vocabulary as constants.
	pub const fn new_static(name: &'static str) -> Self {
		Self::String(SmolStr::new_static(name))
	}

	/// A class name from a string.
	pub fn string(name: impl Into<SmolStr>) -> Self {
		Self::String(name.into())
	}

	/// An inline class keyed on a one-off rule's declaration `source`, so a
	/// server and a wasm built from different sources mint the same name: a
	/// one-off rule is a pure function of what it declares
	/// ([`digest_ext::stable_u64`]).
	pub fn from_inline_source(source: &str) -> Self {
		Self::Inline(digest_ext::stable_u64(source.as_bytes()))
	}

	/// The string a class selector matches, without its `.` prefix.
	pub fn as_selector(&self) -> SmolStr {
		match self {
			Self::String(s) => s.clone(),
			Self::Inline(hash) => format!("inline-{hash:016x}").into(),
		}
	}
}

impl core::fmt::Display for ClassName {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		self.as_selector().fmt(f)
	}
}

/// Anything that converts into a [`SmolStr`] (`&str`, `String`, `SmolStr`, …)
/// is a class name. [`ClassName`] itself converts via the reflexive blanket, so
/// both flow through `impl Into<ClassName>` APIs like [`Classes::new`].
impl<S: Into<SmolStr>> From<S> for ClassName {
	fn from(value: S) -> Self { Self::String(value.into()) }
}

/// Classes assigned to an element entity, checked alongside the `class`
/// attribute by [`ElementView::contains_class`].
#[derive(Default, Clone, Component, Deref, DerefMut)]
pub struct Classes(HashSet<ClassName>);

impl Classes {
	/// The classes `classes`.
	pub fn new(classes: impl IntoIterator<Item: Into<ClassName>>) -> Self {
		Self(classes.into_iter().map(Into::into).collect())
	}

	/// Add `class`.
	pub fn insert_class(&mut self, class: ClassName) -> &mut Self {
		self.0.insert(class);
		self
	}

	/// A component hook giving the hooked entity the classes `classes`
	/// reads off its component, where the entity is an [`Element`], else
	/// each element child of it, an entity rendering as its children alone
	/// (a `<template>`'s content): the `on_insert` of a component marking
	/// an element while it stays, beside [`Classes::unmark`] as its
	/// `on_discard`.
	pub fn mark<C, I>(
		classes: impl FnOnce(&C) -> I,
	) -> impl FnOnce(DeferredWorld, HookContext)
	where
		C: Component,
		I: 'static + Send + IntoIterator<Item = ClassName>,
	{
		hook_ext::component_hook(move |component: &C| {
			let classes = classes(component).into_iter().collect::<Vec<_>>();
			move |entity: &mut EntityCommands| {
				entity.queue_silenced(move |mut entity: EntityWorldMut| {
					for target in Self::marked(&entity) {
						entity.world_scope(|world| {
							let mut target = world.entity_mut(target);
							match target.get_mut::<Classes>() {
								Some(mut held) => held.extend(classes.clone()),
								None => {
									target
										.insert(Classes::new(classes.clone()));
								}
							}
						});
					}
				});
			}
		})
	}

	/// The [`Classes::mark`] counterpart, the `on_discard` hook taking away
	/// the classes the leaving component gave.
	pub fn unmark<C, I>(
		classes: impl FnOnce(&C) -> I,
	) -> impl FnOnce(DeferredWorld, HookContext)
	where
		C: Component,
		I: 'static + Send + IntoIterator<Item = ClassName>,
	{
		hook_ext::component_hook(move |component: &C| {
			let classes = classes(component).into_iter().collect::<Vec<_>>();
			move |entity: &mut EntityCommands| {
				entity.queue_silenced(move |mut entity: EntityWorldMut| {
					// the entity itself too, where it lost its element since
					let targets = Self::marked(&entity)
						.into_iter()
						.chain([entity.id()])
						.collect::<Vec<_>>();
					entity.world_scope(|world| {
						for target in targets {
							if let Some(mut held) =
								world.get_mut::<Classes>(target)
							{
								for class in &classes {
									held.remove(class);
								}
							}
						}
					});
				});
			}
		})
	}

	/// The elements a mark on `entity` lands on: itself where it is an
	/// [`Element`], else each element child, the entity rendering as them.
	fn marked(entity: &EntityWorldMut) -> Vec<Entity> {
		if entity.contains::<Element>() {
			return vec![entity.id()];
		}
		let Some(children) = entity.get::<Children>() else {
			return default();
		};
		let children = children.to_vec();
		let world = entity.world();
		children
			.into_iter()
			.filter(|child| world.entity(*child).contains::<Element>())
			.collect()
	}

	/// `true` if any contained class matches the given selector string.
	pub fn contains_selector(&self, class: &str) -> bool {
		self.0.iter().any(|c| c.as_selector() == class)
	}

	/// `true` if this set contains the given [`ClassName`]. Prefer this over
	/// [`Self::contains_selector`] when asserting against the shared class-name
	/// constants, keeping widget output and style rules in lockstep.
	pub fn contains_name(&self, class: &ClassName) -> bool {
		self.0.contains(class)
	}
}

impl FromIterator<ClassName> for Classes {
	fn from_iter<I: IntoIterator<Item = ClassName>>(iter: I) -> Self {
		Self(iter.into_iter().collect())
	}
}
