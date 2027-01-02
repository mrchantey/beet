//! [`UserAccountControl`]: who the user is signed in as, and the form that
//! signs them in and out.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// A sign in and sign out for the user of the page, placed by its author
/// wherever it belongs, ie a layout's header:
///
/// ```html
/// <UserAccountControl/>
/// ```
///
/// A visitor is shown a form taking their atproto handle, which leaves for
/// their own server ([`SignIn`]), and a signed-in user who they are and the
/// button that signs them out ([`SignOut`]). The form says who can read what
/// an account keeps, since signing in is where it starts. A refusal is shown beside either,
/// ie a handle naming nobody, a sign in the user turned down or a session
/// that ended ([`UserAccount::failure`]). A terminal, which leaves for
/// nowhere, links to where to approve the sign in until it is
/// ([`UserAccount::consent`]), which a click opens, or over ssh copies to the
/// clipboard of whoever is connected. Someone connected to a server that lets them
/// sign in ([`SignInPaste`]) pastes back beneath it what their browser then
/// shows ([`AnswerSignIn`]), and is kept signed in for the key they connected
/// with unless they say otherwise. An account whose server cannot do
/// what the package asks of it is told what still works
/// ([`UserAccount::lacks`]).
///
/// One with no account yet is offered one where its author names a provider:
///
/// ```html
/// <UserAccountControl provider="pds.example"/>
/// ```
///
/// They read who would keep the account, what it asks of them and that they may
/// move, as the provider says it at that moment ([`OfferAccount`]), and leave
/// for its page only then ([`CreateAccount`]), returning signed in.
///
/// A user whose identity changed since this device last looked is told when,
/// and until when it may be undone ([`IdentityChange`]).
///
/// The site serves `<AtprotoSignInRoutes/>` for a sign in to return to. A page
/// is served to everyone alike, so it arrives as a visitor's and shows its
/// user as its runtime boots, which a page holding one does at once. An author
/// wanting other words binds `$entity:UserAccount/UserAccount.did` and calls
/// `target.sign_in(account)`, `target.create_account(provider)` and
/// `target.sign_out()` from a script.
#[template]
pub fn UserAccountControl(
	/// Where a visitor with no account may begin one, ie `pds.example`.
	#[prop(default)]
	provider: Option<SmolStr>,
) -> impl Bundle {
	let create = provider.is_some().then(|| {
		rsx! {
			<span {UserAccountPart::Visitor}>
				<Button
					variant=ButtonVariant::Text
					action=true
					{OnSpawn::observe(UserAccountView::ask_offer)}
				>"Create an account"</Button>
			</span>
			<section {(UserAccountPart::Offer, Attribute::bundle("hidden", ""))}>
				<p>
					<strong {UserAccountPart::OfferProvider}>""</strong>
					" would keep your account. It works in every app of the same open network, this one among them."
				</p>
				<p {UserAccountPart::OfferAsks}>""</p>
				<p>"You can move to another provider whenever you like, with everything you made and everyone who follows you."</p>
				<p>
					<a {(UserAccountPart::OfferTerms, Attribute::bundle("hidden", ""))}>"Its terms"</a>" "
					<a {(UserAccountPart::OfferPrivacy, Attribute::bundle("hidden", ""))}>"Its privacy policy"</a>
				</p>
				<Button
					action=true
					{OnSpawn::observe(UserAccountView::create_account)}
				>"Go there to begin"</Button>
				<Button
					variant=ButtonVariant::Text
					action=true
					{OnSpawn::observe(UserAccountView::decline_offer)}
				>"Not now"</Button>
			</section>
		}
	});
	let provider = OnSpawn::insert_option(provider.map(UserAccountProvider));
	rsx! {
		<div {(UserAccountView, provider)}>
			<Form {(UserAccountPart::Visitor, OnSpawn::observe(UserAccountView::sign_in))}>
				<TextField
					name={UserAccountControl::FIELD}
					placeholder="you.example.com"
					{(
						Attribute::bundle("aria-label", "Your atproto handle"),
						Attribute::bundle("autocomplete", "username"),
					)}
				/>
				<Button variant=ButtonVariant::Text>"Sign in"</Button>
			</Form>
			{create}
			<p {UserAccountPart::Visitor}>{UserAccountControl::PRIVACY}</p>
			<span {(UserAccountPart::User, Attribute::bundle("hidden", ""))}>
				"Signed in as "<strong {UserAccountPart::Name}>""</strong>" "
				<Button
					variant=ButtonVariant::Text
					action=true
					{OnSpawn::observe(UserAccountView::sign_out)}
				>"Sign out"</Button>
			</span>
			<div {(
				UserAccountPart::Changed,
				Attribute::bundle("hidden", ""),
				Attribute::bundle("role", "alert"),
			)}>
				<p {UserAccountPart::ChangedWhen}>""</p>
				<Button
					variant=ButtonVariant::Text
					action=true
					{OnSpawn::observe(UserAccountView::accept_change)}
				>"That was me"</Button>
			</div>
			<p {(UserAccountPart::Lacks, Attribute::bundle("hidden", ""))}>""</p>
			<p {(UserAccountPart::Consent, Attribute::bundle("hidden", ""))}>
				"Approve the sign in in your browser, at "
				<a {(UserAccountPart::ConsentUrl, Attribute::bundle("hidden", ""))}>""</a>
			</p>
			<Form {(
				UserAccountPart::Paste,
				Attribute::bundle("hidden", ""),
				OnSpawn::observe(UserAccountView::answer_sign_in),
			)}>
				<TextField
					name={UserAccountControl::ANSWER_FIELD}
					placeholder="paste the line it shows you"
					{(
						Attribute::bundle("aria-label", "The line your browser shows"),
						Attribute::bundle("autocomplete", "off"),
					)}
				/>
				<label {(UserAccountPart::Keep, Attribute::bundle("hidden", ""))}>
					<Checkbox
						name={UserAccountControl::KEEP_FIELD.to_string()}
						checked=true
					/>
					<span {UserAccountPart::KeepKey}>""</span>
				</label>
				<Button variant=ButtonVariant::Text>"Finish signing in"</Button>
			</Form>
			<p {(
				UserAccountPart::Failure,
				Attribute::bundle("hidden", ""),
				Attribute::bundle("role", "alert"),
			)}>""</p>
		</div>
	}
}

impl UserAccountControl {
	/// What a user ought to know of where their account keeps things, said
	/// where they sign in: a space is private by permission alone.
	pub const PRIVACY: &'static str = "What you save to your account is private but not encrypted: the server \
		 hosting your account can read it.";
	/// The name of the field taking the handle.
	const FIELD: &'static str = "account";
	/// The name of the field taking the answer pasted back.
	const ANSWER_FIELD: &'static str = "answer";
	/// The name of the field asking whether the sign in is kept.
	const KEEP_FIELD: &'static str = "keep";
}

/// A page holding one shows its user as it opens.
impl NeedsRuntime for UserAccountControl {}

/// The root of a [`UserAccountControl`].
#[derive(Debug, Clone, Copy, Component)]
pub struct UserAccountView;

/// A part of a [`UserAccountControl`], shown by who the user is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub(crate) enum UserAccountPart {
	/// The form, a visitor's.
	Visitor,
	/// Who the user is and the way out, a signed-in user's.
	User,
	/// The name they go by.
	Name,
	/// What went wrong.
	Failure,
	/// What the account's server cannot do ([`UserAccount::lacks`]).
	Lacks,
	/// The user is asked to consent elsewhere, a terminal's.
	Consent,
	/// The address they do so at.
	ConsentUrl,
	/// The form taking the answer, a connected person's.
	Paste,
	/// Whether to keep the sign in, one's who connected with a key.
	Keep,
	/// The key it is kept for.
	KeepKey,
	/// What the provider says of an account there, a visitor's who asked.
	Offer,
	/// The provider.
	OfferProvider,
	/// What it asks for.
	OfferAsks,
	/// The link to its terms.
	OfferTerms,
	/// The link to what it does with what it is told.
	OfferPrivacy,
	/// That who the user is was changed ([`IdentityChange`]).
	Changed,
	/// When, and until when it is undone.
	ChangedWhen,
}

/// On a [`UserAccountView`]: where a visitor may begin an account.
#[derive(Debug, Clone, Component)]
pub(crate) struct UserAccountProvider(SmolStr);

/// On a [`UserAccountView`]: the offer its visitor is reading.
#[derive(Debug, Clone, Component)]
pub(crate) struct UserAccountOffer(AccountOffer);

impl UserAccountOffer {
	/// What the provider asks for, in a sentence.
	fn asks(&self) -> String {
		let asks = [
			(self.0.invited, "an invitation from whoever runs it"),
			(self.0.phone, "a phone number"),
		]
		.into_iter()
		.filter_map(|(asked, what)| asked.then_some(what))
		.collect::<Vec<_>>();
		let asks = match asks.is_empty() {
			true => "Anyone may begin one.".to_string(),
			false => format!("To begin one you need {}.", asks.join(" and ")),
		};
		match self.0.domains.is_empty() {
			true => asks,
			false => format!(
				"{asks} The name it gives you ends in {}.",
				self.0
					.domains
					.iter()
					.map(SmolStr::as_str)
					.collect::<Vec<_>>()
					.join(" or ")
			),
		}
	}
}

/// On a [`UserAccountView`]: why the last [`SignIn`] or [`SignOut`] it asked
/// for was refused before the page left.
#[derive(Debug, Clone, Component)]
pub(crate) struct UserAccountRefusal(SmolStr);

impl UserAccountRefusal {
	/// What `err` says, without where in beet's source it was raised.
	fn new(err: &BevyError) -> Self {
		Self(BevyhowError::unlocated(&err.to_string()).into())
	}
}

impl UserAccountView {
	/// Observer: the form asks for its account's sign in.
	fn sign_in(
		ev: On<Submit>,
		views: AncestorQuery<Entity, With<UserAccountView>>,
		mut commands: Commands,
	) -> Result {
		let account = ev.values[UserAccountControl::FIELD]
			.as_str()
			.unwrap_or_default()
			.trim()
			.to_string();
		let view = views.get(ev.form)?;
		if account.is_empty() {
			commands.entity(view).insert(UserAccountRefusal(
				"type your handle, ie you.example.com".into(),
			));
			return OK;
		}
		let (event, outcome) = SignIn::new(view, account);
		Self::ask(&mut commands, view, event.reply.clone(), event, outcome);
		OK
	}

	/// Observer: the form answers the sign in under way with what was pasted.
	fn answer_sign_in(
		ev: On<Submit>,
		views: AncestorQuery<Entity, With<UserAccountView>>,
		mut commands: Commands,
	) -> Result {
		let answer = ev.values[UserAccountControl::ANSWER_FIELD]
			.as_str()
			.unwrap_or_default()
			.trim()
			.to_string();
		let keep = ev.values[UserAccountControl::KEEP_FIELD]
			.as_bool()
			.unwrap_or_default();
		let view = views.get(ev.form)?;
		if answer.is_empty() {
			commands.entity(view).insert(UserAccountRefusal(
				"paste the line your browser shows once you approve".into(),
			));
			return OK;
		}
		let (event, outcome) = AnswerSignIn::new(view, answer, keep);
		Self::ask(&mut commands, view, event.reply.clone(), event, outcome);
		OK
	}

	/// Observer: the button asks for the sign out.
	fn sign_out(
		ev: On<PointerUp>,
		views: AncestorQuery<Entity, With<UserAccountView>>,
		mut commands: Commands,
	) -> Result {
		let view = views.get(ev.event_target())?;
		let (event, outcome) = SignOut::new(view);
		Self::ask(&mut commands, view, event.reply.clone(), event, outcome);
		OK
	}

	/// Observer: a visitor asks what the provider offers.
	fn ask_offer(
		ev: On<PointerUp>,
		views: AncestorQuery<(Entity, &'static UserAccountProvider)>,
		mut commands: Commands,
	) -> Result {
		let (view, provider) = views.get(ev.event_target())?;
		let (event, offer) = OfferAccount::new(view, provider.0.clone());
		let reply = event.reply.clone();
		Self::trigger(&mut commands, view, reply, event);
		commands.entity(view).queue_async(
			async move |view: AsyncEntity| -> Result {
				match offer.wait().await {
					Ok(offer) => view.insert(UserAccountOffer(offer)).await,
					Err(err) => {
						view.insert(UserAccountRefusal::new(&err)).await
					}
				}
				.ok();
				OK
			},
		);
		OK
	}

	/// Observer: the visitor who read the offer leaves to begin.
	fn create_account(
		ev: On<PointerUp>,
		views: AncestorQuery<(Entity, &'static UserAccountProvider)>,
		mut commands: Commands,
	) -> Result {
		let (view, provider) = views.get(ev.event_target())?;
		let (event, outcome) = CreateAccount::new(view, provider.0.clone());
		Self::ask(&mut commands, view, event.reply.clone(), event, outcome);
		OK
	}

	/// Observer: the visitor who read the offer stays.
	fn decline_offer(
		ev: On<PointerUp>,
		views: AncestorQuery<Entity, With<UserAccountView>>,
		mut commands: Commands,
	) -> Result {
		commands
			.entity(views.get(ev.event_target())?)
			.remove::<(UserAccountOffer, UserAccountRefusal)>();
		OK
	}

	/// Observer: the user knows of the change they are told of.
	fn accept_change(ev: On<PointerUp>, mut commands: Commands) {
		commands
			.entity(ev.event_target())
			.trigger(|entity| AcceptIdentityChange { entity });
	}

	/// Trigger `event` and show its refusal on `view`, one nothing in the
	/// runtime answers refused here.
	fn ask<E: for<'a> EntityEvent<Trigger<'a>: Default>>(
		commands: &mut Commands,
		view: Entity,
		reply: EventReply<Result>,
		event: E,
		outcome: OnceValueRx<Result>,
	) {
		commands.queue(move |world: &mut World| {
			// read before it is asked, which may be answered at once, and as a
			// page is drawn again for who it is now for
			let was = Self::signed_in(world, view);
			let mut commands = world.commands();
			Self::trigger(&mut commands, view, reply, event);
			commands.queue_async(async move |world: AsyncWorld| -> Result {
				match outcome.wait().await {
					Ok(()) => {
						world
							.with(move |world: &mut World| {
								Self::tell(world, view, was)
							})
							.await;
					}
					Err(err) => {
						world
							.entity(view)
							.insert(UserAccountRefusal::new(&err))
							.await
							.ok();
					}
				}
				OK
			});
			world.flush();
		});
	}

	/// The surface `entity` is shown on, and the name of who it is for.
	fn signed_in(
		world: &mut World,
		entity: Entity,
	) -> (Option<Entity>, Option<SmolStr>) {
		world.with_state::<(SurfaceQuery, AncestorQuery<&UserAccount>), _>(
			|(surfaces, accounts)| {
				(
					surfaces.surface_of(entity),
					accounts.get(entity).ok().and_then(UserAccount::name),
				)
			},
		)
	}

	/// Say who the page of `view` is now for where that `was` another, as
	/// nothing where the focus is says so.
	fn tell(
		world: &mut World,
		view: Entity,
		(surface, was): (Option<Entity>, Option<SmolStr>),
	) {
		let Some(surface) = surface else {
			return;
		};
		// the view may have gone with the page drawn for its last user
		let holder = world.get_entity(view).map_or(surface, |_| view);
		let name = Self::signed_in(world, holder).1;
		if name == was {
			return;
		}
		Toast::tell(&mut world.commands(), surface, Self::told(name));
		world.flush();
	}

	/// What a page says as it is now for `name`, or nobody.
	fn told(name: Option<SmolStr>) -> String {
		match name {
			Some(name) => format!("Signed in as {name}"),
			None => "Signed out".into(),
		}
	}

	/// System: say who signed in once the page they left to is shown again.
	pub(crate) fn tell_returned(
		users: Populated<(Entity, &UserAccount), With<SignInReturned>>,
		views: Query<Entity, With<Self>>,
		accounts: AncestorQuery<Entity, With<UserAccount>>,
		surfaces: SurfaceQuery,
		mut commands: Commands,
	) {
		for (user, account) in users.iter() {
			let Some(surface) = views
				.iter()
				.filter(|view| {
					accounts.get(*view).is_ok_and(|held| held == user)
				})
				.find_map(|view| surfaces.surface_of(view))
			else {
				continue;
			};
			commands.entity(user).remove::<SignInReturned>();
			if let Some(name) = account.name() {
				Toast::tell(&mut commands, surface, Self::told(Some(name)));
			}
		}
	}

	/// Trigger `event`, its `reply` refused where nothing in the runtime
	/// answers, what `view` showed of the last one gone.
	fn trigger<
		T: 'static + Send + Sync,
		E: for<'a> EntityEvent<Trigger<'a>: Default>,
	>(
		commands: &mut Commands,
		view: Entity,
		reply: EventReply<Result<T>>,
		event: E,
	) {
		commands
			.entity(view)
			.remove::<UserAccountRefusal>()
			.trigger(|_| event)
			.queue(move |_: EntityWorldMut| SignIn::refuse_unanswered(&reply));
	}

	/// System: show each part by who the user is, a runtime with no
	/// [`UserAccount`] a visitor's.
	pub(crate) fn show(
		parts: Query<(Entity, &UserAccountPart, Option<&Children>)>,
		accounts: AncestorQuery<&'static UserAccount>,
		refusals: AncestorQuery<&'static UserAccountRefusal>,
		offers: AncestorQuery<&'static UserAccountOffer>,
		changes: AncestorQuery<&'static IdentityChange>,
		pastes: AncestorQuery<&'static SignInPaste>,
		mut nodes: ParamSet<(ElementQueryMut, Query<&mut Value>)>,
	) {
		for (entity, part, children) in parts.iter() {
			let account = accounts.get(entity).cloned().unwrap_or_default();
			let refusal = refusals.get(entity).ok().map(|held| held.0.clone());
			let failure = refusal.or(account.failure.clone());
			let is_visitor = account.did.is_none();
			let key = pastes.get(entity).ok().and_then(|held| held.key.clone());
			let offer = offers.get(entity).ok().filter(|_| is_visitor);
			let link = match (part, offer) {
				(UserAccountPart::OfferTerms, Some(offer)) => {
					offer.0.terms.clone()
				}
				(UserAccountPart::OfferPrivacy, Some(offer)) => {
					offer.0.privacy.clone()
				}
				(UserAccountPart::ConsentUrl, _) => account.consent.clone(),
				_ => None,
			};
			let (shown, text) = match part {
				UserAccountPart::Visitor => {
					(is_visitor && offer.is_none(), None)
				}
				UserAccountPart::User => (account.did.is_some(), None),
				UserAccountPart::Name => (true, account.name()),
				UserAccountPart::Failure => (failure.is_some(), failure),
				UserAccountPart::Offer => (offer.is_some(), None),
				UserAccountPart::OfferProvider => {
					(true, offer.map(|offer| offer.0.provider.clone()))
				}
				UserAccountPart::OfferAsks => {
					(true, offer.map(|offer| offer.asks().into()))
				}
				UserAccountPart::OfferTerms | UserAccountPart::OfferPrivacy => {
					(link.is_some(), None)
				}
				UserAccountPart::Changed => {
					(!is_visitor && changes.contains(entity), None)
				}
				UserAccountPart::ChangedWhen => (
					true,
					changes.get(entity).ok().map(|change| {
						format!(
							"Who you are on the network was changed at {}. If \
							 that was not you, a key of your own undoes it \
							 until {}.",
							change.changed.format_iso8601_mins(),
							change.undone_until.format_iso8601_mins()
						)
						.into()
					}),
				),
				UserAccountPart::Lacks => {
					(account.lacks.is_some(), account.lacks)
				}
				UserAccountPart::Consent => (account.consent.is_some(), None),
				UserAccountPart::ConsentUrl => {
					(link.is_some(), account.consent)
				}
				UserAccountPart::Paste => {
					(account.consent.is_some() && pastes.contains(entity), None)
				}
				UserAccountPart::Keep => (key.is_some(), None),
				UserAccountPart::KeepKey => (
					true,
					key.map(|key| {
						format!(
							"Keep me signed in here for two weeks at most, \
							 whenever I connect with the key {key}"
						)
						.into()
					}),
				),
			};
			if let Ok(mut element) = nodes.p0().get_mut(entity) {
				// one asked for again leaves for another address
				if let Some(link) = link
					&& element
						.attribute("href")
						.is_none_or(|href| *href != Value::from(link.clone()))
				{
					element.set_attribute("href", link);
				}
				match shown {
					true if element.contains_attribute("hidden") => {
						element.remove_attribute("hidden");
					}
					false if !element.contains_attribute("hidden") => {
						element.set_attribute("hidden", "");
					}
					_ => {}
				}
			}
			let text = text.unwrap_or_default();
			for child in children.into_iter().flatten() {
				if matches!(
					part,
					UserAccountPart::Name
						| UserAccountPart::Failure
						| UserAccountPart::Lacks
						| UserAccountPart::OfferProvider
						| UserAccountPart::OfferAsks
						| UserAccountPart::ChangedWhen
						| UserAccountPart::ConsentUrl
						| UserAccountPart::KeepKey
				) && let Ok(mut value) = nodes.p1().get_mut(*child)
				{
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

	/// The control in a world whose sign ins are answered by `answer`,
	/// `None` leaving them to nothing.
	fn world(answer: Option<fn() -> Result>) -> (World, Entity) {
		let mut world =
			(TemplatePlugin, RecordPlugin, BsxDefaultsPlugin, FormPlugin)
				.into_world();
		if let Some(answer) = answer {
			world.add_observer(move |ev: On<SignIn>| {
				ev.account.as_str().xpect_eq("beetlover.example");
				ev.reply.claim().unwrap().signal(answer());
			});
		}
		let root = world
			.spawn_template(rsx! { <main><UserAccountControl/></main> })
			.unwrap()
			.id();
		world.update_local();
		(world, root)
	}

	fn text(world: &mut World, root: Entity) -> String {
		world.update_local();
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				world,
				root,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	fn submit(world: &mut World, account: &str) {
		// the element, since what a visitor reads carries the form's own part
		let form = crate::widgets::test_ext::element_in(world, "form");
		let values = value!({ "account": account });
		world
			.entity_mut(form)
			.trigger(|form| Submit { form, values });
	}

	/// A visitor is shown the form, a signed-in user their name, and a
	/// failure its words.
	#[beet_core::test]
	fn shows_who_the_user_is() {
		let (mut world, root) = world(None);
		text(&mut world, root).xpect_contains("<span hidden");
		world.global_mut().insert(UserAccount {
			did: Some(Did::parse(EmulatorPds::TEST_DID).unwrap()),
			handle: Some("beetlover.example".into()),
			..default()
		});
		text(&mut world, root)
			.xpect_contains("<form hidden")
			.xpect_contains("beetlover.example")
			.xnot()
			.xpect_contains("<span hidden");
		world.global_mut().insert(UserAccount {
			consent: Some("https://pds.example/oauth".into()),
			..default()
		});
		text(&mut world, root)
			.xpect_contains("Approve the sign in in your browser")
			.xpect_contains("https://pds.example/oauth");
		world.global_mut().insert(UserAccount {
			lacks: Some(UserAccount::NO_SPACE.into()),
			..default()
		});
		text(&mut world, root)
			.xpect_contains("stays on this device and reaches no other");
		world.global_mut().insert(UserAccount {
			failure: Some("sign in again".into()),
			..default()
		});
		text(&mut world, root)
			.xpect_contains("sign in again")
			.xpect_contains("<span hidden");
	}

	/// Signing in and out is said where it was asked, and a sign in that left
	/// the page once it is back, never who it was for already.
	#[beet_core::test]
	async fn says_who_it_is_now_for() {
		let (mut world, root) = world(None);
		let surface = world.spawn_empty().id();
		world.entity_mut(root).insert(SurfaceRef(surface));
		let bea = || UserAccount {
			did: Some(Did::parse(EmulatorPds::TEST_DID).unwrap()),
			handle: Some("bea.example".into()),
			..default()
		};
		world.add_observer(move |ev: On<SignIn>, mut commands: Commands| {
			let reply = ev.reply.claim().unwrap();
			commands.queue(move |world: &mut World| {
				world.global_mut().insert(bea());
				reply.signal(OK);
			});
		});
		world.add_observer(|ev: On<SignOut>, mut commands: Commands| {
			let reply = ev.reply.claim().unwrap();
			commands.queue(move |world: &mut World| {
				world.global_mut().insert(UserAccount::default());
				reply.signal(OK);
			});
		});
		// what is said since last asked
		let said = |world: &mut World| {
			let said = world
				.query_once::<&Value>()
				.into_iter()
				.map(ToString::to_string)
				.find(|text| {
					text.starts_with("Signed in as b") || text == "Signed out"
				});
			for toast in world.query_filtered_once::<Entity, With<Toast>>() {
				world.entity_mut(toast).despawn();
			}
			said
		};
		submit(&mut world, "bea.example");
		AsyncRunner::settle_async_tasks(&mut world).await;
		said(&mut world).xpect_eq(Some("Signed in as bea.example".into()));

		let button = world
			.query_once::<(&Value, &ChildOf)>()
			.into_iter()
			.find(|(value, _)| **value == Value::str("Sign out"))
			.unwrap()
			.1
			.parent();
		world.entity_mut(button).trigger(PointerUp::new(button));
		AsyncRunner::settle_async_tasks(&mut world).await;
		said(&mut world).xpect_eq(Some("Signed out".into()));

		// a page opened signed in says nothing, and one returned to does
		world.global_mut().insert(bea());
		world.update_local();
		said(&mut world).xpect_none();
		world.global_mut().insert(SignInReturned);
		world.update_local();
		said(&mut world).xpect_eq(Some("Signed in as bea.example".into()));
		world.update_local();
		said(&mut world).xpect_none();
	}

	/// Someone connected pastes back what their browser shows, asked whether
	/// it is kept only where they connected with a key.
	#[beet_core::test]
	fn takes_a_pasted_answer() {
		let (mut world, root) = world(None);
		let answers: Store<Vec<(SmolStr, bool)>> = default();
		world.add_observer(move |ev: On<AnswerSignIn>| {
			ev.reply.claim().unwrap().signal(OK);
			answers.push((ev.answer.clone(), ev.keep));
		});
		text(&mut world, root)
			.contains("whenever I connect with the key")
			.xpect_false();
		world.global_mut().insert((
			UserAccount {
				consent: Some("https://pds.example/oauth".into()),
				..default()
			},
			SignInPaste {
				key: Some("SHA256:beets".into()),
			},
		));
		// a link a click follows, and kept unless they say otherwise
		text(&mut world, root)
			.xpect_contains("the key SHA256:beets")
			.xpect_contains("href=\"https://pds.example/oauth\"")
			.xpect_contains(" checked");
		let form = world
			.query_once::<(Entity, &UserAccountPart)>()
			.into_iter()
			.find(|(_, part)| **part == UserAccountPart::Paste)
			.unwrap()
			.0;
		world
			.with_state::<ElementQuery, _>(|query| {
				query.get(form).unwrap().attribute("hidden").is_some()
			})
			.xpect_false();
		let values = value!({ "answer": " #state=one ", "keep": true });
		world
			.entity_mut(form)
			.trigger(|form| Submit { form, values });
		world.flush();
		answers.get().xpect_eq(vec![("#state=one".into(), true)]);
	}

	/// A visitor reads who would keep their account and what it asks before
	/// they are sent anywhere, and may stay.
	#[beet_core::test]
	async fn offers_an_account() {
		let mut world =
			(TemplatePlugin, RecordPlugin, BsxDefaultsPlugin, FormPlugin)
				.into_world();
		world.add_observer(|ev: On<OfferAccount>| {
			ev.provider.as_str().xpect_eq("pds.example");
			ev.reply.claim().unwrap().signal(Ok(AccountOffer {
				provider: "pds.example".into(),
				invited: true,
				domains: vec![".pds.example".into()],
				terms: Some("https://pds.example/terms".into()),
				..default()
			}));
		});
		world.add_observer(|ev: On<CreateAccount>| {
			ev.reply
				.claim()
				.unwrap()
				.signal(Err(bevyhow!("left for it")));
		});
		let root = world
			.spawn_template(rsx! {
				<main><UserAccountControl provider="pds.example"/></main>
			})
			.unwrap()
			.id();
		text(&mut world, root)
			.xpect_contains("<section hidden")
			.xpect_contains("Create an account");
		let press = async |world: &mut World, words: &str| {
			let words = Value::from(words);
			let button = world
				.query_once::<(Entity, &Value)>()
				.into_iter()
				.find(|(_, value)| **value == words)
				.unwrap()
				.0;
			let button = world.entity(button).get::<ChildOf>().unwrap().0;
			world.entity_mut(button).trigger(PointerUp::new(button));
			AsyncRunner::settle_async_tasks(world).await;
		};
		press(&mut world, "Create an account").await;
		text(&mut world, root)
			.xpect_contains("<form hidden")
			.xpect_contains("an invitation from whoever runs it")
			.xpect_contains("ends in .pds.example")
			.xpect_contains(r#"href="https://pds.example/terms""#)
			.contains("<section hidden")
			.xpect_false();
		press(&mut world, "Go there to begin").await;
		text(&mut world, root).xpect_contains("left for it");
		press(&mut world, "Not now").await;
		text(&mut world, root).xpect_contains("<section hidden");
	}

	/// A refusal is shown where it was asked, a runtime answering nothing
	/// refusing for itself.
	#[beet_core::test]
	async fn shows_a_refusal() {
		let (mut refused, root) = world(Some(|| bevybail!("no such handle")));
		submit(&mut refused, " beetlover.example ");
		AsyncRunner::settle_async_tasks(&mut refused).await;
		text(&mut refused, root)
			.xpect_contains("no such handle")
			.xnot()
			.xpect_contains(".rs:");

		let (mut unanswered, root) = world(None);
		submit(&mut unanswered, "beetlover.example");
		AsyncRunner::settle_async_tasks(&mut unanswered).await;
		text(&mut unanswered, root).xpect_contains("keeps no account");

		submit(&mut unanswered, " ");
		text(&mut unanswered, root).xpect_contains("type your handle");
	}
}
