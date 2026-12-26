//! [`UserRecordsControl`]: which runtime keeps the user's records, and their
//! move to another.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Where the records a package's runtime keeps for its user are
/// (`<Collection kept="runtime">`), placed by its author wherever it belongs,
/// ie a settings page:
///
/// ```html
/// <UserRecordsControl/>
/// ```
///
/// A signed-in user is shown who keeps them, when they were last copied to
/// the user's own account, and a form taking the address of another site
/// serving the package, which they move to for every device of the user's
/// ([`MoveUserRecords`]). Where the one keeping them does not answer the move
/// is refused, and the user may then choose to make it from that copy, told
/// when it was made or that there is none. A site their sign in lets the page
/// reach only once they sign in again is said so, with a button that does.
/// What else is amiss is said beside, ie an account whose server keeps no
/// private space, with what still works. A visitor's records are nowhere but on their
/// device, so they are shown nothing.
///
/// Where the runtime keeps records for those alone that ask it to
/// (`beet_net`'s `HostTerms`) they are shown the terms with a button agreeing
/// to them, and from then on what it did for them this month, the most that is
/// and how to end it ([`KeepUserRecords`]). A move to such a runtime shows its
/// terms first.
///
/// Where the package works for them while their devices are off
/// (`<Background reason=".."/>`) they are shown why, with a button to let it or
/// to stop it ([`LetBackground`]). Another removes the copy at their account
/// and has no more made, or has them made again ([`CopyUserRecords`]), and
/// another erases what the runtime keeps, asked
/// twice since nothing brings it back ([`EraseUserRecords`]).
///
/// An author wanting other words reads [`KeptRecords`], and calls the events.
#[template]
pub fn UserRecordsControl() -> impl Bundle {
	rsx! {
		<div {(
			UserRecordsView,
			UserRecordsPart::Whole,
			Attribute::bundle("hidden", ""),
			Classes::new([UserRecordsControl::CLASS]),
		)}>
			<p {UserRecordsPart::Keeper}>""</p>
			<p {(
				UserRecordsPart::Unreached,
				Attribute::bundle("hidden", ""),
				Attribute::bundle("role", "status"),
			)}>""</p>
			<p {(
				UserRecordsPart::Uncopied,
				Attribute::bundle("hidden", ""),
				Attribute::bundle("role", "status"),
			)}>""</p>
			<p {(
				UserRecordsPart::Refused,
				Attribute::bundle("hidden", ""),
				Attribute::bundle("role", "alert"),
			)}>""</p>
			<div {(
				UserRecordsPart::Ungranted,
				Attribute::bundle("hidden", ""),
				Attribute::bundle("role", "status"),
			)}>
				<p {UserRecordsPart::UngrantedHost}>""</p>
				<Button
					variant=ButtonVariant::Text
					action=true
					{OnSpawn::observe(UserRecordsView::sign_in_again)}
				>"Sign in again"</Button>
			</div>
			<div {(UserRecordsPart::Host, Attribute::bundle("hidden", ""))}>
				<p {UserRecordsPart::HostTerms}>""</p>
				<Button
					variant=ButtonVariant::Text
					action=true
					{(
						UserRecordsPart::HostAgree,
						OnSpawn::observe(UserRecordsView::keep),
					)}
				>""</Button>
				<Button
					variant=ButtonVariant::Text
					action=true
					{(
						UserRecordsPart::HostEnd,
						OnSpawn::observe(UserRecordsView::end),
					)}
				>""</Button>
			</div>
			<p {(UserRecordsPart::Immovable, Attribute::bundle("hidden", ""))}>""</p>
			<Form {(UserRecordsPart::Move, OnSpawn::observe(UserRecordsView::ask))}>
				<TextField
					name={UserRecordsControl::FIELD}
					placeholder="todos.example.com"
					{Attribute::bundle("aria-label", "The site to keep them")}
				/>
				<Button variant=ButtonVariant::Text>"Move them there"</Button>
			</Form>
			<div {(UserRecordsPart::Background, Attribute::bundle("hidden", ""))}>
				<p {UserRecordsPart::BackgroundReason}>""</p>
				<Button
					variant=ButtonVariant::Text
					action=true
					{(
						UserRecordsPart::BackgroundAgree,
						OnSpawn::observe(UserRecordsView::let_background),
					)}
				>""</Button>
				<Button
					variant=ButtonVariant::Text
					action=true
					{(
						UserRecordsPart::BackgroundStop,
						OnSpawn::observe(UserRecordsView::stop_background),
					)}
				>""</Button>
			</div>
			<Button
				variant=ButtonVariant::Text
				action=true
				{(
					UserRecordsPart::CopyStop,
					OnSpawn::observe(UserRecordsView::stop_copying),
				)}
			>""</Button>
			<Button
				variant=ButtonVariant::Text
				action=true
				{(
					UserRecordsPart::CopyBegin,
					OnSpawn::observe(UserRecordsView::begin_copying),
				)}
			>""</Button>
			<Button
				variant=ButtonVariant::Text
				action=true
				{(
					UserRecordsPart::Erase,
					OnSpawn::observe(UserRecordsView::erase),
				)}
			>""</Button>
			<p {(
				UserRecordsPart::Outcome,
				Attribute::bundle("hidden", ""),
				Attribute::bundle("role", "status"),
			)}>""</p>
			<div {(UserRecordsPart::Forced, Attribute::bundle("hidden", ""))}>
				<p {UserRecordsPart::ForcedFrom}>""</p>
				<Button
					variant=ButtonVariant::Text
					action=true
					{OnSpawn::observe(UserRecordsView::ask_from_copy)}
				>"Move them without it"</Button>
			</div>
			<div {(UserRecordsPart::Unasked, Attribute::bundle("hidden", ""))}>
				<p {UserRecordsPart::UnaskedTerms}>""</p>
				<Button
					variant=ButtonVariant::Text
					action=true
					{OnSpawn::observe(UserRecordsView::agree_and_move)}
				>"Agree and move them there"</Button>
			</div>
		</div>
	}
}

impl UserRecordsControl {
	/// The class the control carries.
	pub const CLASS: ClassName = ClassName::new_static("user-records");
	/// The name of the field taking the site.
	const FIELD: &'static str = "site";
}

/// A page holding one says where its user's records are as it opens.
impl NeedsRuntime for UserRecordsControl {}

/// The root of a [`UserRecordsControl`].
#[derive(Debug, Clone, Copy, Component)]
pub struct UserRecordsView;

/// A part of a [`UserRecordsControl`], shown by what there is to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub(crate) enum UserRecordsPart {
	/// All of it, a signed-in user's.
	Whole,
	/// Who keeps them, and when they were last copied.
	Keeper,
	/// That the one keeping them is out of reach.
	Unreached,
	/// Why they are not being copied.
	Uncopied,
	/// Why some are on this device alone.
	Refused,
	/// That the user is to sign in again, and the button doing so.
	Ungranted,
	/// To reach which site.
	UngrantedHost,
	/// On what terms the runtime keeps them, where it does for those alone
	/// that ask.
	Host,
	/// Those terms, and how much was done.
	HostTerms,
	/// The button agreeing to them.
	HostAgree,
	/// The button ending it.
	HostEnd,
	/// Why they can neither move nor be copied.
	Immovable,
	/// The form moving them.
	Move,
	/// What the package does while every device of the user's is off.
	Background,
	/// Why, and whether they let it.
	BackgroundReason,
	/// The button letting it.
	BackgroundAgree,
	/// The button stopping it.
	BackgroundStop,
	/// The button having the copy at their account removed and no other made.
	CopyStop,
	/// The button having one made again.
	CopyBegin,
	/// The button erasing what the runtime keeps.
	Erase,
	/// How the last thing asked for here went.
	Outcome,
	/// The offer to make it from the copy, the one keeping them having not
	/// answered.
	Forced,
	/// What that begins from.
	ForcedFrom,
	/// The offer to agree to the terms of the site they are to move to.
	Unasked,
	/// Those terms.
	UnaskedTerms,
}

/// On a [`UserRecordsView`]: how the last thing asked for here went.
#[derive(Debug, Clone, Component)]
pub(crate) struct UserRecordsOutcome {
	/// Whose records it was of, so nobody signing in after is told it.
	user: Option<Did>,
	/// In words for the user.
	said: SmolStr,
	/// Whether they were asked if they mean to erase them, so the next press
	/// does.
	is_erasing: bool,
	/// The move the one keeping them did not answer, which may be made from
	/// the copy.
	forced: Option<ForcedMove>,
	/// The move to a site whose terms the user has yet to agree to.
	unasked: Option<UnaskedMove>,
}

/// A move to a site keeping records on terms.
#[derive(Debug, Clone)]
struct UnaskedMove {
	/// Where to.
	site: SmolStr,
	/// The terms, as the site says them.
	says: SmolStr,
}

/// A move that would begin without the runtime keeping the records.
#[derive(Debug, Clone)]
struct ForcedMove {
	/// Where to.
	site: SmolStr,
	/// What does not answer, and what the move begins from.
	from: SmolStr,
}

impl UserRecordsOutcome {
	fn new(user: Option<Did>, said: impl Into<SmolStr>) -> Self {
		Self {
			user,
			said: said.into(),
			is_erasing: false,
			forced: None,
			unasked: None,
		}
	}

	/// Who is signed in where `entity` is shown.
	fn user(
		accounts: &AncestorQuery<&'static UserAccount>,
		entity: Entity,
	) -> Option<Did> {
		accounts.get(entity).ok()?.did.clone()
	}

	/// How the move of `user`'s to `site` went.
	fn of(user: Option<Did>, site: &str, outcome: Result) -> Self {
		let Err(err) = outcome else {
			return Self::new(user, format!("{site} keeps them now."));
		};
		#[cfg(feature = "json")]
		if let Some(unasked) = err.downcast_ref::<HostUnasked>() {
			return Self {
				unasked: Some(UnaskedMove {
					site: site.into(),
					says: unasked.says.clone(),
				}),
				..Self::new(
					user,
					format!(
						"{} keeps records for those that ask it to.",
						unasked.host
					),
				)
			};
		}
		#[cfg(feature = "json")]
		if let Some(unreached) = RuntimeUnreached::of(&err) {
			let from = match unreached.copied {
				Some(copied) => format!(
					"They can move without it, beginning from the copy made at \
					 {}. What it changed after that is asked about once it \
					 answers again.",
					copied.format_iso8601_mins()
				),
				None => "They can move without it, though no copy of them was \
				         made: they begin with what this device and your \
				         others hold. What it alone has is asked about once it \
				         answers again."
					.into(),
			};
			return Self {
				forced: Some(ForcedMove {
					site: site.into(),
					from: from.into(),
				}),
				..Self::new(
					user,
					format!("{} does not answer.", unreached.host),
				)
			};
		}
		Self::new(user, err.to_string())
	}
}

impl UserRecordsPart {
	/// Whether it holds other parts, so has no words of its own.
	fn is_group(self) -> bool {
		matches!(
			self,
			Self::Whole
				| Self::Move | Self::Ungranted
				| Self::Background
				| Self::Host | Self::Forced
				| Self::Unasked
		)
	}

	/// What the part says of `kept`, `None` where it is not shown.
	fn text(
		self,
		kept: &KeptRecords,
		outcome: Option<&UserRecordsOutcome>,
	) -> Option<SmolStr> {
		match self {
			Self::Whole => SmolStr::default().xsome(),
			Self::Move => kept.immovable.is_none().then(SmolStr::default),
			Self::Keeper => {
				let copied = match kept.copied {
					_ if kept.is_uncopied => {
						" They are copied nowhere else, as you asked, so if \
						 it vanishes what your devices hold is all there is."
							.into()
					}
					Some(copied) => format!(
						" They were last copied to your own account at {}, \
						 where whoever runs its server can read them.",
						copied.format_iso8601_mins()
					),
					None => String::new(),
				};
				Self::keeper(kept).map(|keeper| {
					format!("{keeper} keeps your records here.{copied}").into()
				})
			}
			Self::Unreached => kept.unreached.as_ref().map(|reason| {
				format!(
					"It is out of reach, so what you change waits on this \
					 device ({reason})."
				)
				.into()
			}),
			Self::Uncopied => kept.uncopied.as_ref().map(|reason| {
				format!(
					"The last try to copy them to your own account failed, and \
					 is made again soon ({reason})."
				)
				.into()
			}),
			Self::Ungranted => {
				kept.ungranted_host.is_some().then(SmolStr::default)
			}
			Self::UngrantedHost => kept.ungranted_host.as_ref().map(|host| {
				format!(
					"Your sign in does not let this page reach {host} yet. \
					 Sign in again to let it."
				)
				.into()
			}),
			Self::Refused => (!kept.refused.is_empty()).then(|| {
				format!("Some are on this device alone: {}.", {
					kept.refused.join("; ")
				})
				.into()
			}),
			Self::Host => kept.host.is_some().then(SmolStr::default),
			Self::HostTerms => kept.host.as_ref().map(Self::host_terms),
			Self::HostAgree => kept
				.host
				.as_ref()
				.filter(|host| host.since.is_none() && host.is_open)
				.map(|_| "Keep them here".into()),
			Self::HostEnd => kept
				.host
				.as_ref()
				.filter(|host| host.since.is_some())
				.map(|_| "Keep nothing here".into()),
			Self::Immovable => kept.immovable.as_ref().map(|reason| {
				let mut letters = reason.chars();
				let first = letters.next().unwrap_or_default();
				format!("{}{}.", first.to_uppercase(), letters.as_str()).into()
			}),
			Self::Background => {
				kept.background.is_some().then(SmolStr::default)
			}
			Self::BackgroundReason => {
				kept.background.as_ref().map(|background| {
					let reason = background.reason.trim_end_matches('.');
					match (background.since, background.is_unconfirmed) {
						(None, _) => format!(
							"While your devices are off, this can go on \
							 working for you: {reason}. It does nothing then \
							 until you let it, which you may take back here or \
							 at your own server. It then holds a sign in to \
							 your account for this package alone, and what it \
							 read or sent by then cannot be called back."
						),
						(Some(_), true) => format!(
							"This works for you while your devices are off: \
							 {reason}. Your server has yet to say you still let \
							 it, ie since your account moved to it: let it again."
						),
						(Some(since), false) => format!(
							"This works for you while your devices are off, as \
							 you let it on {}: {reason}.{}",
							since.format_iso8601_mins(),
							match background.vendors.is_empty() {
								true => String::new(),
								false => format!(
									" It answers {} as you.",
									background.vendors.join(", ")
								),
							}
						),
					}
					.into()
				})
			}
			Self::BackgroundAgree => kept
				.background
				.as_ref()
				.filter(|background| {
					background.since.is_none() || background.is_unconfirmed
				})
				.map(|_| "Let it".into()),
			Self::BackgroundStop => kept
				.background
				.as_ref()
				.filter(|background| background.since.is_some())
				.map(|_| "Stop it".into()),
			Self::CopyStop => Self::keeper(kept)
				.filter(|_| kept.immovable.is_none() && !kept.is_uncopied)
				.map(|_| "Keep no copy at your account".into()),
			Self::CopyBegin => {
				kept.is_uncopied.then(|| "Copy them to your account".into())
			}
			Self::Erase => Self::keeper(kept).map(|_| {
				match outcome.is_some_and(|outcome| outcome.is_erasing) {
					true => "Erase them for good",
					false => "Erase them",
				}
				.into()
			}),
			Self::Outcome => outcome.map(|outcome| outcome.said.clone()),
			Self::Forced => outcome
				.is_some_and(|outcome| outcome.forced.is_some())
				.then(SmolStr::default),
			Self::ForcedFrom => outcome
				.and_then(|outcome| outcome.forced.as_ref())
				.map(|forced| forced.from.clone()),
			Self::Unasked => outcome
				.is_some_and(|outcome| outcome.unasked.is_some())
				.then(SmolStr::default),
			Self::UnaskedTerms => outcome
				.and_then(|outcome| outcome.unasked.as_ref())
				.map(|unasked| unasked.says.clone()),
		}
	}

	/// Who keeps the records, `None` for one the user has yet to ask to.
	fn keeper(kept: &KeptRecords) -> Option<&SmolStr> {
		kept.keeper.as_ref().filter(|_| {
			kept.host.as_ref().is_none_or(|host| host.since.is_some())
		})
	}

	/// `bytes` as a person reads them.
	fn bytes(bytes: u64) -> String {
		match bytes {
			0..1_000 => format!("{bytes} bytes"),
			1_000..1_000_000 => format!("{} KB", bytes / 1_000),
			1_000_000..1_000_000_000 => format!("{} MB", bytes / 1_000_000),
			_ => format!("{:.1} GB", bytes as f64 / 1e9),
		}
	}

	/// On what terms `host` keeps them and how much of what it does it did.
	fn host_terms(host: &KeptHost) -> SmolStr {
		let backups = match host.backup_days {
			0 => String::new(),
			1 => " What you remove is in its backups for a day.".into(),
			days => {
				format!(" What you remove is in its backups for {days} days.")
			}
		};
		let Some(since) = host.since else {
			return match host.is_open {
				true => format!(
					"This site keeps your records only if you ask it to. {}{}",
					host.says, backups
				),
				false => "This site is taking nobody new for now, so your \
				          records stay on this device."
					.into(),
			}
			.into();
		};
		let used = host
			.used
			.iter()
			.map(|(what, used, most)| match what.as_str() {
				"bytes" => format!(
					"{} of {} sent",
					Self::bytes(*used),
					Self::bytes(*most)
				),
				what => format!("{used} of {most} {what}"),
			})
			.collect::<Vec<_>>();
		format!(
			"This site keeps {} of records for you, at most {}, since \
			 {}{}.{}{}",
			Self::bytes(host.records_bytes.0),
			Self::bytes(host.records_bytes.1),
			since.format_iso8601_mins(),
			match used.is_empty() {
				true => String::new(),
				false => format!(", and this month did {}", used.join(", ")),
			},
			backups,
			match &host.refusal {
				Some(refusal) => format!(" For now {refusal}."),
				None => String::new(),
			}
		)
		.into()
	}
}

impl UserRecordsView {
	/// Observer: the form asks for the move.
	fn ask(
		ev: On<Submit>,
		views: AncestorQuery<Entity, With<UserRecordsView>>,
		accounts: AncestorQuery<&'static UserAccount>,
		mut commands: Commands,
	) -> Result {
		let user = UserRecordsOutcome::user(&accounts, ev.form);
		let site = ev.values[UserRecordsControl::FIELD]
			.as_str()
			.unwrap_or_default()
			.trim();
		let view = views.get(ev.form)?;
		Self::begin(&mut commands, view, user, site.into(), false, None);
		OK
	}

	/// Observer: the user chose to move them without the one keeping them.
	fn ask_from_copy(
		ev: On<PointerUp>,
		views: AncestorQuery<(Entity, &'static UserRecordsOutcome)>,
		accounts: AncestorQuery<&'static UserAccount>,
		mut commands: Commands,
	) -> Result {
		let (view, outcome) = views.get(ev.event_target())?;
		let user = UserRecordsOutcome::user(&accounts, view);
		if let Some(forced) = &outcome.forced
			&& outcome.user == user
		{
			let site = forced.site.clone();
			Self::begin(&mut commands, view, user, site, true, None);
		}
		OK
	}

	/// Observer: the user agreed to the terms of the site they are to move to.
	fn agree_and_move(
		ev: On<PointerUp>,
		views: AncestorQuery<(Entity, &'static UserRecordsOutcome)>,
		accounts: AncestorQuery<&'static UserAccount>,
		mut commands: Commands,
	) -> Result {
		let (view, outcome) = views.get(ev.event_target())?;
		let user = UserRecordsOutcome::user(&accounts, view);
		if let Some(unasked) = &outcome.unasked
			&& outcome.user == user
		{
			let UnaskedMove { site, says } = unasked.clone();
			Self::begin(&mut commands, view, user, site, false, says.xsome());
		}
		OK
	}

	/// Observer: the user has their records kept here on the terms shown.
	fn keep(
		ev: On<PointerUp>,
		views: AncestorQuery<Entity, With<UserRecordsView>>,
		tables: UserTablesQuery,
		kept: Query<&KeptRecords>,
		accounts: AncestorQuery<&'static UserAccount>,
		mut commands: Commands,
	) -> Result {
		let view = views.get(ev.event_target())?;
		let agreed = tables
			.get(view)
			.and_then(|tables| kept.get(tables).ok())
			.and_then(|kept| kept.host.as_ref())
			.map(|host| host.says.clone());
		if agreed.is_some() {
			Self::ask_host(&mut commands, view, &accounts, agreed);
		}
		OK
	}

	/// Observer: the user has nothing kept here any more.
	fn end(
		ev: On<PointerUp>,
		views: AncestorQuery<Entity, With<UserRecordsView>>,
		accounts: AncestorQuery<&'static UserAccount>,
		mut commands: Commands,
	) -> Result {
		let view = views.get(ev.event_target())?;
		Self::ask_host(&mut commands, view, &accounts, None);
		OK
	}

	fn ask_host(
		commands: &mut Commands,
		view: Entity,
		accounts: &AncestorQuery<&'static UserAccount>,
		agreed: Option<SmolStr>,
	) {
		let user = UserRecordsOutcome::user(accounts, view);
		let (asking, done) = match agreed.is_some() {
			true => ("Asking it to…", "It keeps your records from here on."),
			false => ("Ending it…", "It keeps nothing for you any more."),
		};
		let (event, answer) = KeepUserRecords::new(view, agreed);
		let answer = (event.reply.clone(), answer);
		Self::ask_and_tell(
			commands,
			view,
			UserRecordsOutcome::new(user.clone(), asking),
			event,
			answer,
			move |answer| {
				let said = match answer {
					Ok(()) => done.to_string(),
					Err(err) => err.to_string(),
				};
				UserRecordsOutcome::new(user, said)
			},
		);
	}

	/// Trigger `event` on `view`, which says what is `asked` until it is
	/// answered, and then what `told` makes of the answer.
	fn ask_and_tell<Event, Answer>(
		commands: &mut Commands,
		view: Entity,
		asked: UserRecordsOutcome,
		event: Event,
		(reply, answer): (
			EventReply<Result<Answer>>,
			OnceValueRx<Result<Answer>>,
		),
		told: impl 'static
		+ Send
		+ Sync
		+ FnOnce(Result<Answer>) -> UserRecordsOutcome,
	) where
		Event: for<'t> EntityEvent<Trigger<'t>: Default>,
		Answer: 'static + Send + Sync,
	{
		commands
			.entity(view)
			.insert(asked)
			.trigger(|_| event)
			.queue(move |_: EntityWorldMut| {
				reply.refuse_unclaimed(
					"this runtime keeps nobody's records: its build has no \
					 `json`",
				);
			})
			.queue_async(async move |view: AsyncEntity| -> Result {
				let outcome = told(answer.wait().await);
				view.insert(outcome).await.ok();
				OK
			});
	}

	/// Move `user`'s to `site`, on the terms of its they `agreed` to where it
	/// has any, said on `view`.
	fn begin(
		commands: &mut Commands,
		view: Entity,
		user: Option<Did>,
		site: SmolStr,
		is_from_copy: bool,
		agreed: Option<SmolStr>,
	) {
		let (mut event, answer) =
			MoveUserRecords::new(view, site.clone(), is_from_copy);
		event.agreed = agreed;
		let answer = (event.reply.clone(), answer);
		Self::ask_and_tell(
			commands,
			view,
			UserRecordsOutcome::new(user.clone(), "Moving them…"),
			event,
			answer,
			move |answer| UserRecordsOutcome::of(user, &site, answer),
		);
	}

	/// Observer: the user lets the package work while their devices are off.
	fn let_background(
		ev: On<PointerUp>,
		views: AncestorQuery<Entity, With<UserRecordsView>>,
		accounts: AncestorQuery<&'static UserAccount>,
		mut commands: Commands,
	) -> Result {
		let view = views.get(ev.event_target())?;
		Self::ask_background(&mut commands, view, &accounts, true);
		OK
	}

	/// Observer: the user takes that back.
	fn stop_background(
		ev: On<PointerUp>,
		views: AncestorQuery<Entity, With<UserRecordsView>>,
		accounts: AncestorQuery<&'static UserAccount>,
		mut commands: Commands,
	) -> Result {
		let view = views.get(ev.event_target())?;
		Self::ask_background(&mut commands, view, &accounts, false);
		OK
	}

	fn ask_background(
		commands: &mut Commands,
		view: Entity,
		accounts: &AncestorQuery<&'static UserAccount>,
		is_let: bool,
	) {
		let user = UserRecordsOutcome::user(accounts, view);
		let (event, answer) = LetBackground::new(view, is_let);
		let answer = (event.reply.clone(), answer);
		let asking = match is_let {
			true => "Asking your server…",
			false => "Stopping it…",
		};
		Self::ask_and_tell(
			commands,
			view,
			UserRecordsOutcome::new(user.clone(), asking),
			event,
			answer,
			move |answer| {
				let said = match (answer, is_let) {
					(Err(err), _) => err.to_string(),
					(Ok(Some(url)), _) => {
						format!("Open this in a browser to let it: {url}")
					}
					(Ok(None), true) => "Your server asks you now.".into(),
					(Ok(None), false) => {
						"It does nothing more while your devices are off."
							.into()
					}
				};
				UserRecordsOutcome::new(user, said)
			},
		);
	}

	/// Observer: the user wants no copy at their account.
	fn stop_copying(
		ev: On<PointerUp>,
		views: AncestorQuery<Entity, With<UserRecordsView>>,
		accounts: AncestorQuery<&'static UserAccount>,
		mut commands: Commands,
	) -> Result {
		let view = views.get(ev.event_target())?;
		Self::ask_copy(&mut commands, view, &accounts, false);
		OK
	}

	/// Observer: the user wants one again.
	fn begin_copying(
		ev: On<PointerUp>,
		views: AncestorQuery<Entity, With<UserRecordsView>>,
		accounts: AncestorQuery<&'static UserAccount>,
		mut commands: Commands,
	) -> Result {
		let view = views.get(ev.event_target())?;
		Self::ask_copy(&mut commands, view, &accounts, true);
		OK
	}

	fn ask_copy(
		commands: &mut Commands,
		view: Entity,
		accounts: &AncestorQuery<&'static UserAccount>,
		is_copied: bool,
	) {
		let user = UserRecordsOutcome::user(accounts, view);
		let (event, answer) = CopyUserRecords::new(view, is_copied);
		let answer = (event.reply.clone(), answer);
		let (asking, done) = match is_copied {
			true => ("Copying them…", "They are copied there within the hour."),
			false => ("Removing the copy…", "The copy is gone."),
		};
		Self::ask_and_tell(
			commands,
			view,
			UserRecordsOutcome::new(user.clone(), asking),
			event,
			answer,
			move |answer| {
				let said = match answer {
					Ok(()) => done.to_string(),
					Err(err) => err.to_string(),
				};
				UserRecordsOutcome::new(user, said)
			},
		);
	}

	/// Observer: the user erases what the runtime keeps, asked first whether
	/// they mean to.
	fn erase(
		ev: On<PointerUp>,
		views: AncestorQuery<Entity, With<UserRecordsView>>,
		outcomes: Query<&UserRecordsOutcome>,
		accounts: AncestorQuery<&'static UserAccount>,
		mut commands: Commands,
	) -> Result {
		let view = views.get(ev.event_target())?;
		let user = UserRecordsOutcome::user(&accounts, view);
		let is_asked = outcomes
			.get(view)
			.is_ok_and(|outcome| outcome.is_erasing && outcome.user == user);
		if !is_asked {
			commands.entity(view).insert(UserRecordsOutcome {
				is_erasing: true,
				..UserRecordsOutcome::new(
					user,
					"Every record kept here is erased, on each of your \
					 devices and in the copy at your own account, and nothing \
					 brings them back. Your account stays as it is. Press \
					 again if you mean to.",
				)
			});
			return OK;
		}
		let (event, answer) = EraseUserRecords::new(view);
		let answer = (event.reply.clone(), answer);
		Self::ask_and_tell(
			&mut commands,
			view,
			UserRecordsOutcome::new(user.clone(), "Erasing them…"),
			event,
			answer,
			move |answer| {
				let said = match answer {
					Ok(()) => "They are gone.".to_string(),
					Err(err) => err.to_string(),
				};
				UserRecordsOutcome::new(user, said)
			},
		);
		OK
	}

	/// Observer: the user signs in again, the page leaving for their server.
	fn sign_in_again(
		ev: On<PointerUp>,
		views: AncestorQuery<Entity, With<UserRecordsView>>,
		accounts: AncestorQuery<&'static UserAccount>,
		mut commands: Commands,
	) -> Result {
		let view = views.get(ev.event_target())?;
		let Some(did) = UserRecordsOutcome::user(&accounts, view) else {
			return OK;
		};
		let (event, outcome) = SignIn::new(view, did.as_str());
		let reply = event.reply.clone();
		commands
			.entity(view)
			.trigger(|_| event)
			.queue(move |_: EntityWorldMut| SignIn::refuse_unanswered(&reply))
			.queue_async(async move |view: AsyncEntity| -> Result {
				if let Err(err) = outcome.wait().await {
					let said = err.to_string();
					view.insert(UserRecordsOutcome::new(Some(did), said))
						.await
						.ok();
				}
				OK
			});
		OK
	}

	/// System: show each part by where the user's records are, none of it
	/// where no runtime keeps any for them.
	pub(crate) fn show(
		parts: Query<(Entity, &UserRecordsPart, Option<&Children>)>,
		tables: UserTablesQuery,
		kept: Query<&KeptRecords>,
		outcomes: AncestorQuery<&'static UserRecordsOutcome>,
		accounts: AncestorQuery<&'static UserAccount>,
		mut nodes: ParamSet<(ElementQueryMut, Query<&mut Value>)>,
	) {
		for (entity, part, children) in parts.iter() {
			let user = UserRecordsOutcome::user(&accounts, entity);
			let outcome = outcomes
				.get(entity)
				.ok()
				.filter(|outcome| outcome.user == user);
			let text = tables
				.get(entity)
				.and_then(|tables| kept.get(tables).ok())
				.and_then(|kept| part.text(kept, outcome));
			if let Ok(mut element) = nodes.p0().get_mut(entity)
				&& element.contains_attribute("hidden") == text.is_some()
			{
				match text.is_some() {
					true => {
						element.remove_attribute("hidden");
					}
					false => {
						element.set_attribute("hidden", "");
					}
				}
			}
			if part.is_group() {
				continue;
			}
			let text = text.unwrap_or_default();
			for child in children.into_iter().flatten() {
				if let Ok(mut value) = nodes.p1().get_mut(*child) {
					value.set_if_neq(Value::from(text.clone()));
				}
			}
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	/// The control on a page whose user's records are kept as `kept` says,
	/// each move answered by `answer`.
	fn world(
		kept: Option<KeptRecords>,
		answer: impl 'static + Send + Sync + Fn(&MoveUserRecords) -> Result,
	) -> (World, Entity) {
		let mut world = (
			TemplatePlugin,
			ScenePlugin,
			RecordPlugin,
			BsxDefaultsPlugin,
			FormPlugin,
		)
			.into_world();
		world.add_observer(move |ev: On<MoveUserRecords>| {
			ev.reply.claim().unwrap().signal(answer(&ev));
		});
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		let mut tables = world.spawn((
			ChildOf(root),
			TableStore::new(InMemoryTableStore::new()),
			UserTableStore,
		));
		if let Some(kept) = kept {
			tables.insert(kept);
		}
		let page = world
			.spawn_template(rsx! { <main><UserRecordsControl/></main> })
			.unwrap()
			.id();
		world.entity_mut(page).insert(ChildOf(root));
		world.update_local();
		(world, page)
	}

	fn text(world: &mut World, page: Entity) -> String {
		world.update_local();
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				world,
				page,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	async fn submit(world: &mut World, page: Entity, site: &str) -> String {
		let form = world
			.query_once::<(Entity, &UserRecordsPart)>()
			.into_iter()
			.find(|(_, part)| **part == UserRecordsPart::Move)
			.unwrap()
			.0;
		let values = value!({ "site": site });
		world
			.entity_mut(form)
			.trigger(|form| Submit { form, values });
		AsyncRunner::settle_async_tasks(world).await;
		text(world, page)
	}

	fn kept() -> KeptRecords {
		KeptRecords {
			keeper: Some("todos.example".into()),
			copied: Some(Timestamp::from_secs(1_760_000_000)),
			..default()
		}
	}

	/// A visitor is shown nothing, a user who keeps their records and a form
	/// moving them, whose refusal is said beside it.
	#[beet_core::test]
	async fn moves_them_where_the_user_says() {
		let (mut world, page) = world(None, |_| OK);
		text(&mut world, page)
			.xpect_contains(r#"<div hidden="" class="user-records">"#)
			.xnot()
			.xpect_contains("keeps your records");

		let (mut world, page) = self::world(Some(kept()), |ev| {
			ev.is_from_copy.xpect_false();
			match ev.host.as_str() {
				"shed.example" => OK,
				host => bevybail!("`{host}` serves no such package"),
			}
		});
		text(&mut world, page)
			.xpect_contains("todos.example keeps your records here.")
			.xpect_contains("copied to your own account at 2025-10-09")
			.xnot()
			.xpect_contains("out of reach");
		submit(&mut world, page, "nowhere.example")
			.await
			.xpect_contains("serves no such package");
		submit(&mut world, page, " shed.example ")
			.await
			.xpect_contains("shed.example keeps them now.");
	}

	/// Press the button under `part`.
	async fn press(
		world: &mut World,
		page: Entity,
		part: UserRecordsPart,
	) -> String {
		let group = world
			.query_once::<(Entity, &UserRecordsPart)>()
			.into_iter()
			.find(|(_, held)| **held == part)
			.unwrap()
			.0;
		let button = world
			.entity(group)
			.get::<Children>()
			.unwrap()
			.last()
			.copied()
			.unwrap();
		world.entity_mut(button).trigger(PointerUp::new(button));
		AsyncRunner::settle_async_tasks(world).await;
		text(world, page)
	}

	/// Where the one keeping them does not answer nothing moves until the user
	/// says to do without it, told what that begins from.
	#[cfg(feature = "json")]
	#[beet_core::test]
	async fn moves_without_it_once_told_what_from() {
		for (copied, from) in [
			(
				Some(Timestamp::from_secs(1_760_000_000)),
				"the copy made at 2025-10-09",
			),
			(None, "no copy of them was made"),
		] {
			let (mut world, page) =
				self::world(Some(kept()), move |ev| match ev.is_from_copy {
					true => OK,
					false => Err(RuntimeUnreached {
						host: "todos.example".into(),
						reason: "no answer".into(),
						copied,
					}
					.into()),
				});
			text(&mut world, page).xnot().xpect_contains("without it,");
			submit(&mut world, page, "shed.example")
				.await
				.xpect_contains("todos.example does not answer.")
				.xpect_contains(from)
				.xnot()
				.xpect_contains("shed.example keeps them now.");
			// nobody signing in after them is told of it, or offered it
			let did = Did::parse("did:plc:7bxw2ljdoqcny4rio7oiqsru").unwrap();
			world.global_mut().insert(UserAccount {
				did: Some(did),
				..default()
			});
			text(&mut world, page).xnot().xpect_contains(from);
			press(&mut world, page, UserRecordsPart::Forced)
				.await
				.xnot()
				.xpect_contains("shed.example keeps them now.");
			world.global_mut().insert(UserAccount::default());
			press(&mut world, page, UserRecordsPart::Forced)
				.await
				.xpect_contains("shed.example keeps them now.")
				.xnot()
				.xpect_contains(from);
		}
	}

	/// A site the sign in lets the page reach no more is said, with a button
	/// signing the same account in again.
	#[beet_core::test]
	async fn signs_in_again_to_reach_it() {
		let (mut world, page) = self::world(
			Some(KeptRecords {
				ungranted_host: Some("shed.example".into()),
				..kept()
			}),
			|_| OK,
		);
		let did = Did::parse("did:plc:7bxw2ljdoqcny4rio7oiqsru").unwrap();
		world.global_mut().insert(UserAccount {
			did: Some(did.clone()),
			..default()
		});
		world.add_observer(move |ev: On<SignIn>| {
			ev.account.as_str().xpect_eq(did.as_str());
			ev.reply
				.claim()
				.unwrap()
				.signal(Err(bevyhow!("your server is asleep")));
		});
		text(&mut world, page)
			.xpect_contains("reach shed.example yet")
			.xnot()
			.xpect_contains("out of reach");
		press(&mut world, page, UserRecordsPart::Ungranted)
			.await
			.xpect_contains("your server is asleep");
	}

	/// One out of reach is said so, and records that cannot move are offered
	/// no form.
	#[beet_core::test]
	async fn says_what_is_amiss() {
		let (mut world, page) = world(
			Some(KeptRecords {
				unreached: Some("no answer".into()),
				refused: vec!["it is too large".into()],
				..kept()
			}),
			|_| OK,
		);
		text(&mut world, page)
			.xpect_contains("waits on this device (no answer)")
			.xpect_contains("Some are on this device alone: it is too large.");

		let (mut world, page) = self::world(
			Some(KeptRecords {
				immovable: Some("your host keeps no private space".into()),
				..kept()
			}),
			|_| OK,
		);
		text(&mut world, page)
			.xpect_contains("Your host keeps no private space.")
			.xpect_contains("<form hidden");
	}

	/// Press `part`, itself a button.
	fn press_part(world: &mut World, part: UserRecordsPart) {
		let button = world
			.query_once::<(Entity, &UserRecordsPart)>()
			.into_iter()
			.find(|(_, held)| **held == part)
			.unwrap()
			.0;
		world.entity_mut(button).trigger(PointerUp::new(button));
	}

	/// A user is shown what is done while their devices are off and why, and
	/// lets it or stops it, a runtime that is no page telling them where to
	/// agree. They are asked twice before anything is erased.
	#[beet_core::test]
	async fn lets_it_work_and_erases() {
		let background = KeptBackground {
			reason: "Answers your guests while your phone is off".into(),
			..default()
		};
		let (mut world, page) = self::world(
			Some(KeptRecords {
				background: Some(background.clone()),
				..kept()
			}),
			|_| OK,
		);
		let asked = Store::<Vec<&'static str>>::default();
		world.add_observer(move |ev: On<LetBackground>| {
			asked.push(if ev.is_let { "let" } else { "stop" });
			let url = ev.is_let.then(|| "https://pds.example/consent".into());
			ev.reply.claim().unwrap().signal(Ok(url));
		});
		world.add_observer(move |ev: On<EraseUserRecords>| {
			asked.push("erase");
			ev.reply.claim().unwrap().signal(OK);
		});
		text(&mut world, page)
			.xpect_contains("for you: Answers your guests while your phone")
			.xpect_contains("It does nothing then until you let it")
			.xpect_contains("Let it<")
			.xnot()
			.xpect_contains("Stop it");
		press_part(&mut world, UserRecordsPart::BackgroundAgree);
		AsyncRunner::settle_async_tasks(&mut world).await;
		text(&mut world, page).xpect_contains(
			"Open this in a browser to let it: https://pds.example/consent",
		);

		let tables =
			world.query_filtered_once::<Entity, With<KeptRecords>>()[0];
		world.entity_mut(tables).insert(KeptRecords {
			background: Some(KeptBackground {
				since: Some(Timestamp::from_secs(1_760_000_000)),
				vendors: vec!["whatsapp".into()],
				..background
			}),
			..kept()
		});
		text(&mut world, page)
			.xpect_contains("as you let it on 2025-10-09")
			.xpect_contains("It answers whatsapp as you.")
			.xpect_contains("Stop it")
			.xnot()
			.xpect_contains("Let it<");
		press_part(&mut world, UserRecordsPart::BackgroundStop);
		AsyncRunner::settle_async_tasks(&mut world).await;
		asked.get().xpect_eq(vec!["let", "stop"]);

		press_part(&mut world, UserRecordsPart::Erase);
		text(&mut world, page)
			.xpect_contains("nothing brings them back")
			.xpect_contains("Erase them for good");
		asked.get().len().xpect_eq(2);
		press_part(&mut world, UserRecordsPart::Erase);
		AsyncRunner::settle_async_tasks(&mut world).await;
		asked.get().xpect_eq(vec!["let", "stop", "erase"]);
		text(&mut world, page).xpect_contains("They are gone.");
	}

	/// A user may refuse the copy at their account before any is made, and is
	/// told what that leaves them, then have one made again.
	#[beet_core::test]
	async fn refuses_a_copy() {
		let (mut world, page) = self::world(Some(kept()), |_| OK);
		let asked = Store::<Vec<bool>>::default();
		world.add_observer(move |ev: On<CopyUserRecords>| {
			asked.push(ev.is_copied);
			ev.reply.claim().unwrap().signal(OK);
		});
		text(&mut world, page)
			.xpect_contains("Keep no copy at your account")
			.xnot()
			.xpect_contains("Copy them to your account");
		press_part(&mut world, UserRecordsPart::CopyStop);
		AsyncRunner::settle_async_tasks(&mut world).await;
		text(&mut world, page).xpect_contains("The copy is gone.");

		let tables =
			world.query_filtered_once::<Entity, With<KeptRecords>>()[0];
		world.entity_mut(tables).insert(KeptRecords {
			is_uncopied: true,
			..kept()
		});
		text(&mut world, page)
			.xpect_contains("copied nowhere else, as you asked")
			.xnot()
			.xpect_contains("Keep no copy at your account");
		press_part(&mut world, UserRecordsPart::CopyBegin);
		AsyncRunner::settle_async_tasks(&mut world).await;
		text(&mut world, page)
			.xpect_contains("They are copied there within the hour.");
		asked.get().xpect_eq(vec![false, true]);
	}

	/// Where records are kept for those alone that ask, a user is shown on what
	/// terms and agrees to those, then what was done for them, and ends it.
	#[beet_core::test]
	async fn asks_it_to_keep_them() {
		let host = KeptHost {
			says: "Free while this is tried out.".into(),
			is_open: true,
			backup_days: 30,
			records_bytes: (2_000, 50_000_000),
			..default()
		};
		let kept_by = |host: &KeptHost| KeptRecords {
			host: Some(host.clone()),
			..kept()
		};
		let (mut world, page) = self::world(Some(kept_by(&host)), |_| OK);
		let asked = Store::<Vec<Option<SmolStr>>>::default();
		world.add_observer(move |ev: On<KeepUserRecords>| {
			asked.push(ev.agreed.clone());
			ev.reply.claim().unwrap().signal(OK);
		});
		text(&mut world, page)
			.xpect_contains("only if you ask it to. Free while")
			.xpect_contains("in its backups for 30 days")
			.xpect_contains("Keep them here<")
			.xnot()
			.xpect_contains("todos.example keeps your records")
			.xnot()
			.xpect_contains("Erase them<")
			.xnot()
			.xpect_contains("Keep nothing here<");
		press_part(&mut world, UserRecordsPart::HostAgree);
		AsyncRunner::settle_async_tasks(&mut world).await;
		text(&mut world, page).xpect_contains("keeps your records from here");

		let tables =
			world.query_filtered_once::<Entity, With<KeptRecords>>()[0];
		world.entity_mut(tables).insert(kept_by(&KeptHost {
			since: Some(Timestamp::from_secs(1_760_000_000)),
			used: vec![
				("calls".into(), 12, 500),
				("bytes".into(), 3_000, 1_000_000_000),
			],
			refusal: Some("it was suspended (a rehearsal)".into()),
			..host.clone()
		}));
		text(&mut world, page)
			.xpect_contains(
				"keeps 2 KB of records for you, at most 50 MB, since 2025-10-09",
			)
			.xpect_contains("12 of 500 calls, 3 KB of 1.0 GB sent")
			.xpect_contains("For now it was suspended (a rehearsal).")
			.xpect_contains("Erase them<")
			.xnot()
			.xpect_contains("Keep them here<");
		press_part(&mut world, UserRecordsPart::HostEnd);
		AsyncRunner::settle_async_tasks(&mut world).await;
		asked
			.get()
			.xpect_eq(vec![Some("Free while this is tried out.".into()), None]);

		// one taking nobody new offers nothing
		world.entity_mut(tables).insert(kept_by(&KeptHost {
			is_open: false,
			..host
		}));
		text(&mut world, page)
			.xpect_contains("taking nobody new for now")
			.xnot()
			.xpect_contains("Keep them here<");
	}

	/// A move to a site keeping records on terms waits for the user to agree to
	/// those.
	#[cfg(feature = "json")]
	#[beet_core::test]
	async fn agrees_before_they_move() {
		let (mut world, page) =
			self::world(Some(kept()), |ev| match &ev.agreed {
				Some(agreed) => {
					agreed.as_str().xpect_eq("Free for a year.");
					OK
				}
				None => Err(HostUnasked {
					host: "shed.example".into(),
					says: "Free for a year.".into(),
				}
				.into()),
			});
		submit(&mut world, page, "shed.example")
			.await
			.xpect_contains("for those that ask it to.")
			.xpect_contains("Free for a year.");
		press(&mut world, page, UserRecordsPart::Unasked)
			.await
			.xpect_contains("shed.example keeps them now.")
			.xnot()
			.xpect_contains("Free for a year.");
	}
}
