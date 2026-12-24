//! `{AskChoice}`: an agent putting a choice to the actors of its thread.
use crate::prelude::*;
use beet_core::prelude::*;

/// An agent's tool putting a choice to the actors of its thread, `ask-choice`,
/// answering the option chosen, the words defined in the
/// [`table`](crate::table) module docs, "Choices".
///
/// ```bsx
/// <CreateActor name="Coach" kind="Agent" {ModelStreamer{provider:OpenAi}}>
/// 	<Router><Route path="ask-choice" {AskChoice}/></Router>
/// </CreateActor>
/// ```
///
/// Each option is its own label, so the answer is the label chosen. Any
/// window answers, and a surface draws the options to click, ie an editor
/// over ACP (the `acp` module docs, "Choices").
#[action(exchange)]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn AskChoice(cx: ActionContext<AskChoiceProps>) -> Result<String> {
	let AskChoiceProps { question, options } = cx.input;
	Choice::new(
		question,
		options
			.into_iter()
			.map(|label| ChoiceOption::new(label.clone(), label)),
	)
	.put(&cx.caller, None)
	.await?
	.to_string()
	.xok()
}

/// The arguments of an [`AskChoice`] call.
#[derive(Debug, Clone, Reflect, Serialize, Deserialize)]
pub struct AskChoiceProps {
	/// The question to put, in a sentence.
	pub question: String,
	/// The options to choose between, each a short distinct label.
	pub options: Vec<String>,
}
