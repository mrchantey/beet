//! [`ReviewFeed`]: the [`Night`]'s result, what awaits the operator across every goal and machine,
//! then what merged without him, and [`SeenFeed`], which says he has read it.
//!
//! ```mermaid
//! flowchart TD
//!     goals["Goals, off the package record"] --> feed["ReviewFeed"]
//!     summaries["each open review's summary"] -->|Decision| feed
//!     records["each merged phase's record"] -->|Call| feed
//!     patch["its review's changes.patch"] -->|Patch::anchor| feed
//!     seen["feeds/seen.md, FeedSeen"] -->|since| feed
//!     feed -->|POST| route["SeenFeed"] --> seen
//! ```
use crate::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;
use beet_scene::prelude::*;
use beet_thread::prelude::*;
use beet_ui::prelude::*;

/// Every decision and chore awaiting the operator, whichever machine its
/// goal runs on, then each phase merged since he last looked with the calls
/// its agent settled, each linking to its hunk on the review's page.
///
/// ```bsx
/// <ReviewFeed/>
/// ```
///
/// Its page's params filter it: `?size=mechanical`, `?goal=factory-chat`,
/// `?machine=rainbow-cat` and `?since=2026-12-25`, any date a
/// [`PrecisionDate`] reads. With no `since` it is new from [`FeedSeen`],
/// else the last day.
///
/// A decision is listed while its review's last turn is the agent's: a
/// goal's newest review that puts one, and any whose phase merged since. A
/// reply answers every review before it. The contentious come first, a design decision before a mechanical one, and a call the
/// goal [marks](Goal::marked) before one that turned an alternative down.
///
/// Read as the page builds, so a refresh is enough.
#[template(system)]
pub fn ReviewFeed(
	stack: Res<RequestContextStack>,
	linked: LinkedPackageQuery,
	pages: DocumentPages,
	routes: RouteQuery,
	seen_routes: Query<&SeenFeed>,
	registry: Res<AppTypeRegistry>,
) -> Result<impl Bundle> {
	let cx = stack.current()?;
	let linked = linked.get(cx.route())?;
	let registry = registry.read();
	let goals = Goals::read(linked.package().files().scenes(), &registry);
	// what such a plan awaits is unknown, so it is said rather than left out
	let unread = goals
		.iter()
		.filter_map(|(plan, _)| {
			let err = goals.unread(plan)?;
			let line = format!("{}, goal not read: {err}", plan.name());
			Some(rsx! { <p>{line}</p> })
		})
		.collect::<Vec<_>>();
	let params = cx.parts().params();
	let since = match params.get("since") {
		Some(since) => PrecisionDate::parse(since)?.timestamp()?,
		None => FeedSeen::read(linked.package().files().scenes(), &registry)?
			.unwrap_or_else(|| {
				Timestamp::from_millis(
					Timestamp::now().millis() - Date::MILLIS_PER_DAY,
				)
			}),
	};
	let filter = FeedFilter {
		size: params.get("size").and_then(DecisionSize::parse),
		goal: params.get("goal").map(Into::into),
		machine: params.get("machine").map(Into::into),
		since,
	};
	let (_, tree) = routes.resolve_tree(cx.router())?;
	let served = pages.pages(cx.router());
	let sources = FeedSource::all(
		&goals,
		linked.package().files().scenes().map(|(path, _)| path),
		&filter,
	)?
	.into_iter()
	.map(|mut source| {
		source.url = served.get(&source.document).map(DocumentPage::url);
		for review in &mut source.reviews {
			// the review's one page of turns, else the turn's own
			review.url = tree
				.find(&review.folder.segments())
				.map(|_| review.folder.with_leading_slash())
				.or_else(|| served.get(&review.turn).map(DocumentPage::url));
		}
		source
	})
	.collect::<Vec<_>>();
	let seen = tree
		.flatten_nodes()
		.into_iter()
		.find(|node| seen_routes.contains(node.entity))
		.map(|node| {
			let action =
				format!("/{}", node.path.to_string().trim_start_matches('/'));
			let page = format!(
				"/{}",
				cx.current_path().to_string().trim_start_matches('/')
			);
			// the time the page was read, so what merges while it is open is
			// new when he next looks
			let time = Timestamp::now().format_iso8601();
			rsx! {
				<form method="post" action=action>
					<input type="hidden" name="time" value=time/>
					<input type="hidden" name="page" value=page/>
					<button type="submit">"Seen"</button>
				</form>
			}
		});
	let links = filter.links(&goals);
	let night = Night::latest(linked.package().files().scenes(), &registry)
		.map(|(document, night)| {
			let url = served.get(&document).map(DocumentPage::url);
			Night::view(&document, night, url)
		});
	let store = linked.store().clone();
	let feed = OnSpawn::new(move |entity: &mut EntityWorldMut| -> Result {
		TemplatePending::park_task(
			entity,
			PendingKind::Structural,
			"<ReviewFeed/>",
			async move |entity, guard| {
				let feed = Feed::load(&store, sources, &filter).await;
				let id = entity.id();
				entity
					.world()
					.with(move |world: &mut World| {
						// the page may be released before the reads land
						if let Ok(mut entity) = world.get_entity_mut(id) {
							match feed {
								Ok(feed) => {
									entity.insert(feed.view());
								}
								Err(err) => {
									entity.insert(TemplateError::new(err));
								}
							}
						}
						world.flush();
						guard.resolve(world);
					})
					.await;
			},
		)
	});
	rsx! {
		<section {Classes::new([REVIEW_FEED])}>
			{night}
			{unread}
			{links}
			<div {feed}/>
			{seen}
		</section>
	}
	.xok()
}

/// A night's result, the frontmatter of its report, ie
/// `nightly/2026-12-25.md`: each repository's whole suite run on main.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	serde::Serialize,
	serde::Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Frontmatter)]
pub struct Night {
	/// The night it began.
	pub date: Option<PrecisionDate>,
	/// The repositories whose suite passed.
	pub green: Vec<SmolStr>,
	/// Those whose suite did not.
	pub red: Vec<SmolStr>,
	/// The tag a green night was given.
	pub tag: Option<SmolStr>,
}

impl Night {
	/// The latest night's report among `scenes`, by the date it is named, and
	/// its result, `None` where its frontmatter gives none.
	fn latest<'a>(
		scenes: impl IntoIterator<Item = (&'a FwdPath, &'a SceneRef)>,
		registry: &bevy::reflect::TypeRegistry,
	) -> Option<(FwdPath, Option<Self>)> {
		let (document, scene) = scenes
			.into_iter()
			.filter(|(document, _)| Self::date_of(document).is_some())
			.max_by(|(left, _), (right, _)| left.cmp(right))?;
		let night =
			FrontmatterMirror::new(document.clone(), &scene.meta, registry)
				.ok()
				.and_then(|mirror| mirror.get::<Self>().cloned());
		(document.clone(), night).xsome()
	}

	/// The date a night's report is named, `None` for any other document.
	fn date_of(document: &FwdPath) -> Option<&str> {
		let segments = document.segments();
		let [folder, file] = segments.as_slice() else {
			return None;
		};
		let date = file.strip_suffix(".md")?;
		(*folder == "nightly" && PrecisionDate::parse(date).is_ok())
			.then_some(date)
	}

	/// The night in a line, linking its report at `url`.
	fn view(
		document: &FwdPath,
		night: Option<Self>,
		url: Option<String>,
	) -> Snippet {
		let date = Self::date_of(document).unwrap_or_default().to_string();
		let link = FeedHead::link(date, url);
		let result = match night {
			None => ": result not read, its report says".to_string(),
			Some(night) => {
				let green = night.green.len();
				let result = match night.red.is_empty() {
					true => format!(": all {green} green"),
					false => {
						format!(
							": red in {}, {green} green",
							night.red.join(", ")
						)
					}
				};
				match night.tag {
					Some(tag) => format!("{result}, tagged {tag}"),
					None => format!("{result}, not tagged"),
				}
			}
		};
		Snippet::from_bundle(rsx! { <p>"The night of "{link}{result}</p> })
	}
}

/// When the operator last read the feed, the frontmatter of
/// `feeds/seen.md`, synced so every machine's feed is new from it.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	serde::Serialize,
	serde::Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Frontmatter)]
pub struct FeedSeen {
	/// The time of the feed he read.
	pub time: Option<PrecisionDate>,
}

impl FeedSeen {
	/// The document holding it.
	pub const DOCUMENT: &'static str = "feeds/seen.md";

	/// The time among `scenes`, `None` where he has said none.
	fn read<'a>(
		scenes: impl IntoIterator<Item = (&'a FwdPath, &'a SceneRef)>,
		registry: &bevy::reflect::TypeRegistry,
	) -> Result<Option<Timestamp>> {
		let Some((document, scene)) = scenes
			.into_iter()
			.find(|(document, _)| document.to_string() == Self::DOCUMENT)
		else {
			return Ok(None);
		};
		FrontmatterMirror::new(document.clone(), &scene.meta, registry)?
			.get::<Self>()
			.and_then(|seen| seen.time)
			.map(|time| time.timestamp())
			.transpose()
	}
}

/// The route a [`ReviewFeed`]'s button posts to, writing [`FeedSeen`] and
/// syncing it, then answering `303` to the feed's page. A feed served with
/// none has no button.
///
/// ```bsx
/// <Route path="seen" {SeenFeed}/>
/// ```
///
/// A browser's request from another site is refused ([`SameOrigin`]).
#[action]
#[derive(Default, Component, Reflect)]
#[reflect(Component, Default)]
#[require(HttpMethod = HttpMethod::Post)]
pub async fn SeenFeed(
	/// The time of the feed read, RFC 3339.
	#[param]
	time: String,
	/// The feed's page, a path of this site.
	#[param]
	page: String,
	cx: ActionContext<Request>,
) -> Result<Response> {
	SameOrigin::check(cx.input.request_parts())?;
	let time = Timestamp::parse_rfc3339(&time).ok_or_else(|| {
		HttpError::bad_request(format!("`{time}` is no time"))
	})?;
	// a path of this site alone, never `//elsewhere`
	if !page.starts_with('/') || page.starts_with("//") || page.contains('\\') {
		return Err(HttpError::bad_request(format!(
			"`{page}` is no page of this site"
		))
		.into());
	}
	cx.world()
		.with(move |world: &mut World| -> Result<Response> {
			let factory =
				world.with_state::<Query<&RunnerSessions>, _>(|sessions| {
					AnswerReview::factory(&sessions)
				})?;
			let path = factory.join(FeedSeen::DOCUMENT);
			fs_ext::write(
				&path,
				format!(
					"+++\n[FeedSeen]\ntime = {}\n+++\n\n# Feed last read\n",
					time.format_iso8601()
				),
			)?;
			crate::runner_session::sync_factory(
				world,
				factory,
				"operator read the feed".into(),
				path,
			);
			Response::see_other(page).xok()
		})
		.await
}

/// What a feed shows of what there is.
#[derive(Debug, Clone, PartialEq)]
struct FeedFilter {
	size: Option<DecisionSize>,
	goal: Option<SmolStr>,
	machine: Option<SmolStr>,
	since: Timestamp,
}

impl FeedFilter {
	fn shows(&self, plan: &PlanIndex, goal: &Goal) -> bool {
		self.goal.as_deref().is_none_or(|name| name == plan.name())
			&& self
				.machine
				.as_ref()
				.is_none_or(|machine| goal.machine.as_ref() == Some(machine))
	}

	/// The links showing one size or machine, each keeping the others chosen.
	fn links(&self, goals: &Goals) -> impl Bundle + use<> {
		let machines = goals
			.iter()
			.filter_map(|(_, goal)| goal.machine.clone())
			.collect::<BTreeSet<_>>();
		let row = |label: &'static str,
		           key: &'static str,
		           held: Option<&str>,
		           values: Vec<SmolStr>| {
			let links = core::iter::once(None)
				.chain(values.into_iter().map(Some))
				.map(|value| {
					let text = value.as_deref().unwrap_or("all").to_string();
					if value.as_deref() == held {
						return Snippet::from_bundle(
							rsx! { <strong>{text}</strong>" " },
						);
					}
					let href = self.href(key, value.as_deref());
					Snippet::from_bundle(rsx! { <a href=href>{text}</a>" " })
				})
				.collect::<Vec<_>>();
			rsx! { <nav>{label}" "{links}</nav> }
		};
		let sizes = [DecisionSize::Mechanical, DecisionSize::Design]
			.map(|size| size.as_str().into())
			.to_vec();
		let size =
			row("Size", "size", self.size.map(|size| size.as_str()), sizes);
		let machine = row(
			"Machine",
			"machine",
			self.machine.as_deref(),
			machines.into_iter().collect(),
		);
		let goal = self.goal.as_ref().map(|goal| {
			let goal = goal.to_string();
			let href = self.href("goal", None);
			rsx! { <nav>"Goal "<strong>{goal}</strong>" "<a href=href>"all"</a></nav> }
		});
		rsx! { {size}{machine}{goal} }
	}

	/// The query choosing `value` for `key`, every other choice kept.
	fn href(&self, key: &str, value: Option<&str>) -> String {
		let query = [
			("size", self.size.map(|size| size.as_str())),
			("goal", self.goal.as_deref()),
			("machine", self.machine.as_deref()),
		]
		.into_iter()
		.map(|(name, held)| (name, if name == key { value } else { held }))
		.filter_map(|(name, held)| {
			let held = percent_ext::encode(held?, percent_ext::PATH_SAFE);
			format!("{name}={held}").xsome()
		})
		.collect::<Vec<_>>();
		format!("?{}", query.join("&"))
	}
}

/// A goal's part of the feed, before any document is read.
#[derive(Debug, Clone)]
struct FeedSource {
	name: SmolStr,
	document: FwdPath,
	url: Option<String>,
	goal: Goal,
	/// Its reviews, the newest first.
	reviews: Vec<FeedReview>,
	/// Each phase merged since.
	merged: Vec<(SmolStr, Timestamp)>,
}

/// One review: its folder, its last turn and the phase it is of.
#[derive(Debug, Clone)]
struct FeedReview {
	folder: FwdPath,
	turn: FwdPath,
	/// Whether the agent spoke last.
	open: bool,
	/// The phase merged it is of, `None` for one that has not.
	phase: Option<SmolStr>,
	/// Whether it is of the phase in hand.
	in_hand: bool,
	url: Option<String>,
}

impl FeedSource {
	/// Each goal `filter` shows, with its reviews among `documents`.
	fn all<'a>(
		goals: &Goals,
		documents: impl IntoIterator<Item = &'a FwdPath>,
		filter: &FeedFilter,
	) -> Result<Vec<Self>> {
		let mut turns = BTreeMap::<FwdPath, ReviewTurn>::new();
		for turn in documents.into_iter().filter_map(ReviewTurn::parse) {
			let folder = turn.folder();
			if turns
				.get(&folder)
				.is_none_or(|held| held.number < turn.number)
			{
				turns.insert(folder, turn);
			}
		}
		goals
			.iter()
			.filter(|(plan, goal)| filter.shows(plan, goal))
			.map(|(plan, goal)| {
				let reviews = turns
					.iter()
					.filter(|(folder, _)| {
						folder.parent().and_then(|reviews| reviews.parent())
							== plan.document.parent()
					})
					.map(|(folder, turn)| FeedReview {
						phase: goal.phase_of(turn.review()).cloned(),
						in_hand: goal.is_in_hand(turn.review()),
						folder: folder.clone(),
						turn: turn.document.clone(),
						open: turn.kind.awaits_reply(),
						url: None,
					})
					.collect();
				let merged = goal
					.merged
					.iter()
					.map(|(phase, time)| (phase.clone(), time.timestamp()))
					.map(|(phase, time)| time.map(|time| (phase, time)))
					.collect::<Result<Vec<_>>>()?;
				let reviews = Self::newest_first(reviews, &merged);
				Self {
					name: plan.name().into(),
					document: plan.document.clone(),
					url: None,
					goal: goal.clone(),
					reviews,
					merged: merged
						.iter()
						.filter(|(_, time)| *time > filter.since)
						.cloned()
						.collect(),
				}
				.xok()
			})
			.collect()
	}

	/// The review in hand first, then by when each one's phase merged, one
	/// whose phase never did last.
	fn newest_first(
		mut reviews: Vec<FeedReview>,
		merged: &[(SmolStr, Timestamp)],
	) -> Vec<FeedReview> {
		reviews.sort_by_key(|review| {
			let time = merged
				.iter()
				.find(|(phase, _)| Some(phase) == review.phase.as_ref())
				.map(|(_, time)| *time);
			core::cmp::Reverse((review.in_hand, time))
		});
		reviews
	}

	/// The decisions its reviews still put to the operator, each with its
	/// review: those of the newest to put one, unless a reply came later, and
	/// of each whose phase merged since.
	async fn decisions(
		&self,
		store: &BlobStore,
	) -> Result<Vec<(&FeedReview, Decision)>> {
		let mut found = Vec::new();
		let mut seeking = true;
		for review in &self.reviews {
			let since = self
				.merged
				.iter()
				.any(|(phase, _)| Some(phase) == review.phase.as_ref());
			if !review.open {
				seeking = false;
			} else if seeking || since {
				let summary = store.get_media(&review.turn).await?;
				let decisions = Decision::parse_items(summary.as_utf8()?);
				seeking &= decisions.is_empty();
				found.extend(
					decisions.into_iter().map(|decision| (review, decision)),
				);
			}
		}
		found.xok()
	}
}

/// What the feed shows, read and in the order it shows it.
#[derive(Debug, Default)]
struct Feed {
	decisions: Vec<FeedDecision>,
	chores: Vec<(FeedHead, SmolStr)>,
	merges: Vec<FeedMerge>,
}

/// What an item is of: its goal, linked, and the machine it runs on.
#[derive(Debug, Clone)]
struct FeedHead {
	goal: SmolStr,
	url: Option<String>,
	machine: Option<SmolStr>,
}

#[derive(Debug)]
struct FeedDecision {
	head: FeedHead,
	review: Option<String>,
	decision: Decision,
}

#[derive(Debug)]
struct FeedMerge {
	head: FeedHead,
	phase: SmolStr,
	time: Timestamp,
	review: Option<String>,
	/// Its calls, `None` where its record says nothing of them.
	calls: Option<Vec<FeedCall>>,
}

#[derive(Debug)]
struct FeedCall {
	call: Call,
	marked: bool,
	/// The hunk it touched, on its review's page.
	hunk: Option<String>,
}

impl Feed {
	/// Read what `sources` name out of `store`.
	async fn load(
		store: &BlobStore,
		sources: Vec<FeedSource>,
		filter: &FeedFilter,
	) -> Result<Self> {
		let mut feed = Self::default();
		for source in sources {
			let head = FeedHead {
				goal: source.name.clone(),
				url: source.url.clone(),
				machine: source.goal.machine.clone(),
			};
			feed.decisions.extend(
				source
					.decisions(store)
					.await?
					.into_iter()
					.filter(|(_, decision)| {
						// one of no size is hidden by neither
						filter.size.is_none_or(|size| {
							decision.size.is_none_or(|held| held == size)
						})
					})
					.map(|(review, decision)| FeedDecision {
						head: head.clone(),
						review: review.url.clone(),
						decision,
					}),
			);
			feed.chores.extend(
				source
					.goal
					.chores
					.iter()
					.map(|chore| (head.clone(), chore.clone())),
			);
			if source.merged.is_empty() {
				continue;
			}
			let record = source
				.document
				.parent()
				.unwrap_or_default()
				.join(&fwd_path!("record.md"));
			let record = match store.exists(&record).await? {
				true => store.get_media(&record).await?.as_utf8()?.to_string(),
				false => String::new(),
			};
			for (phase, time) in &source.merged {
				let review = source
					.reviews
					.iter()
					.find(|review| review.phase.as_ref() == Some(phase));
				let calls = Call::parse_phase(&record, phase);
				let patch = match (review, &calls) {
					(Some(review), Some(calls)) if !calls.is_empty() => {
						Self::patch(store, review).await?
					}
					_ => None,
				};
				let calls = calls.map(|calls| {
					let mut calls = calls
						.into_iter()
						.map(|call| FeedCall {
							marked: source.goal.marks(phase, call.number),
							hunk: patch
								.as_ref()
								.and_then(|patch| {
									call.names()
										.find_map(|name| patch.anchor(name))
								})
								.zip(review.and_then(|held| held.url.as_ref()))
								.map(|(id, url)| format!("{url}#{id}")),
							call,
						})
						.collect::<Vec<_>>();
					calls.sort_by_key(|held| {
						(!held.marked, !held.call.is_contentious())
					});
					calls
				});
				feed.merges.push(FeedMerge {
					head: head.clone(),
					phase: phase.clone(),
					time: *time,
					review: review.and_then(|review| review.url.clone()),
					calls,
				});
			}
		}
		feed.decisions.sort_by_key(|held| match held.decision.size {
			Some(DecisionSize::Design) => 0,
			Some(DecisionSize::Mechanical) => 1,
			None => 2,
		});
		// a merge holding a marked call first, then the newest
		feed.merges.sort_by_key(|merge| {
			let marked = merge.calls.iter().flatten().any(|call| call.marked);
			(!marked, core::cmp::Reverse(merge.time))
		});
		feed.xok()
	}

	/// The patch of `review`, `None` where it has none.
	async fn patch(
		store: &BlobStore,
		review: &FeedReview,
	) -> Result<Option<Patch>> {
		let path = review.folder.join(&fwd_path!("changes.patch"));
		match store.exists(&path).await? {
			true => Patch::parse(store.get_media(&path).await?.as_utf8()?)?
				.xsome()
				.xok(),
			false => Ok(None),
		}
	}

	fn view(self) -> impl Bundle {
		let none = |empty: bool, text: &'static str| {
			empty.then(|| rsx! { <p>{text}</p> })
		};
		let no_decision =
			none(self.decisions.is_empty(), "No decision awaits you.");
		let no_chore = none(self.chores.is_empty(), "No chore awaits you.");
		let no_merge = none(self.merges.is_empty(), "Nothing merged.");
		let decisions = self
			.decisions
			.into_iter()
			.map(FeedDecision::view)
			.collect::<Vec<_>>();
		let chores = self
			.chores
			.into_iter()
			.map(|(head, chore)| {
				let head = head.view();
				rsx! { <li>{head}<div {Prose::new(chore)}/></li> }
			})
			.collect::<Vec<_>>();
		let merges = self
			.merges
			.into_iter()
			.map(FeedMerge::view)
			.collect::<Vec<_>>();
		rsx! {
			<h3>"Decisions"</h3>{no_decision}<ul>{decisions}</ul>
			<h3>"Chores"</h3>{no_chore}<ul>{chores}</ul>
			<h3>"Merged since you looked"</h3>{no_merge}<ul>{merges}</ul>
		}
	}
}

impl FeedHead {
	fn view(self) -> Snippet {
		let goal = self.goal.to_string();
		let goal = match self.url {
			Some(href) => {
				Snippet::from_bundle(rsx! { <a href=href>{goal}</a> })
			}
			None => Snippet::from_bundle(rsx! { <span>{goal}</span> }),
		};
		let machine = self
			.machine
			.map(|machine| format!(" on {machine}"))
			.unwrap_or_default();
		Snippet::from_bundle(rsx! { <strong>{goal}</strong>{machine} })
	}

	/// `text` linking to `url`, where there is one.
	fn link(text: String, url: Option<String>) -> Snippet {
		match url {
			Some(href) => {
				Snippet::from_bundle(rsx! { " "<a href=href>{text}</a> })
			}
			None => Snippet::from_bundle(rsx! { " "<span>{text}</span> }),
		}
	}
}

impl FeedDecision {
	fn view(self) -> Snippet {
		let head = self.head.view();
		let size = self
			.decision
			.size
			.map(|size| format!(" {}", size.as_str()))
			.unwrap_or_default();
		let link = FeedHead::link(
			format!("decision {}", self.decision.number),
			self.review,
		);
		let options = self
			.decision
			.options
			.iter()
			.map(|option| format!("- {}) {}", option.letter, option.text))
			.collect::<Vec<_>>()
			.join("\n");
		let text = format!("{}\n\n{options}", self.decision.question);
		Snippet::from_bundle(
			rsx! { <li>{head}{link}{size}<div {Prose::new(text)}/></li> },
		)
	}
}

impl FeedMerge {
	fn view(self) -> Snippet {
		let head = self.head.view();
		let link = FeedHead::link(format!("phase {}", self.phase), self.review);
		let time = self.time.format_iso8601();
		let day = format!(" merged {}", time.get(..10).unwrap_or(&time));
		let note = match &self.calls {
			None => Some("Its record says nothing of its calls."),
			Some(calls) if calls.is_empty() => Some("No calls."),
			Some(_) => None,
		}
		.map(|note| rsx! { <p>{note}</p> });
		let calls = self
			.calls
			.into_iter()
			.flatten()
			.map(|held| {
				let link = FeedHead::link(
					format!("call {}", held.call.number),
					held.hunk,
				);
				let mark = if held.marked { " ★" } else { "" };
				rsx! { <li>{link}{mark}<div {Prose::new(held.call.text)}/></li> }
			})
			.collect::<Vec<_>>();
		Snippet::from_bundle(
			rsx! { <li>{head}{link}{day}{note}<ul>{calls}</ul></li> },
		)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	const PATCH: &str = "Repository: beet\nRoot: /r/beet\nMachine: cat\n\ndiff --git a/src/rows.rs b/src/rows.rs\n--- a/src/rows.rs\n+++ b/src/rows.rs\n@@ -1,1 +1,2 @@\n one\n+pub struct Rows;\n";

	/// A goal on each of two machines, a completed one, and two phases merged
	/// since the feed was read.
	const FACTORY: &[(&str, &str)] = &[
		(
			"main.bsx",
			r#"<Router>
	<RoutesFolder src="." gathered="**/reviews/*"/>
	<Route path="seen" {SeenFeed}/>
</Router>"#,
		),
		("index.bsx", "<ReviewFeed/>"),
		(
			"nightly/2026-12-24.md",
			"+++\n[Night]\ndate = 2026-12-24\ngreen = [\"beet\"]\ntag = \"nightly-2026-12-24\"\n+++\n\n# Nightly\n",
		),
		(
			"nightly/2026-12-25.md",
			"+++\n[Night]\ndate = 2026-12-25\ngreen = [\"beet_esp\"]\nred = [\"beet\"]\n+++\n\n# Nightly\n",
		),
		(
			"feeds/seen.md",
			"+++\n[FeedSeen]\ntime = 2026-12-24T00:00:00Z\n+++\n\n# Seen\n",
		),
		(
			"plans/started/chat/index.md",
			"+++\n[Goal]\nrunner = \"r1\"\nmachine = \"cat\"\nchores = [\"press the button\"]\nmarked = [\"2 2\"]\nmerged = { \"1\" = 2026-12-20T00:00:00Z, \"2\" = 2026-12-25T01:00:00Z, \"3\" = 2026-12-25T02:00:00Z }\n+++\n\n# Chat\n",
		),
		(
			"plans/started/chat/record.md",
			"# Record\n\n## Phase 1\n\n### Calls\n\n1. An old call.\n\n## Phase 2\n\n### Calls\n\n1. Rows; turned down, a file. `Rows`.\n2. The marked call.\n\n## Phase 3\n\nbuilt\n",
		),
		("plans/started/chat/reviews/2-rows/changes.patch", PATCH),
		(
			"plans/started/chat/reviews/2-rows/1-summary.md",
			"# Two\n\n## Decisions\n\n1. **Which rows?** Size: design.\n\t- a) **Taken**: ours.\n\t- b) Theirs.\n",
		),
		(
			"plans/started/chat/reviews/3-tabs/1-summary.md",
			"# Three\n\n## Decisions\n\n1. **Which tabs?** Size: mechanical.\n\t- a) **Taken**: top.\n\t- b) Side.\n",
		),
		(
			"plans/completed/voice/index.md",
			"+++\n[Goal]\nrunner = \"c1\"\nmachine = \"cloud\"\nmerged = { \"1\" = 2026-12-01T00:00:00Z }\n+++\n\n# Voice\n",
		),
		(
			"plans/completed/voice/reviews/1-mic/1-summary.md",
			"# One\n\n## Decisions\n\n1. **Which mic?** Size: design.\n\t- a) **Taken**: near.\n\t- b) Far.\n2. **What of the cable?** Size: design.\n",
		),
		(
			"plans/started/answered/index.md",
			"+++\n[Goal]\nmerged = {}\n+++\n\n# Answered\n",
		),
		(
			"plans/started/answered/reviews/1-done/1-summary.md",
			"# One\n\n## Decisions\n\n1. **Already said?** Size: design.\n\t- a) **Taken**: yes.\n\t- b) No.\n",
		),
		("plans/started/answered/reviews/1-done/2-reply.md", "1. a)"),
		(
			"plans/started/buried/index.md",
			"+++\n[Goal]\nphase = \"5\"\nmerged = { \"1\" = 2026-12-01T00:00:00Z, \"2\" = 2026-12-02T00:00:00Z, \"4\" = 2026-12-04T00:00:00Z }\n+++\n\n# Buried\n",
		),
		(
			"plans/started/buried/reviews/1-old/1-summary.md",
			"# One\n\n## Decisions\n\n1. **Long settled?** Size: design.\n",
		),
		(
			"plans/started/buried/reviews/2-asks/1-summary.md",
			"# Two\n\n## Decisions\n\n1. **Still asked?** Size: design.\n",
		),
		(
			"plans/started/buried/reviews/3-dropped/1-summary.md",
			"# Three\n\n## Decisions\n\n1. **Never merged?** Size: design.\n",
		),
		(
			"plans/started/buried/reviews/4-quiet/1-summary.md",
			"# Four\n\nNothing to decide.\n",
		),
	];

	async fn get(path: &str) -> String { get_from(FACTORY, path).await }

	async fn get_from(files: &[(&str, &str)], path: &str) -> String {
		let store = BlobStore::temp();
		for (path, text) in files {
			store
				.insert(&FwdPath::new(*path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let mut world = (AsyncPlugin, RouterPlugin, FactoryPlugin).into_world();
		let root = entry_build::load_entry_owned(
			&mut world,
			ResolvedEntry::source(store, fwd_path!("main.bsx")),
		)
		.await
		.unwrap();
		world
			.entity_mut(root)
			.exchange(Request::get(path).with_accept(MediaType::Html))
			.await
			.unwrap_str()
			.await
	}

	/// Where each of `parts` first is in `page`, in order.
	fn in_order(page: &str, parts: &[&str]) {
		let places = parts
			.iter()
			.map(|part| {
				page.find(part)
					.unwrap_or_else(|| panic!("no `{part}` in {page}"))
			})
			.collect::<Vec<_>>();
		places.is_sorted().xpect_true();
	}

	/// Every machine's open decisions, a completed goal's too, the chores,
	/// and what merged since, on one page.
	#[beet_core::test]
	async fn lists_every_machine_and_what_merged() {
		let page = get("/").await;
		page.as_str()
			.xpect_contains("Which rows?")
			.xpect_contains("Which tabs?")
			.xpect_contains("Which mic?")
			.xpect_contains("What of the cable?")
			.xpect_contains("on cloud")
			.xpect_contains("press the button")
			.xpect_contains("Its record says nothing of its calls.")
			.xpect_contains(
				r#"href="/plans/started/chat/reviews/2-rows#beet/src/rows.rs:1""#,
			)
			.xpect_contains("red in beet, 1 green, not tagged")
			.xpect_contains(r#"action="/seen""#)
			.xnot()
			.xpect_contains("Already said?")
			.xnot()
			.xpect_contains("An old call");
		// design before mechanical, a marked call before a contentious one
		in_order(&page, &["Which rows?", "Which tabs?"]);
		in_order(&page, &["The marked call", "turned down"]);
	}

	/// A later review with nothing to decide leaves the last question asked,
	/// as does one whose phase was dropped.
	#[beet_core::test]
	async fn a_quiet_review_buries_no_decision() {
		get("/?goal=buried")
			.await
			.xpect_contains("Still asked?")
			.xnot()
			.xpect_contains("Long settled?")
			.xnot()
			.xpect_contains("Never merged?");
	}

	/// The latest report is the night shown, whether or not its result reads.
	#[beet_core::test]
	async fn a_night_unread_is_said() {
		let mut files = FACTORY.to_vec();
		files.push(("nightly/2026-12-26.md", "# Nightly\n"));
		get_from(&files, "/")
			.await
			.xpect_contains("2026-12-26")
			.xpect_contains("result not read")
			.xnot()
			.xpect_contains("red in beet");
	}

	#[beet_core::test]
	async fn is_filtered() {
		get("/?size=mechanical")
			.await
			.xpect_contains("Which tabs?")
			.xnot()
			.xpect_contains("Which rows?");
		get("/?machine=cloud")
			.await
			.xpect_contains("Which mic?")
			.xnot()
			.xpect_contains("Which tabs?");
		get("/?goal=chat")
			.await
			.xpect_contains("Which tabs?")
			.xnot()
			.xpect_contains("Which mic?");
		get("/?since=2026-12-19")
			.await
			.xpect_contains("An old call");
	}
}
