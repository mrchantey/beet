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
/// nowhere, shows the address to approve the sign in at until it is
/// ([`UserAccount::consent`]).
///
/// The site serves `<AtprotoSignInRoutes/>` for a sign in to return to. A page
/// is served to everyone alike, so it arrives as a visitor's and shows its
/// user as its runtime boots, which a page holding one does at once. An author
/// wanting other words binds `$entity:UserAccount/UserAccount.did` and calls
/// `target.sign_in(account)` and `target.sign_out()` from a script.
#[template]
pub fn UserAccountControl() -> impl Bundle {
	rsx! {
		<div {(UserAccountView, Classes::new([UserAccountControl::CLASS]))}>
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
			<p {UserAccountPart::Visitor}>{UserAccountControl::PRIVACY}</p>
			<span {(UserAccountPart::User, Attribute::bundle("hidden", ""))}>
				"Signed in as "<strong {UserAccountPart::Name}>""</strong>" "
				<Button
					variant=ButtonVariant::Text
					action=true
					{OnSpawn::observe(UserAccountView::sign_out)}
				>"Sign out"</Button>
			</span>
			<p {(UserAccountPart::Consent, Attribute::bundle("hidden", ""))}>
				"Approve the sign in in your browser, at "
				<span {UserAccountPart::ConsentUrl}>""</span>
			</p>
			<p {(
				UserAccountPart::Failure,
				Attribute::bundle("hidden", ""),
				Attribute::bundle("role", "alert"),
			)}>""</p>
		</div>
	}
}

impl UserAccountControl {
	/// The class the control carries.
	pub const CLASS: ClassName = ClassName::new_static("user-account");
	/// What a user ought to know of where their account keeps things, said
	/// where they sign in: a space is private by permission alone.
	const PRIVACY: &'static str = "What you save to your account is private but not encrypted: the server \
		 hosting your account can read it.";
	/// The name of the field taking the handle.
	const FIELD: &'static str = "account";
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
	/// The user is asked to consent elsewhere, a terminal's.
	Consent,
	/// The address they do so at.
	ConsentUrl,
}

/// On a [`UserAccountView`]: why the last [`SignIn`] or [`SignOut`] it asked
/// for was refused before the page left.
#[derive(Debug, Clone, Component)]
pub(crate) struct UserAccountRefusal(SmolStr);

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

	/// Trigger `event` and show its refusal on `view`, one nothing in the
	/// runtime answers refused here.
	fn ask<E: for<'a> EntityEvent<Trigger<'a>: Default>>(
		commands: &mut Commands,
		view: Entity,
		reply: EventReply<Result>,
		event: E,
		outcome: OnceValueRx<Result>,
	) {
		commands
			.entity(view)
			.remove::<UserAccountRefusal>()
			.trigger(|_| event)
			.queue(move |_: EntityWorldMut| {
				if let Some(reply) = reply.claim() {
					reply.signal(Err(bevyhow!(
						"this runtime signs nobody in: its build has no \
						 `atproto`"
					)));
				}
			})
			.queue_async(async move |view: AsyncEntity| -> Result {
				if let Err(err) = outcome.wait().await {
					view.insert(UserAccountRefusal(err.to_string().into()))
						.await
						.ok();
				}
				OK
			});
	}

	/// System: show each part by who the user is, a runtime with no
	/// [`UserAccount`] a visitor's.
	pub(crate) fn show(
		parts: Query<(Entity, &UserAccountPart, Option<&Children>)>,
		accounts: AncestorQuery<&'static UserAccount>,
		refusals: AncestorQuery<&'static UserAccountRefusal>,
		mut nodes: ParamSet<(ElementQueryMut, Query<&mut Value>)>,
	) {
		for (entity, part, children) in parts.iter() {
			let account = accounts.get(entity).cloned().unwrap_or_default();
			let refusal = refusals.get(entity).ok().map(|held| held.0.clone());
			let failure = refusal.or(account.failure.clone());
			let (shown, text) = match part {
				UserAccountPart::Visitor => (account.did.is_none(), None),
				UserAccountPart::User => (account.did.is_some(), None),
				UserAccountPart::Name => {
					let did = account.did.map(|did| SmolStr::new(did.as_str()));
					(true, account.handle.or(did))
				}
				UserAccountPart::Failure => (failure.is_some(), failure),
				UserAccountPart::Consent => (account.consent.is_some(), None),
				UserAccountPart::ConsentUrl => (true, account.consent),
			};
			if let Ok(mut element) = nodes.p0().get_mut(entity)
				&& element.contains_attribute("hidden") == shown
			{
				match shown {
					true => {
						element.remove_attribute("hidden");
					}
					false => {
						element.set_attribute("hidden", "");
					}
				}
			}
			let text = text.unwrap_or_default();
			for child in children.into_iter().flatten() {
				if matches!(
					part,
					UserAccountPart::Name
						| UserAccountPart::Failure
						| UserAccountPart::ConsentUrl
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
		let form = world
			.query_once::<(Entity, &UserAccountPart)>()
			.into_iter()
			.find(|(_, part)| **part == UserAccountPart::Visitor)
			.unwrap()
			.0;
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
			failure: Some("sign in again".into()),
			..default()
		});
		text(&mut world, root)
			.xpect_contains("sign in again")
			.xpect_contains("<span hidden");
	}

	/// A refusal is shown where it was asked, a runtime answering nothing
	/// refusing for itself.
	#[beet_core::test]
	async fn shows_a_refusal() {
		let (mut refused, root) = world(Some(|| bevybail!("no such handle")));
		submit(&mut refused, " beetlover.example ");
		AsyncRunner::settle_async_tasks(&mut refused).await;
		text(&mut refused, root).xpect_contains("no such handle");

		let (mut unanswered, root) = world(None);
		submit(&mut unanswered, "beetlover.example");
		AsyncRunner::settle_async_tasks(&mut unanswered).await;
		text(&mut unanswered, root).xpect_contains("signs nobody in");

		submit(&mut unanswered, " ");
		text(&mut unanswered, root).xpect_contains("type your handle");
	}
}
