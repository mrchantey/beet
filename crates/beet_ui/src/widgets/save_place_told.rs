//! [`SavePlaceTold`]: where a surface's user was last told their saves go, and
//! [`SaveFailureTold`]: that one was not made.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// On a surface whose user was told where the runtime keeps what they save
/// ([`UserSaved`]), so each is told once and again only where it changes, ie
/// a terminal's device let go of as its process serves others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub struct SavePlaceTold(pub SavePlace);

impl SavePlaceTold {
	/// Observer: tell the user of the surface a save was made on where it
	/// went.
	pub(super) fn tell(
		ev: On<UserSaved>,
		surfaces: SurfaceQuery,
		told: Query<&Self>,
		pastes: Query<(), With<SignInPaste>>,
		mut commands: Commands,
	) {
		let Some(surface) = surfaces.surface_of(ev.entity).filter(|surface| {
			!told.get(*surface).is_ok_and(|told| told.0 == ev.place)
		}) else {
			return;
		};
		commands.entity(surface).try_insert(Self(ev.place));
		Toast::show(&mut commands, surface, match ev.place {
			SavePlace::Device => "Saved on this device",
			SavePlace::Surface if pastes.contains(surface) => {
				"Saved until you disconnect, sign in to keep it"
			}
			SavePlace::Surface | SavePlace::SurfaceAlone => {
				"Saved until this session ends"
			}
		});
	}
}

/// Tells the user of a surface that a save they made on it was not made
/// ([`UserSaveFailed`]), and why.
pub(super) struct SaveFailureTold;

impl SaveFailureTold {
	/// Observer: say so on the surface the save was made on.
	pub(super) fn tell(
		ev: On<UserSaveFailed>,
		surfaces: SurfaceQuery,
		mut commands: Commands,
	) {
		if let Some(surface) = surfaces.surface_of(ev.entity) {
			Toast::alert(&mut commands, surface, Self::message(&ev.error));
		}
	}

	/// What a person is told of `error`, no key or collection named, which
	/// say nothing to them.
	fn message(error: &BevyError) -> String {
		if CloneError::find::<RemovedMeanwhile>(error).is_some() {
			return "Not saved: this has been removed, so copy what you want \
				to keep of it"
				.into();
		}
		if error.downcast_ref::<RecordFailure>().is_some()
			|| CloneError::find::<RecordFailure>(error).is_some()
		{
			return "Not saved: what is kept here can't be read just now, so \
				try again soon"
				.into();
		}
		match CloneError::find::<GrantRefusal>(error) {
			Some(GrantRefusal {
				kind: GrantRefusalKind::Unread { .. },
				..
			}) => "Not saved: who may do this can't be checked just now, so \
				try again soon"
				.into(),
			Some(_) => {
				"Not saved: you don't have permission to do that here".into()
			}
			None => {
				let error = BevyhowError::unlocated(&error.to_string());
				format!(
					"Not saved: {}",
					error.lines().next().unwrap_or("something went wrong")
				)
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn says_why_without_a_key() {
		let collection = nsid!("com.example.todo");
		let key = Rkey::parse("3lf2a7kq3xc2a").unwrap();
		let refusal = GrantRefusal {
			collection: collection.clone(),
			key: key.clone(),
			verb: RecordVerb::Set,
			field: Some("title".into()),
			caller: Caller::Anonymous,
			kind: GrantRefusalKind::NoField { fields: default() },
		};
		let unread = RecordFailure::new(
			RecordId::named(collection.clone(), key.clone()),
			Owner::Package,
			RecordFailureKind::Unreachable,
			"3lf2a7kq3xc2a timed out",
		);
		let removed = RemovedMeanwhile(RecordId::named(collection, key));
		let errors: [(BevyError, &str); 4] = [
			(unread.into(), "can't be read just now"),
			(removed.into(), "has been removed"),
			(CloneError::new(refusal).into(), "you don't have permission"),
			(
				bevyhow!("the store is full"),
				"Not saved: the store is full",
			),
		];
		for (error, says) in errors {
			SaveFailureTold::message(&error)
				.xpect_contains(says)
				.xnot()
				.xpect_contains("3lf2a7kq3xc2a")
				.xnot()
				.xpect_contains(".rs:");
		}
	}
}
