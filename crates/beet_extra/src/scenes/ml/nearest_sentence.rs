//! The data form of the `hello_ml` sentence-similarity demo: a markup agent that,
//! once its [`Bert`] model loads, logs the child [`Sentence`] closest to its prompt.
use crate::beet::prelude::*;
use crate::components::OnLogMessage;
use beet_core::prelude::*;

/// A sentence-matching agent: a prompt [`Sentence`] plus a [`BertHandle`] over the
/// [`Bert`] model in the package store's `model` directory, eg
/// `<NearestSentenceAgent prompt="please kill the baddies"><SentenceOption text="heal"/>
/// <SentenceOption text="attack"/></NearestSentenceAgent>`. The candidate sentences
/// are children (via `<slot/>`); the model loads through [`StoreAsset`], so `Ready`
/// waits for it, and [`RunOnReady`] then fires [`choose_nearest`] once, which logs the
/// winning [`Sentence`] and exits.
#[template(system)]
pub fn NearestSentenceAgent(
	#[prop] prompt: String,
	/// The model's directory in the package store, seeded once by `Bert::seed`.
	#[prop(default = String::from(DEFAULT_MODEL))]
	model: String,
	berts: Res<Assets<Bert>>,
) -> impl Bundle {
	let bert = berts.reserve_handle();
	rsx! {
		<span {(
			Sentence::new(prompt),
			BertHandle(bert.clone()),
			StoreAsset::on_spawn(bert, Bert::loader(model)),
			RunOnReady,
			Action::<(), Outcome>::new_system(choose_nearest),
		)}><slot/></span>
	}
}

/// The model directory the ml examples read, relative to their package store.
pub(crate) const DEFAULT_MODEL: &str = "minilm";

/// A candidate sentence child for a [`NearestSentenceAgent`], eg
/// `<SentenceOption text="attack"/>`: a [`Sentence`] authored as a named prop.
#[template]
pub fn SentenceOption(#[prop] text: String) -> impl Bundle {
	Sentence::new(text)
}

/// The user-driven variant of [`NearestSentenceAgent`], the data form of the
/// `hello_ml_chat` demo: instead of matching once on load, it re-matches every
/// time the user submits a sentence in the terminal. A [`TriggerWithUserSentence`]
/// overwrites the agent's prompt [`Sentence`] with the typed text and calls
/// [`chat_nearest_sentence`], which logs the closest child [`Sentence`] back to the
/// terminal. Candidate sentences are children (via `<slot/>`); the model loads from
/// the package store's `model` directory through [`StoreAsset`].
#[template(system)]
pub fn ChatSentenceAgent(
	/// The model's directory in the package store, seeded once by `Bert::seed`.
	#[prop(default = String::from(DEFAULT_MODEL))]
	model: String,
	berts: Res<Assets<Bert>>,
) -> impl Bundle {
	let bert = berts.reserve_handle();
	rsx! {
		<span {(
			TriggerWithUserSentence,
			BertHandle(bert.clone()),
			StoreAsset::on_spawn(bert, Bert::loader(model)),
			Action::<(), Outcome>::new_system(chat_nearest_sentence),
		)}><slot/></span>
	}
}

/// Action: on each user sentence, match the agent's prompt [`Sentence`] against its
/// descendant candidate [`Sentence`]s and log the winner to the terminal. The
/// runtime form of `hello_ml_chat`'s chooser; soft-fails while the [`Bert`] model
/// streams in so an early keypress does not panic the runtime. The model is
/// loaded eagerly (not deferred-gated like the load path) because the action
/// is user-triggered, so the soft-fail covers a keypress before the asset settles.
fn chat_nearest_sentence(
	cx: In<ActionContext>,
	mut berts: ResMut<Assets<Bert>>,
	mut log: MessageWriter<OnLogMessage>,
	children: Query<&Children>,
	sentences: Query<&Sentence>,
	query: Query<(&Sentence, &BertHandle)>,
) -> Result<Outcome> {
	let agent = cx.caller.id();
	let (prompt, bert) = query.get(agent)?;
	let Some(mut bert) = berts.get_mut(&bert.0) else {
		warn!("Bert asset not yet loaded, ignoring user sentence");
		return Ok(Outcome::FAIL);
	};
	let text = closest_descendant_sentence(
		agent, &prompt.0, &mut bert, &children, &sentences,
	)?;
	log.write(OnLogMessage::new(format!("Agent: {text}")).and_log());
	Ok(Outcome::PASS)
}

/// Action: once the agent's [`Bert`] finishes loading (via [`RunOnReady`], so the
/// deferred-load path guarantees the model is ready), match the prompt against the
/// child [`Sentence`]s, log the winner, and exit. The runtime form of `hello_ml`'s
/// chooser, replacing the per-frame `choose_nearest_on_load` poll: a one-shot run on
/// `Ready` rather than a loop that waited for `berts.get_mut` each frame.
fn choose_nearest(
	cx: In<ActionContext>,
	mut berts: ResMut<Assets<Bert>>,
	mut exit: MessageWriter<AppExit>,
	children: Query<&Children>,
	sentences: Query<&Sentence>,
	query: Query<(&Sentence, &BertHandle)>,
) -> Result<Outcome> {
	let agent = cx.caller.id();
	let (prompt, bert_handle) = query.get(agent)?;
	// the store load parks `Ready`, so the asset is in by the time `RunOnReady` fires.
	let mut bert = berts
		.get_mut(&bert_handle.0)
		.ok_or_else(|| bevyhow!("Bert asset not loaded on RunOnReady"))?;
	let text = closest_descendant_sentence(
		agent, &prompt.0, &mut bert, &children, &sentences,
	)?;
	info!("NearestSentence chose: \"{text}\" for \"{}\"", prompt.0);
	// the demo runs one inference; exit cleanly once it has logged.
	exit.write(AppExit::Success);
	Ok(Outcome::PASS)
}

/// Match `prompt` against the candidate [`Sentence`]s in `agent`'s descendants and
/// return the winner's text. The `<slot/>` nests the candidates below the agent, so
/// the search walks all descendants (not just direct children). Shared by the load
/// ([`choose_nearest`]) and chat ([`chat_nearest_sentence`]) choosers.
fn closest_descendant_sentence(
	agent: Entity,
	prompt: &str,
	bert: &mut Bert,
	children: &Query<&Children>,
	sentences: &Query<&Sentence>,
) -> Result<String> {
	let candidates = children
		.iter_descendants(agent)
		.filter(|entity| sentences.contains(*entity))
		.collect::<Vec<_>>();
	if candidates.is_empty() {
		bevybail!("no candidate sentences to choose from");
	}
	let chosen = bert.closest_sentence_entity(
		prompt.to_string(),
		candidates,
		sentences,
	)?;
	sentences
		.get(chosen)
		.map(|sentence| sentence.0.to_string())
		.unwrap_or_default()
		.xok()
}
