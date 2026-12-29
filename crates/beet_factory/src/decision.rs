//! A review's decisions, read from its summary, and the reply answering them
//! ([`OpenReview`]), drawn in a session's window as [`SessionDecisions`].
use crate::prelude::*;
use beet_router::prelude::*;
use beet_ui::prelude::*;
use std::path::Path;
use std::path::PathBuf;

/// One thing a summary asks the operator to judge, a numbered item of its
/// `## Decisions`:
///
/// ```md
/// 1. **Which store?** Size: mechanical.
/// 	- a) **Taken**: rows, which a phone reads.
/// 	- b) A file.
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
	/// Its number, which its answer is written under.
	pub number: u32,
	/// What is asked, as markdown.
	pub question: String,
	/// How much answering it asks, where the summary says.
	pub size: Option<DecisionSize>,
	/// The options it allows, in order.
	pub options: Vec<DecisionOption>,
}

/// How much answering a [`Decision`] asks of the operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionSize {
	/// Answerable from the summary alone.
	Mechanical,
	/// Needing the design read.
	Design,
}

/// One option of a [`Decision`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionOption {
	/// Its letter, ie `a`, which an answer names.
	pub letter: char,
	/// What choosing it means, as markdown.
	pub text: String,
	/// Whether the agent took it, building on without the answer.
	pub taken: bool,
}

impl DecisionSize {
	/// The size's word, ie `mechanical`.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Mechanical => "mechanical",
			Self::Design => "design",
		}
	}

	/// The size `word` names, ie `design`.
	pub fn parse(word: &str) -> Option<Self> {
		[Self::Mechanical, Self::Design]
			.into_iter()
			.find(|size| size.as_str() == word)
	}

	/// The size `text` declares, set apart from its prose, in which either
	/// word may only be a word: `(design)`, `**design**`, `Size: design` or
	/// a last sentence of its own.
	fn of(text: &str) -> Option<Self> {
		let text = text.to_lowercase();
		let last = text
			.trim_end()
			.trim_end_matches('.')
			.rsplit(['.', '?'])
			.next()
			.unwrap_or_default()
			.trim_matches([' ', '*'])
			.to_string();
		[Self::Mechanical, Self::Design].into_iter().find(|size| {
			let word = size.as_str();
			last == word
				|| [
					format!("({word})"),
					format!("**{word}**"),
					format!("size: {word}"),
				]
				.iter()
				.any(|form| text.contains(form))
		})
	}
}

impl Decision {
	/// The heading of the section holding a review's decisions, and of the
	/// one answering them in its reply.
	pub const SECTION: &'static str = "Decisions";

	/// The decisions `summary` asks, none where it has no section of them.
	/// An item offering no lettered option is prose, with nothing to press.
	pub fn parse_all(summary: &str) -> Vec<Self> {
		let mut decisions = Self::parse_items(summary);
		decisions.retain(|decision| !decision.options.is_empty());
		decisions
	}

	/// Every numbered item of `summary`'s decisions, one offering no option
	/// among them, which is read and answered in words.
	pub fn parse_items(summary: &str) -> Vec<Self> {
		let mut decisions = Vec::<Self>::new();
		let mut fenced = false;
		for line in PlanIndex::section(summary, Self::SECTION)
			.unwrap_or_default()
			.lines()
		{
			let trimmed = line.trim();
			fenced ^= trimmed.starts_with("```");
			if !fenced && let Some((number, question)) = numbered(line) {
				decisions.push(Self {
					number,
					question: question.into(),
					size: None,
					options: Vec::new(),
				});
				continue;
			}
			// a line at the margin is prose between the items, and an
			// indented one the item's, or its last option's
			let Some(decision) = decisions.last_mut().filter(|_| {
				line.starts_with([' ', '\t']) && !trimmed.is_empty()
			}) else {
				continue;
			};
			if !fenced && let Some((letter, text)) = lettered(trimmed) {
				decision.options.push(DecisionOption {
					letter,
					text: text.into(),
					taken: text.to_lowercase().contains("**taken**"),
				});
				continue;
			}
			let deeper = line.starts_with("\t\t") || line.starts_with("    ");
			let text = match decision.options.last_mut().filter(|_| deeper) {
				Some(option) => &mut option.text,
				None => &mut decision.question,
			};
			text.push('\n');
			text.push_str(trimmed);
		}
		for decision in &mut decisions {
			decision.size = DecisionSize::of(&decision.question);
		}
		decisions
	}

	/// The answer `reply` gives this decision, ie `b` for `2. b)`.
	pub fn answer(&self, reply: &str) -> Option<char> {
		self.answer_with_note(reply).map(|(letter, _)| letter)
	}

	/// The answer `reply` gives this decision and the note following it, ie
	/// `('b', "and rename it")` for `2. b) and rename it`, the note empty
	/// where there is none.
	pub fn answer_with_note<'a>(
		&self,
		reply: &'a str,
	) -> Option<(char, &'a str)> {
		PlanIndex::section(reply, Self::SECTION)?
			.lines()
			.filter_map(numbered)
			.find(|(number, _)| *number == self.number)
			.and_then(|(_, text)| lettered(text))
	}

	/// `reply` with `text` written as the whole of its section `heading`, the
	/// section added at its end where it has none, every other line kept, ie
	/// an approval's `merge` under `## Approval`.
	pub fn write_section(reply: &str, heading: &str, text: &str) -> String {
		let mut lines = reply.lines().map(str::to_string).collect::<Vec<_>>();
		let heading = format!("## {heading}");
		let start = match lines.iter().position(|line| line.trim() == heading) {
			Some(heading) => heading + 1,
			None => {
				if lines.last().is_some_and(|line| !line.is_empty()) {
					lines.push(String::new());
				}
				lines.push(heading);
				lines.len()
			}
		};
		let end = lines[start..]
			.iter()
			.position(|line| line.starts_with("## "))
			.map_or(lines.len(), |end| start + end);
		let mut body = vec![String::new()];
		body.extend(text.trim().lines().map(str::to_string));
		if end < lines.len() {
			body.push(String::new());
		}
		lines.splice(start..end, body);
		lines.join("\n") + "\n"
	}

	/// `reply` answering the decision `number` with the option `letter`, a
	/// `note` following it, ie `2. b) and rename it`: its line written over
	/// the one the reply holds, blank or not, else added in order, every
	/// other line kept.
	pub fn write_answer(
		reply: &str,
		number: u32,
		letter: char,
		note: Option<&str>,
	) -> String {
		let answer = match note.map(str::trim).filter(|note| !note.is_empty()) {
			// one line, since the next line is the next answer's
			Some(note) => {
				let note = note.split_whitespace().collect::<Vec<_>>();
				format!("{number}. {letter}) {}", note.join(" "))
			}
			None => format!("{number}. {letter})"),
		};
		let mut lines = reply.lines().map(str::to_string).collect::<Vec<_>>();
		let heading = format!("## {}", Self::SECTION);
		let start = match lines.iter().position(|line| line.trim() == heading) {
			Some(heading) => heading + 1,
			None => {
				if lines.last().is_some_and(|line| !line.is_empty()) {
					lines.push(String::new());
				}
				lines.push(heading);
				lines.len()
			}
		};
		let end = lines[start..]
			.iter()
			.position(|line| line.starts_with("## "))
			.map_or(lines.len(), |end| start + end);
		let held = (start..end).find_map(|index| {
			numbered(&lines[index])
				.map(|(held, _)| (index, held))
				.filter(|(_, held)| *held >= number)
		});
		match held {
			Some((index, held)) if held == number => lines[index] = answer,
			Some((index, _)) => lines.insert(index, answer),
			None => {
				// after the last answer, a blank line under the heading
				let last = (start..end)
					.rev()
					.find(|index| !lines[*index].trim().is_empty());
				match last {
					Some(last) => lines.insert(last + 1, answer),
					None => {
						let rest = lines.split_off(end);
						lines.truncate(start);
						lines.extend([String::new(), answer]);
						if !rest.is_empty() {
							lines.push(String::new());
						}
						lines.extend(rest);
					}
				}
			}
		}
		lines.join("\n") + "\n"
	}
}

/// A line opening a numbered item at the margin, its number and the rest.
pub(crate) fn numbered(line: &str) -> Option<(u32, &str)> {
	let (number, text) = line.split_once('.')?;
	(text.is_empty() || text.starts_with([' ', '\t'])).then_some(())?;
	(number.parse().ok()?, text.trim()).xsome()
}

/// A lettered option, `- b) text` or an answer's `b) text`, its letter and
/// the rest.
fn lettered(line: &str) -> Option<(char, &str)> {
	let line = line.trim_start_matches(['-', '*', ' ']);
	let mut chars = line.chars();
	let letter = chars.next().filter(char::is_ascii_lowercase)?;
	(chars.next()? == ')').then(|| (letter, chars.as_str().trim()))
}

/// A started plan's newest review where the agent spoke last, its decisions
/// and the reply being written to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenReview {
	/// The review's folder.
	pub folder: PathBuf,
	/// The summary or question's place in the review, from `1`.
	pub number: u32,
	/// What it asks.
	pub decisions: Vec<Decision>,
	/// The reply written so far, its draft, empty where there is none.
	pub reply: String,
}

impl OpenReview {
	/// The heading of a reply's approval, under which `merge` approves.
	pub const APPROVAL: &'static str = "Approval";

	/// The open review of `plan` under `factory`, `None` where its newest
	/// turn is a reply or it has no review.
	///
	/// ## Errors
	///
	/// Errors where a turn that is there does not read.
	pub fn find(factory: &Path, plan: &str) -> Result<Option<Self>> {
		let Some(turn) = newest_turn(factory, plan) else {
			return Ok(None);
		};
		if !turn.kind.is_agents() {
			return Ok(None);
		}
		let review = Self {
			decisions: Decision::parse_all(&fs_ext::read_to_string(
				&turn.path,
			)?),
			folder: turn.folder().to_path_buf(),
			number: turn.number,
			reply: String::new(),
		};
		let draft = review.draft();
		let reply = match draft.exists() {
			true => fs_ext::read_to_string(draft)?,
			false => String::new(),
		};
		Self { reply, ..review }.xsome().xok()
	}

	/// The review's name, its folder's, ie `3-the-words`.
	pub fn name(&self) -> String {
		self.folder
			.file_name()
			.map(|name| name.to_string_lossy().to_string())
			.unwrap_or_default()
	}

	/// Where its reply is written before it is submitted.
	pub fn draft(&self) -> PathBuf {
		self.folder
			.join(TurnKind::file(self.number + 1, TurnKind::DRAFT))
	}

	/// Where its reply is once submitted.
	pub fn submitted(&self) -> PathBuf {
		self.folder
			.join(TurnKind::file(self.number + 1, TurnKind::Reply.as_str()))
	}

	/// Whether any decision is answered in the reply so far.
	pub fn is_answered(&self) -> bool {
		self.decisions
			.iter()
			.any(|decision| decision.answer(&self.reply).is_some())
	}

	/// Answer the decision `number` with the option `letter` in the draft,
	/// a `note` following it, everything else the draft holds kept.
	///
	/// ## Errors
	///
	/// Errors when the review asks no such decision or it has no such
	/// option, when its reply is already submitted, and when the draft is not
	/// written.
	pub fn answer(
		&self,
		number: u32,
		letter: char,
		note: Option<&str>,
	) -> Result {
		self.decisions
			.iter()
			.find(|decision| decision.number == number)
			.and_then(|decision| {
				decision
					.options
					.iter()
					.find(|option| option.letter == letter)
			})
			.ok_or_else(|| {
				bevyhow!("{} offers no {number}. {letter})", self.name())
			})?;
		self.refuse_submitted()?;
		let reply = self.read_draft()?;
		fs_ext::write(
			self.draft(),
			Decision::write_answer(&reply, number, letter, note),
		)?;
		Ok(())
	}

	/// Write `text` as the whole of the draft's approval, ie `merge`,
	/// everything else the draft holds kept.
	///
	/// ## Errors
	///
	/// Errors when its reply is already submitted, and when the draft is not
	/// written.
	pub fn approve(&self, text: &str) -> Result {
		self.refuse_submitted()?;
		let reply = self.read_draft()?;
		fs_ext::write(
			self.draft(),
			Decision::write_section(&reply, Self::APPROVAL, text),
		)?;
		Ok(())
	}

	/// The draft as it is now, since an editor may hold it open too, a bare
	/// reply where none is written.
	fn read_draft(&self) -> Result<String> {
		let draft = self.draft();
		match draft.exists() {
			true => fs_ext::read_to_string(&draft)?.xok(),
			false => "# Reply\n".to_string().xok(),
		}
	}

	/// Submit the draft as the review's reply, answering where it is.
	///
	/// ## Errors
	///
	/// Errors when nothing is drafted or a reply is already submitted.
	pub fn submit(&self) -> Result<PathBuf> {
		self.refuse_submitted()?;
		let submitted = self.submitted();
		fs_ext::rename(self.draft(), &submitted).map_err(|err| {
			bevyhow!("{} has no reply to submit: {err}", self.name())
		})?;
		submitted.xok()
	}

	fn refuse_submitted(&self) -> Result {
		if self.submitted().exists() {
			bevybail!("{} is already replied to", self.name());
		}
		Ok(())
	}
}

/// The decisions of the open review of the plan a session's window shows,
/// its route's `:plan`, each option a button that writes the reply's line
/// ([`OpenReview::answer`]), and a button submitting the reply, which its
/// session then reads. The reply is the file an editor writes, so either
/// carries on from the other. Draws nothing while no review asks anything.
///
/// ```bsx
/// <SessionDecisions/>
/// ```
///
/// On a page rendered once, ie an http `GET`, each button posts to the url
/// space's [`AnswerReview`], which takes the operator alone and answers the
/// window again. With no such route, or none naming a `:runner`, the
/// decisions are read and not answered.
///
/// Its page fails on a route with no `:plan`.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::entity_hook(SessionDecisions::on_add))]
pub struct SessionDecisions;

impl SessionDecisions {
	fn on_add(entity: &mut EntityCommands) {
		entity.insert(rsx! { <div {Classes::new([SESSION_DECISIONS])}/> });
		entity.queue(|entity: EntityWorldMut| {
			SessionList::draw_requested(entity, Self::draw)
		});
	}

	/// Draw the review of the plan `cx` asked for.
	fn draw(world: &mut World, entity: Entity, cx: &RequestContext) -> Result {
		let plan = cx.parts().captures().joined("plan").ok_or_else(|| {
			bevyhow!("`<SessionDecisions/>` sits on a route naming a `:plan`")
		})?;
		let answering = Self::answering(world, cx)?;
		let form = DecisionForm {
			factory: world.with_state::<Query<&RunnerSessions>, _>(
				|sessions| RunnerSessions::factory_of(&sessions),
			)?,
			plan: plan.into(),
			answering,
			drawn: None,
		};
		world.entity_mut(entity).insert(form);
		DecisionForm::refresh(world, entity)
	}

	/// How the buttons of the window `cx` asked for answer.
	fn answering(world: &mut World, cx: &RequestContext) -> Result<Answering> {
		if cx.surface().is_some() {
			return Answering::Live.xok();
		}
		let action = world
			.with_state::<(RouteQuery, Query<&AnswerReview>), _>(
				|(routes, answers)| {
					AnswerReview::url(&routes, &answers, cx.router())
				},
			)?;
		match (action, cx.parts().captures().joined("runner")) {
			(Some(action), Some(runner)) => Answering::Post {
				action,
				runner: Some(runner.into()),
			},
			_ => Answering::ReadOnly,
		}
		.xok()
	}
}

/// What a [`SessionDecisions`] shows, drawn again as the review changes.
#[derive(Debug, Clone, Component)]
pub(crate) struct DecisionForm {
	factory: PathBuf,
	plan: SmolStr,
	/// How its options are answered.
	answering: Answering,
	/// The review last drawn.
	drawn: Option<OpenReview>,
}

impl DecisionForm {
	/// Read the review of the form `entity` and draw it where it changed.
	fn refresh(world: &mut World, entity: Entity) -> Result {
		let Some(form) = world.get::<Self>(entity).cloned() else {
			return Ok(());
		};
		let review = OpenReview::find(&form.factory, &form.plan)?;
		if review == form.drawn {
			return Ok(());
		}
		let mut entity = world.entity_mut(entity);
		entity.despawn_related::<Children>();
		if let Some(review) = &review {
			let view = ReviewFormView::new(
				&form.plan,
				review.clone(),
				form.answering.clone(),
			);
			entity.with_child(OnSpawn::insert(view.view()));
		}
		entity.insert(Self {
			drawn: review,
			..form
		});
		Ok(())
	}

	/// Observer: a form of a live [`DecisionForm`] submitted, answered as the
	/// same form posted to [`AnswerReview`] is, then drawn again.
	pub(crate) fn on_submit(ev: On<Submit>, mut commands: Commands) {
		let form = ev.form;
		let values = ev.values.clone();
		commands.queue(move |world: &mut World| -> Result {
			let mut entity = form;
			while world.get::<Self>(entity).is_none() {
				let Some(parent) = world.get::<ChildOf>(entity) else {
					return Ok(());
				};
				entity = parent.parent();
			}
			let held =
				world.get::<Self>(entity).cloned().unwrap_or_else(|| {
					unreachable!("the ancestor found holds a `DecisionForm`")
				});
			if held.answering != Answering::Live {
				return Ok(());
			}
			Answer::from_values(&values)?.write(world, &held.factory)?;
			Self::refresh(world, entity)
		});
	}
}

/// Draw each live [`DecisionForm`] whose review changed, ie in an editor or
/// by a sync.
pub(crate) fn refresh_decisions(world: &mut World) {
	let forms = world
		.query::<(Entity, &DecisionForm)>()
		.iter(world)
		.filter(|(_, form)| form.answering == Answering::Live)
		.map(|(entity, _)| entity)
		.collect::<Vec<_>>();
	for form in forms {
		if let Err(err) = DecisionForm::refresh(world, form) {
			warn!("a review's decisions were not read: {err}");
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	const SUMMARY: &str = r#"# A

## Decisions

1. **How do we store it?** The design has it lacking. (mechanical)
	- Why it is asked.
	- a) **Taken**: rows,
		which a phone reads.
	- b) A file.

	Stores.
2. Which word, given `a.b`? Design.
	- a) runner
	- b) session
3. A note offering nothing.

## Exceptions

4. Not a decision.
	- a) not an option
"#;

	#[beet_core::test]
	fn parses_the_decisions() {
		let decisions = Decision::parse_all(SUMMARY);
		decisions
			.iter()
			.map(|decision| (decision.number, decision.size))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				(1, Some(DecisionSize::Mechanical)),
				(2, Some(DecisionSize::Design)),
			]);
		decisions[0]
			.question
			.as_str()
			.xpect_contains("Why it is asked.")
			.xpect_contains("Stores.");
		decisions[0].options.clone().xpect_eq(vec![
			DecisionOption {
				letter: 'a',
				text: "**Taken**: rows,\nwhich a phone reads.".into(),
				taken: true,
			},
			DecisionOption {
				letter: 'b',
				text: "A file.".into(),
				taken: false,
			},
		]);
		Decision::parse_all("# A\n\n## Decisions\n\nNone.\n").xpect_empty();
		// a word of the prose is no size
		DecisionSize::of("The design has it lacking.").xpect_none();
	}

	/// An answer is its decision's line, written over a blank or an earlier
	/// answer or added in order, the rest of the reply kept.
	#[beet_core::test]
	fn writes_an_answer() {
		let template =
			"# Reply\n\nhello\n\n## Decisions\n\n1. \n2. \n\n## Approval\n\n";
		let reply = Decision::write_answer(template, 2, 'b', None);
		reply.as_str().xpect_eq(
			"# Reply\n\nhello\n\n## Decisions\n\n1. \n2. b)\n\n## Approval\n\n",
		);
		let decisions = Decision::parse_all(SUMMARY);
		decisions[1].answer(&reply).xpect_eq(Some('b'));
		decisions[0].answer(&reply).xpect_none();
		Decision::write_answer(&reply, 2, 'a', Some("and\nrename it"))
			.xpect_contains("2. a) and rename it\n\n## Approval");
		// no template, answered out of order
		let reply = Decision::write_answer("# Reply\n", 2, 'a', None);
		Decision::write_answer(&reply, 1, 'b', None)
			.xpect_eq("# Reply\n\n## Decisions\n\n1. b)\n2. a)\n");
		Decision::write_answer("## Decisions\n## Approval\n", 1, 'a', None)
			.xpect_eq("## Decisions\n\n1. a)\n\n## Approval\n");
	}

	/// A review is answered into its draft and submitted once.
	#[beet_core::test]
	fn answers_and_submits() {
		let temp = TempDir::new().unwrap();
		let factory = Path::new(temp.path().as_ref() as &str).to_path_buf();
		let folder = factory.join("plans/started/chat/reviews/1-words");
		fs_ext::create_dir_all(&folder).unwrap();
		OpenReview::find(&factory, "chat").unwrap().xpect_none();
		fs_ext::write(folder.join("1-summary.md"), SUMMARY).unwrap();
		fs_ext::write(folder.join("concept-diff.md"), "a diff").unwrap();
		let review = OpenReview::find(&factory, "chat").unwrap().unwrap();
		review.name().xpect_eq("1-words");
		review.submit().xpect_err();
		review.answer(1, 'c', None).xpect_err();
		review.answer(4, 'a', None).xpect_err();
		review.answer(1, 'b', None).unwrap();
		let review = OpenReview::find(&factory, "chat").unwrap().unwrap();
		review.is_answered().xpect_true();
		review.decisions[0]
			.answer(&review.reply)
			.xpect_eq(Some('b'));
		review.submit().unwrap();
		fs_ext::read_to_string(folder.join("2-reply.md"))
			.unwrap()
			.xpect_contains("1. b)");
		OpenReview::find(&factory, "chat").unwrap().xpect_none();
		// submitted since it was drawn
		review.answer(1, 'a', None).xpect_err();
	}
}
