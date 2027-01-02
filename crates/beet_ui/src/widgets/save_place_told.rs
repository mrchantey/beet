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
	/// What somebody the package lets do no such thing is told.
	const NOT_ALLOWED: &'static str =
		"you don't have permission to do that here";

	/// Observer: say so on the surface the save was made on, a transient toast
	/// where there are no records, their standing [`UnsavedNotice`] otherwise.
	#[cfg(not(feature = "records"))]
	pub(super) fn tell(
		ev: On<UserSaveFailed>,
		surfaces: SurfaceQuery,
		mut commands: Commands,
	) {
		if let Some(surface) = surfaces.surface_of(ev.entity) {
			Toast::alert(&mut commands, surface, Self::message(&ev.error));
		}
	}

	/// What a person is told of a save not made for `error`.
	#[cfg(any(test, not(feature = "records")))]
	fn message(error: &BevyError) -> String {
		format!("Not saved: {}", Self::reason(error))
	}

	/// Why, as a person is told it, no key or collection named, which say
	/// nothing to them.
	pub fn reason(error: &BevyError) -> String {
		if CloneError::find::<RemovedMeanwhile>(error).is_some() {
			return "this has been removed, so copy what you want \
				to keep of it"
				.into();
		}
		// what was refused as it was read, before anything was written
		if let Some(failure) = error
			.downcast_ref::<RecordFailure>()
			.or_else(|| CloneError::find::<RecordFailure>(error))
		{
			return match failure.kind {
				RecordFailureKind::Refused => Self::NOT_ALLOWED,
				_ => {
					"what is kept here can't be read just now, so try again \
					 soon"
				}
			}
			.into();
		}
		match CloneError::find::<GrantRefusal>(error) {
			Some(GrantRefusal {
				kind: GrantRefusalKind::Unread { .. },
				..
			}) => "who may do this can't be checked just now, so \
				try again soon"
				.into(),
			Some(_) => Self::NOT_ALLOWED.into(),
			None => BevyhowError::unlocated(&error.to_string())
				.lines()
				.next()
				.unwrap_or("something went wrong")
				.to_string(),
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
		let failed = |kind| {
			RecordFailure::new(
				RecordId::named(collection.clone(), key.clone()),
				Owner::Package,
				kind,
				"3lf2a7kq3xc2a timed out",
			)
		};
		let unread = failed(RecordFailureKind::Unreachable);
		let refused = failed(RecordFailureKind::Refused);
		let removed = RemovedMeanwhile(RecordId::named(collection, key));
		let errors: [(BevyError, &str); 5] = [
			(unread.into(), "can't be read just now"),
			(refused.into(), "you don't have permission"),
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
