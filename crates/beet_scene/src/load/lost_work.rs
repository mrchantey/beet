//! [`LostWork`]: a user's changes that another device's won over, asked about
//! until each is put back or let go.
use crate::instance::SpaceVerbs;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// On the tables a user's records or settings are kept in on this device,
/// while a sync there let go of any change of theirs they have not answered
/// for ([`LostChanges`]): the first is asked about, then the next. Read from
/// the tables as they land, so a page closed before it was answered asks again
/// as it is next opened, and as they land anew for another account the one
/// before's is gone with them.
#[derive(Debug, Clone, Component)]
pub struct LostWork {
	/// Each, the latest first, never empty.
	changes: Vec<LostChange>,
	/// Why the last answer did nothing.
	failure: Option<SmolStr>,
}

impl LostWork {
	/// The most of a field's words that are shown, all of them put back.
	const SHOWN: usize = 300;

	/// Observer: ask about what the tables marked by a `Designation` hold as
	/// they land, and no more about what those before them did.
	pub(crate) fn landed<Designation: Component>(
		ev: On<Insert<(TableStore, Designation)>>,
		stores: Query<(), (With<TableStore>, With<Designation>)>,
		mut commands: Commands,
	) {
		if stores.contains(ev.entity) {
			commands
				.entity(ev.entity)
				.try_remove::<Self>()
				.queue_silenced(|mut entity: EntityWorldMut| {
					entity.run_async_local(
						async move |entity: AsyncEntity| -> Result {
							Self::read(&entity).await
						},
					);
				});
		}
	}

	/// Ask about what the tables on `entity` hold now, or no more where that
	/// is nothing.
	pub(crate) async fn read(entity: &AsyncEntity) -> Result {
		Self::read_after(entity, None).await
	}

	async fn read_after(
		entity: &AsyncEntity,
		failure: Option<SmolStr>,
	) -> Result {
		let store = entity.get_cloned::<TableStore>().await?;
		let changes = LostChanges::new(store.clone()).list().await?;
		entity
			.with(move |mut entity: EntityWorldMut| {
				// other tables landed meanwhile, which ask for themselves
				let is_same = entity
					.get::<TableStore>()
					.is_some_and(|tables| tables.same(&store));
				let is_asked = entity.get::<Self>().is_some_and(|asked| {
					asked.changes == changes && asked.failure == failure
				});
				if !is_same || is_asked {
					return;
				}
				entity.remove::<Self>();
				if !changes.is_empty() {
					entity.insert(Self { changes, failure });
				}
			})
			.await
	}

	/// Put the one asked about back where it `is_put_back`, else let it go,
	/// then ask about the next, or again where it could not be.
	fn answer(entity: &mut EntityCommands, is_put_back: bool) {
		entity.queue(move |mut entity: EntityWorldMut| {
			let (Some(asked), Some(store)) =
				(entity.take::<Self>(), entity.get::<TableStore>().cloned())
			else {
				return;
			};
			entity.run_async_local(
				async move |entity: AsyncEntity| -> Result {
					let kept = LostChanges::new(store);
					let Some(change) = asked.changes.first() else {
						return OK;
					};
					let answered = match is_put_back {
						true => kept.put_back(change).await,
						false => kept.let_go(change).await,
					};
					if is_put_back {
						RecordsChannel::announce();
						entity.world().with(SpaceVerbs::read_again).await;
					}
					let failure = answered.err().map(|err| {
						BevyhowError::unlocated(&err.to_string())
							.lines()
							.next()
							.unwrap_or_default()
							.into()
					});
					Self::read_after(&entity, failure).await
				},
			);
		});
	}

	/// `value` as its user would know it, cut short where it is long.
	fn words(value: &Value) -> String {
		let words = value.to_string();
		match words.chars().count() > Self::SHOWN {
			true => {
				let cut = words.chars().take(Self::SHOWN).collect::<String>();
				format!("\"{}..\"", cut.trim_end())
			}
			false => format!("\"{words}\""),
		}
	}

	/// What a user would know the record of `change` by, its first words.
	fn name(change: &LostChange) -> String {
		change
			.record_value()
			.ok()
			.and_then(|value| {
				value.as_map().ok()?.iter().find_map(|(name, field)| {
					field
						.as_str()
						.ok()
						.filter(|words| {
							// `$type` and its like are the protocol's words
							!name.starts_with('$') && !words.trim().is_empty()
						})
						.map(|words| words.chars().take(40).collect::<String>())
				})
			})
			.map(|words| format!("\"{words}\""))
			.unwrap_or_else(|| "something".into())
	}

	fn message(change: &LostChange) -> String {
		match (&change.change, change.is_here) {
			(LostEdit::Set { .. }, is_here) => {
				let lost = change
					.lost_fields()
					.unwrap_or_default()
					.iter()
					.map(|(field, value)| {
						format!("{field} {}", Self::words(value))
					})
					.collect::<Vec<_>>()
					.join(", ");
				let (from, kept) = match is_here {
					true => ("this device", "your other device"),
					false => ("your other device", "this device"),
				};
				format!(
					"You changed the same thing on two devices. The change \
					 from {kept} was kept, and this from {from} was not: \
					 {lost}."
				)
			}
			(LostEdit::Remove { .. }, false) => format!(
				"{} was removed on your other device, and is back with your \
				 change.",
				Self::name(change)
			),
			(LostEdit::Remove { .. }, true) => format!(
				"You removed {} here, and it is back with the change from your \
				 other device.",
				Self::name(change)
			),
		}
	}
}

impl UserRequest for LostWork {
	const CLASS: &'static str = "lost-work-prompt";
	const AGREE: &'static str = "Put it back";
	const DECLINE: &'static str = "Let it go";
	fn agree_words(&self) -> &'static str {
		match self.changes.first().map(|change| &change.change) {
			Some(LostEdit::Remove { .. }) => "Remove it again",
			_ => Self::AGREE,
		}
	}
	fn decline_words(&self) -> &'static str {
		match self.changes.first().map(|change| &change.change) {
			Some(LostEdit::Remove { .. }) => "Keep it",
			_ => Self::DECLINE,
		}
	}
	fn summary(&self) -> String {
		let mut summary =
			self.changes.first().map(Self::message).unwrap_or_default();
		if let more @ 1.. = self.changes.len().saturating_sub(1) {
			summary.push_str(&format!(" {more} more after this."));
		}
		if let Some(failure) = &self.failure {
			summary.push_str(&format!(" That could not be done: {failure}."));
		}
		summary
	}
	fn agree(entity: &mut EntityCommands) { Self::answer(entity, true); }
	fn decline(entity: &mut EntityCommands) { Self::answer(entity, false); }
}

#[cfg(test)]
mod test {
	use super::*;

	/// A removal undone says whose it was and offers to make it again, and
	/// words that lost say from where, a long one cut short.
	#[beet_core::test]
	fn says_what_was_lost() {
		let asked = |is_here: bool, title: &str, is_removal: bool| {
			let row =
				Row::from_value(value!({ "title": (title), "done": true }))
					.unwrap();
			LostWork {
				changes: vec![
					LostChange {
						table: "org.beet.beetmania.todo".into(),
						record: "3lf2a7kq3xc2a".into(),
						is_here,
						lost_at: Timestamp::from_secs(0),
						change: match is_removal {
							true => LostEdit::Remove { row },
							false => LostEdit::Set {
								merged: row.clone(),
								row,
								fields: vec!["title".into()],
							},
						},
					};
					2
				],
				failure: None,
			}
		};
		let undone = asked(false, "water", true);
		undone.summary().xpect_eq(
			"\"water\" was removed on your other device, and is back with \
			 your change. 1 more after this.",
		);
		undone.agree_words().xpect_eq("Remove it again");
		asked(true, "water", true)
			.summary()
			.xpect_starts_with("You removed \"water\" here");
		let lost = asked(true, "plant", false);
		lost.summary()
			.xpect_contains("this from this device was not: title \"plant\".");
		lost.agree_words().xpect_eq("Put it back");
		asked(false, &"beet ".repeat(1_000), false)
			.summary()
			.len()
			.xpect_less_than(600);
	}
}
