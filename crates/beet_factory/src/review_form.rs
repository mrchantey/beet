//! A review answered on its page: [`ReviewForm`] draws the open review's
//! decisions as forms, each option a button, and [`AnswerReview`] is the
//! route they post to, writing the reply an agent reads ([`OpenReview`]). A
//! session's window draws the same forms ([`SessionDecisions`]), answered
//! where it is pressed.
//!
//! ```mermaid
//! flowchart TD
//!     page["a review's page, ReviewForm"] -->|POST| route["AnswerReview, the operator only"]
//!     window["a session's window, SessionDecisions"] -->|Submit| answer
//!     tab["a session's window in a browser, SessionDecisions"] -->|POST| route
//!     route --> answer["Answer::write"]
//!     answer --> check{"a started plan, its open review, an option it offers"}
//!     check -->|no| refused["404, 409 or 400"]
//!     check -->|an option| draft["N-draft.md, the line N. b) note"]
//!     check -->|approve or submit| reply["N-reply.md, synced"]
//! ```
use crate::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;
use beet_thread::prelude::*;
use beet_ui::prelude::*;
use std::path::Path;
use std::path::PathBuf;

/// The decisions of the review whose page this is, where it is its plan's
/// open review, drawn as forms posting to the url space's [`AnswerReview`]:
/// each option a button with a note beside it, and the approval a button of
/// its own. A decision shows its size, and `?size=mechanical` or
/// `?size=design` shows those alone, a decision of no size under either.
/// Renders nothing on any other page, so a layout places it on every page,
/// and nothing where no route answers, so a page served with no
/// [`AnswerReview`] stays read only.
///
/// ```bsx
/// <ReviewForm/>
/// ```
///
/// Read as the page builds, so an answer given in an editor shows on the
/// next refresh. Builds inside a route render, reading [`RequestContext`]
/// for the page it is placed on.
#[template(system)]
pub fn ReviewForm(
	stack: Res<RequestContextStack>,
	routes: RouteQuery,
	answers: Query<&AnswerReview>,
	sessions: Query<&RunnerSessions>,
) -> Result<impl Bundle> {
	let cx = stack.current()?;
	let Some(page) = ReviewPage::parse(&cx.current_path().to_string()) else {
		return rsx! {}.xok();
	};
	let Some(action) = AnswerReview::url(&routes, &answers, cx.router())?
	else {
		return rsx! {}.xok();
	};
	let factory = AnswerReview::factory(&sessions)?;
	let Some(review) = page.open_review(&factory)? else {
		return rsx! {}.xok();
	};
	let size = cx
		.parts()
		.params()
		.get("size")
		.and_then(DecisionSize::parse);
	let answering = Answering::Post {
		action,
		runner: None,
	};
	ReviewFormView::new(&page.plan, review, answering)
		.with_size(size)
		.view()
		.xok()
}

/// The route a [`ReviewForm`] posts to, writing the reply of a started
/// plan's open review ([`Answer`]), then answering `303` to the page it was
/// pressed on, the review's or a session's window. Takes a `POST` alone.
///
/// ```bsx
/// <Route path="answer" {AnswerReview}/>
/// ```
///
/// What a page may write is checked here, never trusted to the page: a
/// request that is not the operator's, or that another site's page sent, is
/// refused ([`OperatorOnly`]), and the rest as [`Answer::write`] checks it.
/// A browser answers once signed in through an [`OperatorLogin`] above.
///
/// The factory is the folder of this runtime's [`RunnerSessions`], else the
/// process's own.
#[action]
#[derive(Default, Component, Reflect)]
#[reflect(Component, Default)]
#[require(HttpMethod = HttpMethod::Post, OperatorOnly)]
pub async fn AnswerReview(
	/// The started plan, its folder's name.
	#[param]
	plan: SmolStr,
	/// The review, its folder's name, ie `2-the-form`.
	#[param]
	review: SmolStr,
	/// The decision answered, its number.
	#[param]
	decision: Option<u32>,
	/// The option chosen, its letter.
	#[param]
	option: Option<SmolStr>,
	/// A note following the answer, or the reply's own.
	#[param]
	note: Option<String>,
	/// Approve, writing `merge` under the reply's approval, and submit it.
	#[param]
	approve: bool,
	/// Submit the reply without approving, a `note` its own section.
	#[param]
	submit_reply: bool,
	/// The runner whose session's window it is pressed in, answered there.
	#[param]
	runner: Option<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let answer = Answer {
		plan,
		review,
		decision,
		option,
		note,
		approve,
		submit_reply,
	};
	cx.world()
		.with(move |world: &mut World| -> Result<Response> {
			let factory =
				world.with_state::<Query<&RunnerSessions>, _>(|sessions| {
					AnswerReview::factory(&sessions)
				})?;
			let page = answer.write(world, &factory)?;
			match runner {
				Some(runner) if is_folder_name(&runner) => {
					ListedSession::window_url(&runner, &page.plan)
				}
				_ => page.url(),
			}
			.xmap(Response::see_other)
			.xok()
		})
		.await
}

impl AnswerReview {
	/// The site-rooted url of the route declaring this among those of
	/// `router`, `None` where none does.
	pub(crate) fn url(
		routes: &RouteQuery,
		answers: &Query<&Self>,
		router: Entity,
	) -> Result<Option<String>> {
		let (_, tree) = routes.resolve_tree(router)?;
		tree.flatten_nodes()
			.into_iter()
			.find(|node| answers.contains(node.entity))
			.map(|node| {
				format!("/{}", node.path.to_string().trim_start_matches('/'))
			})
			.xok()
	}

	/// The factory a runtime answers in: its [`RunnerSessions`]' folder, else
	/// the process's own.
	fn factory(sessions: &Query<&RunnerSessions>) -> Result<PathBuf> {
		match sessions.iter().next() {
			Some(sessions) => sessions.factory(),
			None => std::env::current_dir()?.xok(),
		}
	}
}

/// What one press of a review's form asks, posted to [`AnswerReview`] or
/// submitted in a session's window: an option's line where it names a
/// `decision` and its `option`, then the approval and submission where it
/// names `approve`, the submission alone where it names `submit_reply`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Answer {
	plan: SmolStr,
	review: SmolStr,
	decision: Option<u32>,
	option: Option<SmolStr>,
	note: Option<String>,
	approve: bool,
	submit_reply: bool,
}

impl Answer {
	/// The answer a live form's [`Submit`] values hold, named as the form's
	/// fields are.
	///
	/// ## Errors
	///
	/// Errors where it names no plan or review, or a decision that is no
	/// number.
	pub(crate) fn from_values(values: &Value) -> Result<Self> {
		let text = |key: &str| -> Option<String> {
			values
				.get(key)
				.and_then(|value| value.as_str().ok())
				.map(str::to_string)
		};
		let named = |key: &str| -> Result<SmolStr> {
			text(key)
				.map(SmolStr::from)
				.ok_or_else(|| bevyhow!("a review's form names its `{key}`"))
		};
		Self {
			plan: named("plan")?,
			review: named("review")?,
			decision: text("decision")
				.map(|number| number.parse::<u32>())
				.transpose()?,
			option: text("option").map(SmolStr::from),
			note: text("note"),
			approve: text("approve").is_some(),
			submit_reply: text("submit_reply").is_some(),
		}
		.xok()
	}

	/// Check the answer against `factory` and write what it asks, answering
	/// the review's page.
	///
	/// `plan` must name a started plan's folder and `review` its open review,
	/// the one whose newest turn is the agent's, and an option one its
	/// summary offers. Every path is derived from the review, so no other
	/// file of the factory is written. Each read and write of the draft is in
	/// this one access of the world, so answers given at once each land.
	///
	/// ## Errors
	///
	/// Errors with a `404` [`HttpError`] where `plan` names no started plan,
	/// a `409` where `review` is not its open review, and a `400` for an
	/// option it does not offer.
	pub(crate) fn write(
		self,
		world: &mut World,
		factory: &Path,
	) -> Result<ReviewPage> {
		let page = ReviewPage {
			plan: self.plan.clone(),
			review: self.review.clone(),
		};
		let review = page.open_review(factory)?.ok_or_else(|| {
			HttpError::new(
				StatusCode::CONFLICT,
				format!(
					"{} is not the open review of {}, its newest turn being a reply or another review's",
					self.review, self.plan
				),
			)
		})?;
		let note = self
			.note
			.as_deref()
			.map(str::trim)
			.filter(|note| !note.is_empty());
		match (self.decision, self.option.as_deref()) {
			(Some(number), Some(letter)) => {
				let letter = OptionLetter::parse(letter)?;
				review
					.answer(number, letter, note)
					.map_err(|err| HttpError::bad_request(err.to_string()))?;
			}
			(None, None) => {}
			_ => {
				return Err(HttpError::bad_request(
					"an answer names both its `decision` and its `option`",
				)
				.into());
			}
		}
		if self.approve {
			let approval = match note {
				Some(note) => format!("merge\n\n{note}"),
				None => "merge".to_string(),
			};
			review.write_section(OpenReview::APPROVAL, &approval)?;
		} else if self.submit_reply {
			match (self.decision, note) {
				// apart from the approval, which it withholds
				(None, Some(note)) => {
					review.write_section(OpenReview::NOTE, note)?;
				}
				_ if Decision::is_blank(&review.read_draft()?) => {
					return Err(HttpError::bad_request(
						"nothing is answered and no note is written, so there is no reply to submit",
					)
					.into());
				}
				_ => {}
			}
		}
		if self.approve || self.submit_reply {
			let reply = review.submit()?;
			crate::runner_session::sync_factory(
				world,
				factory.to_path_buf(),
				format!("operator reply {} {}", self.plan, self.review),
				reply,
			);
		}
		page.xok()
	}
}

/// An option's letter as a form sends it, ie `b`.
struct OptionLetter;

impl OptionLetter {
	fn parse(text: &str) -> Result<char> {
		let mut chars = text.chars();
		match (chars.next(), chars.next()) {
			(Some(letter), None) if letter.is_ascii_lowercase() => Ok(letter),
			_ => Err(HttpError::bad_request(format!(
				"`{text}` is no option's letter"
			))
			.into()),
		}
	}
}

/// A review's page, `plans/started/<plan>/reviews/<review>`, its plan and
/// review named by the path alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReviewPage {
	plan: SmolStr,
	review: SmolStr,
}

impl ReviewPage {
	/// The review a page's site-rooted `path` is, `None` for any other page,
	/// a plan served from beneath another folder among them, since a form
	/// answers the factory's own.
	fn parse(path: &str) -> Option<Self> {
		let segments = path.trim_matches('/').split('/').collect::<Vec<_>>();
		let (plan, review) = ReviewTurn::review_of(&segments)?;
		(segments.len() == 5).then(|| Self {
			plan: plan.into(),
			review: review.into(),
		})
	}

	/// The page's site-rooted url.
	fn url(&self) -> String {
		format!("/plans/started/{}/reviews/{}", self.plan, self.review)
	}

	/// The plan's open review under `factory` where it is this page's, `None`
	/// where the plan has none or it is another review.
	///
	/// ## Errors
	///
	/// Errors with a `404` [`HttpError`] where `plan` names no started plan's
	/// folder, ie a path of its own, and where a turn does not read.
	fn open_review(&self, factory: &Path) -> Result<Option<OpenReview>> {
		if !is_folder_name(&self.plan)
			|| !factory
				.join("plans/started")
				.join(self.plan.as_str())
				.is_dir()
		{
			return Err(HttpError::new(
				StatusCode::NOT_FOUND,
				format!("`{}` names no started plan", self.plan),
			)
			.into());
		}
		OpenReview::find(factory, &self.plan)?
			.filter(|review| review.name() == self.review.as_str())
			.xok()
	}
}

/// Whether `name` is one folder's, so a path holding it leads nowhere else.
fn is_folder_name(name: &str) -> bool {
	!name.starts_with('.')
		&& !name.is_empty()
		&& name.chars().all(|char| {
			char.is_ascii_alphanumeric() || matches!(char, '-' | '_' | '.')
		})
}

/// How a [`ReviewFormView`]'s buttons answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answering {
	/// Its forms post, a page's.
	Post {
		/// The url of the [`AnswerReview`] they post to.
		action: String,
		/// The runner whose session's window they are in, `None` on the
		/// review's own page.
		runner: Option<SmolStr>,
	},
	/// Its forms submit where they are drawn, a surface's.
	Live,
	/// It has nothing to press, a page with no route to post to.
	ReadOnly,
}

/// A review's decisions and approval as [`ReviewForm`] and
/// [`SessionDecisions`] draw them.
pub(crate) struct ReviewFormView {
	page: ReviewPage,
	review: OpenReview,
	answering: Answering,
	/// The size shown alone, every decision where `None`.
	size: Option<DecisionSize>,
}

impl ReviewFormView {
	/// The view of `review`, the open review of `plan`.
	pub(crate) fn new(
		plan: &str,
		review: OpenReview,
		answering: Answering,
	) -> Self {
		Self {
			page: ReviewPage {
				plan: plan.into(),
				review: review.name().into(),
			},
			review,
			answering,
			size: None,
		}
	}

	/// Show the decisions of `size` alone.
	fn with_size(mut self, size: Option<DecisionSize>) -> Self {
		self.size = size;
		self
	}

	pub(crate) fn view(&self) -> impl Bundle + use<> {
		let decisions = self
			.review
			.decisions
			.iter()
			.filter(|decision| {
				self.size.is_none_or(|size| {
					decision.size.is_none_or(|held| held == size)
				})
			})
			.map(|decision| self.decision(decision))
			.collect::<Vec<_>>();
		// a window has no url to filter by
		let filter =
			matches!(self.answering, Answering::Post { runner: None, .. })
				.then(|| self.filter());
		let approval =
			(self.answering != Answering::ReadOnly).then(|| self.approval());
		let title = format!("{} asks", self.review.name());
		rsx! {
			<section {Classes::new([REVIEW_FORM])}>
				<strong>{title}</strong>
				{filter}
				{decisions}
				{approval}
			</section>
		}
	}

	/// The links showing every decision or those of one size.
	fn filter(&self) -> impl Bundle + use<> {
		let url = self.page.url();
		let links = [
			None,
			Some(DecisionSize::Mechanical),
			Some(DecisionSize::Design),
		]
		.into_iter()
		.map(|size| {
			let (href, label) = match size {
				Some(size) => {
					(format!("{url}?size={}", size.as_str()), size.as_str())
				}
				None => (url.clone(), "all"),
			};
			match size == self.size {
				true => rsx! { <strong>{label}</strong>" " },
				false => rsx! { <a href=href>{label}</a>" " },
			}
		})
		.collect::<Vec<_>>();
		rsx! { <nav>"Show "{links}</nav> }
	}

	/// A `<form>` of the review, `fields` inside it after the hidden ones
	/// naming the review.
	fn form(&self, fields: impl Bundle) -> OnSpawn {
		let plan = self.page.plan.to_string();
		let review = self.page.review.to_string();
		let named = rsx! {
			<input type="hidden" name="plan" value=plan/>
			<input type="hidden" name="review" value=review/>
		};
		let fields = OnSpawn::insert(fields);
		match &self.answering {
			Answering::Post { action, runner } => {
				let action = action.clone();
				let runner = runner.as_ref().map(|runner| {
					let runner = runner.to_string();
					rsx! { <input type="hidden" name="runner" value=runner/> }
				});
				OnSpawn::insert(rsx! {
					<form method="post" action=action>{named}{runner}<div {fields}/></form>
				})
			}
			_ => OnSpawn::insert(rsx! { <form>{named}<div {fields}/></form> }),
		}
	}

	/// One decision: its question and size, each option a button marked
	/// where it is the answer, and the note sent with a press.
	fn decision(&self, decision: &Decision) -> impl Bundle + use<> {
		let answer = decision.answer_with_note(&self.review.reply);
		let answerable = self.answering != Answering::ReadOnly;
		let options = decision
			.options
			.iter()
			.map(|option| {
				let chosen =
					answer.is_some_and(|(letter, _)| letter == option.letter);
				let mark = match chosen {
					true => format!("● {})", option.letter),
					false => format!("○ {})", option.letter),
				};
				let mark = match answerable {
					true => {
						let letter = option.letter.to_string();
						let pressed = chosen.to_string();
						OnSpawn::insert(rsx! {
							<button type="submit" name="option" value=letter aria-pressed=pressed>{mark}</button>
						})
					}
					false => OnSpawn::insert(rsx! { <span>{mark}</span> }),
				};
				let text = option.text.clone();
				rsx! {
					<div {Classes::new([DECISION_OPTION])}>
						<div {mark}/>
						<div {Prose::new(text)}/>
					</div>
				}
			})
			.collect::<Vec<_>>();
		let question = format!("{}. {}", decision.number, decision.question);
		let size = match decision.size {
			Some(size) => format!("Size: {}", size.as_str()),
			None => "Size: not given".to_string(),
		};
		let body = rsx! {
			<div {Prose::new(question)}/>
			<p>{size}</p>
			{options}
		};
		if !answerable {
			return OnSpawn::insert(rsx! { <div>{body}</div> });
		}
		let number = decision.number.to_string();
		let note = answer.map(|(_, note)| note.to_string()).unwrap_or_default();
		OnSpawn::insert(self.form(rsx! {
			<input type="hidden" name="decision" value=number/>
			{body}
			<label>"Note "<textarea name="note">{note}</textarea></label>
		}))
	}

	/// The approval: a note and the buttons approving and submitting the
	/// reply, or submitting it alone.
	fn approval(&self) -> impl Bundle + use<> {
		self.form(rsx! {
			<label>"Note "<textarea name="note"/></label>
			<button type="submit" name="approve" value="true">"Approve and submit"</button>
			<button type="submit" name="submit_reply" value="true">"Submit without approving"</button>
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;
	use std::path::Path;
	use std::path::PathBuf;

	/// A summary asking two decisions, one of each size.
	const SUMMARY: &str = r#"# Summary 1

## Decisions

1. **Which store?** Size: mechanical.
	- a) **Taken**: rows.
	- b) A file.
2. **Which word?** Size: design.
	- a) runner
	- b) session
"#;

	/// The page of the review [`SUMMARY`] opens.
	const PAGE: &str = "/plans/started/chat/reviews/1-words";

	/// A factory on disk holding the plan `chat`, its review awaiting a
	/// reply, served as the factory's entry serves it with [`AnswerReview`]
	/// beside its pages, kept until the folder drops.
	fn factory() -> (TempDir, PathBuf) {
		let temp = TempDir::new().unwrap();
		let factory = Path::new(temp.path().as_ref() as &str).to_path_buf();
		for (path, text) in [
			(
				"main.bsx",
				r#"<Router {Layout(Document("templates/Layout.bsx"))}>
	<RoutesFolder src="." filter=GlobFilter{exclude:["templates/**"]} gathered="**/reviews/*"/>
	<Route path="answer" {AnswerReview}/>
</Router>"#,
			),
			(
				"templates/Layout.bsx",
				"<html><body><main><slot/><ReviewForm/></main></body></html>",
			),
			(".gitignore", "*-draft.md\n"),
			(
				"plans/started/chat/index.md",
				"+++\n[Goal]\nphase = \"1\"\n+++\n\n# Chat\n",
			),
			("plans/started/chat/reviews/1-words/1-summary.md", SUMMARY),
		] {
			fs_ext::write(factory.join(path), text).unwrap();
		}
		(temp, factory)
	}

	/// The factory `factory` served, its sessions' folder its own.
	async fn serve(factory: &Path) -> (World, Entity) {
		let (store, file) = BlobStore::from_file_uri(
			&factory.join("main.bsx").to_string_lossy(),
		)
		.unwrap();
		let mut world = (AsyncPlugin, RouterPlugin, FactoryPlugin).into_world();
		world.spawn(RunnerSessions {
			factory: factory.to_string_lossy().as_ref().into(),
			..default()
		});
		let root = entry_build::load_entry_owned(
			&mut world,
			ResolvedEntry::source(store, FwdPath::new(file.as_str()).unwrap()),
		)
		.await
		.unwrap();
		(world, root)
	}

	async fn get(world: &mut World, root: Entity, path: &str) -> String {
		world
			.entity_mut(root)
			.exchange(Request::get(path).with_accept(MediaType::Html))
			.await
			.unwrap_str()
			.await
	}

	/// The form `body` posted from the page, as the operator's browser posts
	/// it.
	async fn post(world: &mut World, root: Entity, body: &str) -> Response {
		world
			.entity_mut(root)
			.exchange(Operator::stamp(
				Request::post("/answer")
					.with_header_raw("sec-fetch-site", "same-origin")
					.with_content_type(MediaType::FormUrlEncoded)
					.with_body(body.to_string()),
			))
			.await
	}

	fn location(response: &Response) -> Option<String> {
		response
			.headers()
			.get::<header::Location>()
			.and_then(Result::ok)
			.map(|location| location.to_string())
	}

	/// The review's draft and reply as they are.
	fn turns(factory: &Path) -> (Option<String>, Option<String>) {
		let review = factory.join("plans/started/chat/reviews/1-words");
		(
			fs_ext::read_to_string(review.join("2-draft.md")).ok(),
			fs_ext::read_to_string(review.join("2-reply.md")).ok(),
		)
	}

	/// REGRESSION: a plan beneath another folder was read as the factory's own
	/// of that name, which its form would have answered.
	#[beet_core::test]
	fn a_page_is_the_factorys_own_review() {
		let url = "/plans/started/chat/reviews/1-words";
		ReviewPage::parse(url).unwrap().url().xpect_eq(url);
		for path in [
			"/beet/plans/started/chat/reviews/1-words",
			"/plans/approved/chat/reviews/1-words",
			"/plans/started/chat/reviews",
		] {
			ReviewPage::parse(path).xpect_none();
		}
	}

	/// A decision answered by a click writes the reply's line, which the
	/// review then reads back as the agent does, and the approval submits it.
	#[beet_core::test]
	async fn a_decision_is_answered_on_its_page() {
		let (_temp, factory) = factory();
		let (mut world, root) = serve(&factory).await;
		get(&mut world, root, PAGE)
			.await
			.xpect_contains(r#"<form method="post" action="/answer""#)
			.xpect_contains(r#"name="option" value="b""#)
			.xpect_contains("Size: mechanical")
			.xpect_contains("Size: design")
			.xpect_contains("Approve and submit")
			.xpect_contains("Submit without approving");
		// the filter shows a size alone, the summary above it whole
		let filtered =
			get(&mut world, root, &format!("{PAGE}?size=design")).await;
		let (summary, form) =
			filtered.split_once(r#"class="review-form""#).unwrap();
		summary.xpect_contains("Which store?");
		form.xpect_contains("Which word?")
			.xnot()
			.xpect_contains("Which store?");
		// any other page holds no form
		get(&mut world, root, "/plans/started/chat")
			.await
			.xnot()
			.xpect_contains("Approve and submit");

		let response = post(
			&mut world,
			root,
			"plan=chat&review=1-words&decision=1&option=b&note=and+keep+it",
		)
		.await;
		response.status().xpect_eq(StatusCode::SEE_OTHER);
		location(&response).xpect_eq(Some(PAGE.to_string()));
		turns(&factory)
			.0
			.unwrap()
			.xpect_contains("1. b) and keep it");
		// read back as the agent reads a reply
		let review = OpenReview::find(&factory, "chat").unwrap().unwrap();
		review.decisions[0]
			.answer(&review.reply)
			.xpect_eq(Some('b'));
		get(&mut world, root, PAGE)
			.await
			.xpect_contains("● b)")
			.xpect_contains("and keep it")
			.xpect_contains("Submit without approving");

		post(
			&mut world,
			root,
			"plan=chat&review=1-words&note=well+done&approve=true",
		)
		.await
		.status()
		.xpect_eq(StatusCode::SEE_OTHER);
		let (draft, reply) = turns(&factory);
		draft.xpect_none();
		let reply = reply.unwrap();
		reply
			.as_str()
			.xpect_contains("1. b) and keep it")
			.xpect_contains("## Approval\n\nmerge\n\nwell done");
		Decision::parse_all(SUMMARY)[0]
			.answer(&reply)
			.xpect_eq(Some('b'));
		// answered, the page has nothing left to press and no review stays open,
		// the served inbox following as its `--watch` reads the new reply
		get(&mut world, root, PAGE)
			.await
			.xnot()
			.xpect_contains("Approve and submit");
		OpenReview::find(&factory, "chat").unwrap().xpect_none();
	}

	/// REGRESSION: a note submitted without approving was dropped from the
	/// reply. It is kept whole, the approval left unwritten, with no decision
	/// answered either, and a reply saying nothing is refused.
	#[beet_core::test]
	async fn a_note_is_kept_without_approval() {
		let (_temp, factory) = factory();
		let (mut world, root) = serve(&factory).await;
		// nothing said is no reply, nor is a draft left blank
		for template in [
			None,
			Some("# Reply\n\n## Decisions\n\n1.\n2. \n\n## Approval\n"),
		] {
			if let Some(template) = template {
				fs_ext::write(
					factory
						.join("plans/started/chat/reviews/1-words/2-draft.md"),
					template,
				)
				.unwrap();
			}
			post(
				&mut world,
				root,
				"plan=chat&review=1-words&note=+&submit_reply=true",
			)
			.await
			.status()
			.xpect_eq(StatusCode::BAD_REQUEST);
		}
		post(
			&mut world,
			root,
			"plan=chat&review=1-words&note=not+yet,%0Athe+word+is+wrong&submit_reply=true",
		)
		.await
		.status()
		.xpect_eq(StatusCode::SEE_OTHER);
		let (draft, reply) = turns(&factory);
		draft.xpect_none();
		reply
			.unwrap()
			.as_str()
			.xpect_contains("## Note\n\nnot yet,\nthe word is wrong\n")
			.xnot()
			.xpect_contains("merge");
	}

	/// The page writes the reply of the open review alone: another plan, a
	/// path, another review, an option the summary does not offer, another
	/// site's page, a browser not signed in and a review already answered are each refused, and no
	/// file is written.
	#[beet_core::test]
	async fn a_write_to_any_other_path_is_refused() {
		let (_temp, factory) = factory();
		fs_ext::write(
			factory.join("plans/started/tools/reviews/1-verbs/1-summary.md"),
			SUMMARY,
		)
		.unwrap();
		fs_ext::write(
			factory.join("plans/started/tools/reviews/1-verbs/2-reply.md"),
			"answered",
		)
		.unwrap();
		let (mut world, root) = serve(&factory).await;
		for (body, status) in [
			(
				"plan=..%2F..&review=1-words&submit_reply=true",
				StatusCode::NOT_FOUND,
			),
			(
				"plan=..&review=1-words&submit_reply=true",
				StatusCode::NOT_FOUND,
			),
			(
				"plan=approved&review=1-words&submit_reply=true",
				StatusCode::NOT_FOUND,
			),
			(
				"plan=chat&review=..%2F..%2Findex&submit_reply=true",
				StatusCode::CONFLICT,
			),
			(
				"plan=chat&review=2-other&submit_reply=true",
				StatusCode::CONFLICT,
			),
			(
				"plan=tools&review=1-verbs&decision=1&option=a",
				StatusCode::CONFLICT,
			),
			(
				"plan=chat&review=1-words&decision=1&option=z",
				StatusCode::BAD_REQUEST,
			),
			(
				"plan=chat&review=1-words&decision=9&option=a",
				StatusCode::BAD_REQUEST,
			),
			(
				"plan=chat&review=1-words&decision=1",
				StatusCode::BAD_REQUEST,
			),
			(
				"plan=chat&review=1-words&decision=1&option=ab",
				StatusCode::BAD_REQUEST,
			),
		] {
			post(&mut world, root, body).await.status().xpect_eq(status);
		}
		let answer = |site: &str| {
			Request::post("/answer")
				.with_header_raw("sec-fetch-site", site)
				.with_content_type(MediaType::FormUrlEncoded)
				.with_body("plan=chat&review=1-words&decision=1&option=a")
		};
		// another site's page, sent by the operator's own browser
		world
			.entity_mut(root)
			.exchange(Operator::stamp(answer("cross-site")))
			.await
			.status()
			.xpect_eq(StatusCode::FORBIDDEN);
		// a browser that never signed in
		world
			.entity_mut(root)
			.exchange(answer("same-origin"))
			.await
			.status()
			.xpect_eq(StatusCode::UNAUTHORIZED);
		// a link, which writes nothing
		world
			.entity_mut(root)
			.exchange(Request::get(
				"/answer?plan=chat&review=1-words&decision=1&option=a",
			))
			.await
			.status()
			.xpect_eq(StatusCode::METHOD_NOT_ALLOWED);
		turns(&factory).xpect_eq((None, None));
	}

	/// The same review answered from a second machine's page: its server
	/// writes the reply into its own copy of the factory and syncs it, and the
	/// first machine, holding the session, reads the reply it receives.
	#[beet_core::test]
	async fn a_review_is_answered_from_another_machine() {
		let (_session_temp, session) = factory();
		let (_phone_temp, phone) = factory();
		// the sync, a script copying what it is given into the first machine's
		// copy, as `factory-sync.sh` carries a commit
		fs_ext::write(
			phone.join(".agents/scripts/factory-sync.sh"),
			format!(
				"#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done; shift\nfor path; do cp \"$path\" \"{}/${{path#{}/}}\"; done\n",
				session.display(),
				phone.display(),
			),
		)
		.unwrap();
		ChildProcess::new("chmod")
			.with_args([
				"+x",
				&phone
					.join(".agents/scripts/factory-sync.sh")
					.to_string_lossy(),
			])
			.run()
			.unwrap();
		let (mut world, root) = serve(&phone).await;
		post(
			&mut world,
			root,
			"plan=chat&review=1-words&decision=2&option=a&approve=true",
		)
		.await
		.status()
		.xpect_eq(StatusCode::SEE_OTHER);
		// the sync runs in a task of the phone's server
		AsyncRunner::settle_async_tasks(&mut world).await;
		let reply =
			session.join("plans/started/chat/reviews/1-words/2-reply.md");
		let text = fs_ext::read_to_string(&reply).unwrap();
		text.as_str()
			.xpect_contains("2. a)")
			.xpect_contains("merge");
		// the session's machine has no review left awaiting a reply
		OpenReview::find(&session, "chat").unwrap().xpect_none();
		Decision::parse_all(SUMMARY)[1]
			.answer(&text)
			.xpect_eq(Some('a'));
	}
}
