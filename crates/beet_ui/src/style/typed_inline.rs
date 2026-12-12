//! Typed inline styles: components standing for some of their element's
//! [`InlineStyle`] declarations, so an inspector edits and a tween addresses
//! a field, `Fill.paint`, while the [`InlineStyle`] stays the one place the
//! cascade and every writer read.
//!
//! ```
//! # use beet_core::prelude::*;
//! # use beet_ui::prelude::*;
//! # use beet_ui::style::*;
//! # use beet_ui::style::properties::FillProp;
//! let mut world = StylePlugin::world();
//! let entity = world.spawn(Fill::new(Paint::parse("#006C4F").unwrap())).id();
//! world
//! 	.entity(entity)
//! 	.get::<InlineStyle>()
//! 	.unwrap()
//! 	.get(&FillProp.into())
//! 	.xpect_some();
//! ```
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;
use bevy::ecs::component::Mutable;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;

/// A component whose fields are declarations in its element's
/// [`InlineStyle`], each declared only where it is set.
///
/// Inserted, it declares its set fields and stops declaring its unset ones,
/// changed, [`TypedInlineStylePlugin`] does the same before the cascade
/// reads, and removed, it stops declaring all of them:
///
/// ```ignore
/// #[require(InlineStyle)]
/// #[component(on_insert = Self::declare_hook, on_remove = Self::retract_hook)]
/// ```
pub trait TypedInlineStyle: Component<Mutability = Mutable> + Sized {
	/// Each field's token and its value, `None` where unset.
	fn declarations(&self) -> Result<Vec<(Token, Option<TokenValue>)>>;

	/// `token` declared as `value` where it is set, one of
	/// [`Self::declarations`].
	fn declaration<T>(
		token: T,
		value: &Option<T::Value>,
	) -> Result<(Token, Option<TokenValue>)>
	where
		T: TypedToken + Into<Token>,
		T::Value: Clone + bevy::reflect::Typed + Serialize,
	{
		let value = value
			.clone()
			.map(TypedValue::new)
			.transpose()?
			.map(TokenValue::from);
		(token.into(), value).xok()
	}

	/// Writes these declarations into `style`, changing it only where they
	/// differ, so an untouched element never re-resolves.
	fn declare(&self, style: &mut Mut<InlineStyle>) -> Result {
		let mut next = style.as_ref().clone();
		for (token, value) in self.declarations()? {
			match value {
				Some(value) => {
					next.insert(token, value)?;
				}
				None => {
					next.remove(token);
				}
			}
		}
		style.set_if_neq(next);
		Ok(())
	}

	/// Hook: declares the inserted fields in the element's [`InlineStyle`].
	fn declare_hook(mut world: DeferredWorld, cx: HookContext) {
		let Some(declarations) =
			world.get::<Self>(cx.entity).map(Self::declarations)
		else {
			return;
		};
		let result = declarations.and_then(|declarations| {
			let Some(mut style) = world.get_mut::<InlineStyle>(cx.entity)
			else {
				return Ok(());
			};
			for (token, value) in declarations {
				match value {
					Some(value) => {
						style.insert(token, value)?;
					}
					None => {
						style.remove(token);
					}
				}
			}
			Ok(())
		});
		if let Err(err) = result {
			world.commands().handle_command_error::<Self>(err);
		}
	}

	/// Hook: stops declaring every field of the removed component.
	fn retract_hook(mut world: DeferredWorld, cx: HookContext) {
		let Some(Ok(declarations)) =
			world.get::<Self>(cx.entity).map(Self::declarations)
		else {
			return;
		};
		if let Some(mut style) = world.get_mut::<InlineStyle>(cx.entity) {
			for (token, _) in declarations {
				style.remove(token);
			}
		}
	}
}

/// Keeps each typed inline style's [`InlineStyle`] in step with its changed
/// fields, before the cascade reads them ([`ResolveStylesSet`]) and the live
/// DOM sets them ([`DomRenderSet`]).
pub struct TypedInlineStylePlugin<T>(PhantomData<T>);

impl<T> Default for TypedInlineStylePlugin<T> {
	fn default() -> Self { Self(PhantomData) }
}

impl<T: TypedInlineStyle + bevy::reflect::GetTypeRegistration> Plugin
	for TypedInlineStylePlugin<T>
{
	fn build(&self, app: &mut App) {
		app.register_type::<T>()
			.configure_sets(
				PostParseTree,
				TypedInlineStyleSet.before(ResolveStylesSet),
			)
			.add_systems(
				PostParseTree,
				sync_typed_inline::<T>.in_set(TypedInlineStyleSet),
			)
			.add_systems(
				PostUpdate,
				sync_typed_inline::<T>.in_set(TypedInlineStyleSet),
			);
		#[cfg(target_arch = "wasm32")]
		app.configure_sets(
			PostUpdate,
			TypedInlineStyleSet.before(DomRenderSet),
		);
	}
}

/// The set each [`TypedInlineStyle`] declares its changed fields in, in
/// [`PostParseTree`] and [`PostUpdate`], for whatever reads an
/// [`InlineStyle`] to order after.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct TypedInlineStyleSet;

/// System: declares each changed `T`'s fields in its [`InlineStyle`].
fn sync_typed_inline<T: TypedInlineStyle>(
	mut query: Query<(&T, &mut InlineStyle), Changed<T>>,
) -> Result {
	for (typed, mut style) in query.iter_mut() {
		typed.declare(&mut style)?;
	}
	Ok(())
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::style::properties::*;
	use crate::style::*;
	use beet_core::prelude::*;

	fn declared(
		world: &World,
		entity: Entity,
		token: impl Into<Token>,
	) -> bool {
		world
			.entity(entity)
			.get::<InlineStyle>()
			.and_then(|style| style.get(&token.into()))
			.is_some()
	}

	/// Inserted, a typed style declares only its set fields, changed it
	/// follows, and removed it takes its declarations with it, leaving the
	/// element's others.
	#[beet_core::test]
	fn declares_its_set_fields() {
		let mut world = StylePlugin::world();
		let entity = world
			.spawn((
				InlineStyle::parse("display=Flex").unwrap(),
				Stroke::new(Paint::parse("#000000").unwrap(), 2.),
			))
			.id();
		declared(&world, entity, StrokeProp).xpect_true();
		declared(&world, entity, StrokeWidthProp).xpect_true();
		declared(&world, entity, StrokeCapProp).xpect_false();
		world.get_mut::<Stroke>(entity).unwrap().width = None;
		world.run_schedule(PostUpdate);
		declared(&world, entity, StrokeWidthProp).xpect_false();
		world.entity_mut(entity).remove::<Stroke>();
		declared(&world, entity, StrokeProp).xpect_false();
		declared(&world, entity, DisplayProp).xpect_true();
	}

	/// A `Fill` outranks every rule, as the element's own declaration.
	#[beet_core::test]
	fn outranks_a_rule() {
		let mut world = StylePlugin::world();
		world.global_mut().get_or_init::<RuleSet>().insert_rule(
			Rule::tag("rect")
				.with_value(FillProp, Paint::parse("#ff0000").unwrap()),
		);
		let rect = world
			.spawn((
				Element::new("rect"),
				Fill::new(Paint::parse("#00ff00").unwrap()),
			))
			.id();
		world
			.with_state::<RuleSetQuery, _>(|rules| {
				rules.resolve(rect, FillProp, &mut default())
			})
			.xpect_eq(Some(Paint::parse("#00ff00").unwrap()));
	}
}
