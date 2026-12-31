//! Choices: a question put to the actors of a thread with the options it
//! allows ([`Choice`]), and the option one of them chose ([`Chosen`]).
//!
//! Both are logs, so a model reads nothing of them and neither takes the
//! last word: an actor waiting on a choice is still taking its turn, and the
//! actor answering it posts no word that would pass its own. Whoever asks
//! reads the answer from the records, so any window answers, a terminal's
//! composer, an editor over ACP or a page, and the first answer stands.
//!
//! A permission is a choice about a tool call, its subject the call, each
//! option carrying the [`Consent`] it gives ([`AskPermission`]). A consent
//! given always stands for every later call of the same tool in the thread
//! ([`ThreadRecords::standing_consent`]), so a thread is asked once, unless
//! the tool asks each time.
use crate::prelude::*;
use beet_core::prelude::*;

/// The log of a choice put to the actors of a thread, authored by whoever
/// asks, its subject the post it is about, ie the tool call a permission
/// gates. Answered by a [`Chosen`] whose subject is this post.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Serialize,
	Deserialize,
	Reflect,
	Component,
	LexiconDef,
)]
#[reflect(Default, Serialize, Deserialize, Component, LexiconDef)]
pub struct Choice {
	/// What is asked, in a sentence.
	pub question: String,
	/// What it is about in full, shown beneath the question, ie the order a
	/// refund names.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub details: Option<String>,
	/// The options it allows, in the order they are shown.
	pub options: Vec<ChoiceOption>,
}

impl PostContent for Choice {}

/// One option of a [`Choice`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[reflect(Serialize, Deserialize)]
pub struct ChoiceOption {
	/// The option's id, unique in its choice, which a [`Chosen`] names.
	pub id: SmolStr,
	/// What the actor choosing reads.
	pub label: String,
	/// What choosing it says of the call a permission gates, `None` for an
	/// option of any other choice.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub consent: Option<Consent>,
}

impl ChoiceOption {
	/// An option `id` read as `label`.
	pub fn new(id: impl Into<SmolStr>, label: impl Into<String>) -> Self {
		Self {
			id: id.into(),
			label: label.into(),
			consent: None,
		}
	}

	/// The option of a permission giving `consent`, its id the consent's.
	pub fn consenting(consent: Consent) -> Self {
		Self {
			id: consent.as_str().into(),
			label: consent.label().into(),
			consent: Some(consent),
		}
	}
}

/// What choosing an option of a permission says of the tool call it gates.
#[derive(
	Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Reflect,
)]
#[reflect(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Consent {
	/// Run this call.
	AllowOnce,
	/// Run this call and every later call of its tool in the thread.
	AllowAlways,
	/// Refuse this call.
	RejectOnce,
	/// Refuse this call and every later call of its tool in the thread.
	RejectAlways,
}

impl Consent {
	/// Every consent, in the order a permission offers them.
	pub const ALL: [Self; 4] = [
		Self::AllowOnce,
		Self::AllowAlways,
		Self::RejectOnce,
		Self::RejectAlways,
	];
	/// Every consent standing for no later call.
	pub const ONCE: [Self; 2] = [Self::AllowOnce, Self::RejectOnce];

	/// The consent's written name, ie `allow_once`.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::AllowOnce => "allow_once",
			Self::AllowAlways => "allow_always",
			Self::RejectOnce => "reject_once",
			Self::RejectAlways => "reject_always",
		}
	}

	/// What the actor choosing reads.
	pub fn label(&self) -> &'static str {
		match self {
			Self::AllowOnce => "Allow",
			Self::AllowAlways => "Always allow",
			Self::RejectOnce => "Reject",
			Self::RejectAlways => "Always reject",
		}
	}

	/// Whether the call runs.
	pub fn allows(&self) -> bool {
		matches!(self, Self::AllowOnce | Self::AllowAlways)
	}

	/// Whether it stands for every later call of the same tool.
	pub fn always(&self) -> bool {
		matches!(self, Self::AllowAlways | Self::RejectAlways)
	}
}

impl From<Consent> for Chosen {
	fn from(consent: Consent) -> Self {
		Self {
			option: consent.as_str().into(),
		}
	}
}

/// The log of an option chosen, authored by the actor choosing, or by the
/// one asking where nobody did, its subject the [`Choice`].
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Serialize,
	Deserialize,
	Reflect,
	Component,
	LexiconDef,
)]
#[reflect(Default, Serialize, Deserialize, Component, LexiconDef)]
pub struct Chosen {
	/// The id of the option chosen.
	pub option: SmolStr,
}

impl PostContent for Chosen {}

impl Choice {
	/// A choice asking `question` between `options`.
	pub fn new(
		question: impl Into<String>,
		options: impl IntoIterator<Item = ChoiceOption>,
	) -> Self {
		Self {
			question: question.into(),
			details: None,
			options: options.into_iter().collect(),
		}
	}

	/// The permission to run the call of `tool`, offering `consents`.
	pub fn permission(
		tool: &str,
		consents: impl IntoIterator<Item = Consent>,
	) -> Self {
		Self::new(
			format!("Allow {tool}?"),
			consents.into_iter().map(ChoiceOption::consenting),
		)
	}

	/// The option `id`, if this choice allows it.
	pub fn option(&self, id: &str) -> Option<&ChoiceOption> {
		self.options.iter().find(|option| option.id == id)
	}

	/// The answer refusing this permission where nobody chose, the option
	/// rejecting this one call where it offers one.
	pub fn refusal(&self) -> Chosen {
		[Consent::RejectOnce, Consent::RejectAlways]
			.into_iter()
			.find_map(|consent| {
				self.options
					.iter()
					.find(|option| option.consent == Some(consent))
			})
			.map(|option| Chosen {
				option: option.id.clone(),
			})
			.unwrap_or_else(|| Consent::RejectOnce.into())
	}

	/// Whether every option carries a [`Consent`], ie a permission.
	pub fn is_permission(&self) -> bool {
		!self.options.is_empty()
			&& self.options.iter().all(|option| option.consent.is_some())
	}

	/// The post putting this choice, by `author` on `thread`, about
	/// `subject`.
	///
	/// ## Errors
	///
	/// Errors when two options share an id, or none is offered.
	pub fn into_post(
		self,
		author: ActorId,
		thread: ThreadId,
		subject: Option<PostId>,
	) -> Result<LoadedPost> {
		if self.options.is_empty() {
			bevybail!("the choice `{}` offers no option", self.question);
		}
		let mut ids = HashSet::<&SmolStr>::default();
		if let Some(twice) =
			self.options.iter().find(|option| !ids.insert(&option.id))
		{
			bevybail!(
				"the choice `{}` offers the option `{}` twice",
				self.question,
				twice.id
			);
		}
		let post = LoadedPost::new_log(author, thread, &self)?;
		match subject {
			Some(subject) => post.with_subject(subject),
			None => post,
		}
		.xok()
	}
}

impl Chosen {
	/// The post choosing `option` of the choice `choice`, by `author` on
	/// `thread`.
	pub fn into_post(
		self,
		author: ActorId,
		thread: ThreadId,
		choice: PostId,
	) -> Result<LoadedPost> {
		LoadedPost::new_log(author, thread, &self)?
			.with_subject(choice)
			.xok()
	}
}

impl ThreadRecords {
	/// The option chosen of the choice `choice`, the first answer standing.
	pub fn chosen(&self, choice: PostId) -> Option<SmolStr> {
		self.posts()
			.iter()
			.filter(|post| post.subject() == Some(choice))
			.find_map(|post| post.content::<Chosen>())
			.map(|chosen| chosen.option)
	}

	/// The consent given to the call `call` itself, by an answer to a
	/// permission about it.
	pub fn consent_to(&self, call: PostId) -> Option<Consent> {
		self.posts()
			.iter()
			.filter(|post| post.subject() == Some(call))
			.find_map(|post| {
				post.content::<Choice>()?
					.option(&self.chosen(post.id())?)?
					.consent
			})
	}

	/// The consent given always for the calls of `tool`, the newest standing,
	/// `None` when nobody gave one: a permission's [`Consent::AllowAlways`]
	/// or [`Consent::RejectAlways`] answers every later call of the same tool
	/// in the thread.
	pub fn standing_consent(&self, tool: &str) -> Option<Consent> {
		self.posts().iter().rev().find_map(|post| {
			let chosen = post.content::<Chosen>()?;
			let choice = self.post(post.subject()?)?;
			let consent = choice
				.content::<Choice>()?
				.option(&chosen.option)?
				.consent
				.filter(Consent::always)?;
			// the call the permission gated, by name
			match self.post(choice.subject()?)?.as_agent_post()? {
				AgentPost::FunctionCall(call) if call.name() == tool => {
					consent.xsome()
				}
				_ => None,
			}
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A choice reads back with its options, and its answer is the first
	/// option chosen.
	#[beet_core::test]
	fn first_answer_stands() {
		let thread = ThreadId::now();
		let choice = Choice::new("Which?", [
			ChoiceOption::new("a", "Apples"),
			ChoiceOption::new("b", "Beets"),
		]);
		let asked = choice
			.clone()
			.into_post(actor_id!("agent"), thread, None)
			.unwrap();
		asked.is_log().xpect_true();
		asked.content::<Choice>().xpect_eq(Some(choice));
		let mut records = ThreadRecords::new();
		records.upsert_post(asked.clone());
		records.chosen(asked.id()).xpect_none();
		for option in ["b", "a"] {
			records.upsert_post(
				Chosen {
					option: option.into(),
				}
				.into_post(ActorId::USER, thread, asked.id())
				.unwrap(),
			);
		}
		records.chosen(asked.id()).xpect_eq(Some("b".into()));
	}

	/// A choice offering one id twice, or nothing, is refused.
	#[beet_core::test]
	fn refuses_ambiguous_options() {
		let thread = ThreadId::now();
		Choice::new("Which?", [
			ChoiceOption::new("a", "Apples"),
			ChoiceOption::new("a", "Avocados"),
		])
		.into_post(ActorId::USER, thread, None)
		.unwrap_err()
		.to_string()
		.xpect_contains("offers the option `a` twice");
		Choice::new("Which?", [])
			.into_post(ActorId::USER, thread, None)
			.unwrap_err()
			.to_string()
			.xpect_contains("offers no option");
	}

	/// An always consent stands for later calls of its tool alone, and a
	/// once consent for none.
	#[beet_core::test]
	fn always_consent_stands_for_its_tool() {
		let thread = ThreadId::now();
		let agent = actor_id!("agent");
		let mut records = ThreadRecords::new();
		let answer = |records: &mut ThreadRecords, tool: &str, consent| {
			let call = AgentPost::new_function_call(
				agent.clone(),
				thread,
				tool,
				"c1",
				"{}",
				PostStatus::Completed,
			);
			let asked = Choice::permission(tool, Consent::ALL)
				.into_post(agent.clone(), thread, Some(call.id()))
				.unwrap();
			let chosen = Chosen {
				option: Consent::as_str(&consent).into(),
			}
			.into_post(ActorId::USER, thread, asked.id())
			.unwrap();
			for post in [call, asked, chosen] {
				records.upsert_post(post);
			}
		};
		answer(&mut records, "write-text", Consent::AllowOnce);
		records.standing_consent("write-text").xpect_none();
		answer(&mut records, "write-text", Consent::AllowAlways);
		answer(&mut records, "remove-blob", Consent::RejectAlways);
		records
			.standing_consent("write-text")
			.xpect_eq(Some(Consent::AllowAlways));
		records
			.standing_consent("remove-blob")
			.xpect_eq(Some(Consent::RejectAlways));
		records.standing_consent("read-blob").xpect_none();
	}
}
