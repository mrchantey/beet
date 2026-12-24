//! An agent equipped with a calculator toolset, so the same request/response
//! routes that served a CLI or HTTP calculator become an agent's tools.
//!
//! ```bsx
//! <RepeatWhileFunctionCallOutput {RunThread}>
//!   <Thread {Sequence}>
//!     <CreateActor name="System" kind="System">
//!       <CreatePost text="You are great at using a calculator.."/>
//!     </CreateActor>
//!     <CreateActor name="Agent" kind="Agent" {ModelStreamer{provider:Ollama, size:Large}}>
//!       <Router><CalculatorToolset/></Router>
//!     </CreateActor>
//!   </Thread>
//! </RepeatWhileFunctionCallOutput>
//! ```
use beet_core::prelude::*;
use beet_router::prelude::*;

/// The two operands a calculator tool takes.
#[derive(Reflect, serde::Deserialize, serde::Serialize)]
struct BinaryOp {
	/// The first operand.
	a: f64,
	/// The second operand.
	b: f64,
}

/// Add two numbers.
#[action(exchange, pure)]
#[derive(Component, Reflect)]
#[reflect(Component)]
fn CalcAdd(cx: ActionContext<BinaryOp>) -> String { format!("{}", cx.a + cx.b) }

/// Subtract the second number from the first.
#[action(exchange, pure)]
#[derive(Component, Reflect)]
#[reflect(Component)]
fn CalcSubtract(cx: ActionContext<BinaryOp>) -> String {
	format!("{}", cx.a - cx.b)
}

/// Multiply two numbers.
#[action(exchange, pure)]
#[derive(Component, Reflect)]
#[reflect(Component)]
fn CalcMultiply(cx: ActionContext<BinaryOp>) -> String {
	format!("{}", cx.a * cx.b)
}

/// Divide the first number by the second.
#[action(exchange, pure)]
#[derive(Component, Reflect)]
#[reflect(Component)]
fn CalcDivide(cx: ActionContext<BinaryOp>) -> String {
	format!("{}", cx.a / cx.b)
}

/// `<CalculatorToolset/>` — equips an agent with the four calculator tools,
/// authored in the agent's own [`Router`], whose routes are its tools.
#[template]
pub fn CalculatorToolset() -> impl Bundle {
	children![
		route::new("add", CalcAdd),
		route::new("subtract", CalcSubtract),
		route::new("multiply", CalcMultiply),
		route::new("divide", CalcDivide)
	]
}

/// Registers the calculator toolset, so a thread
/// `main.bsx` declaring `<CalculatorToolset/>` resolves.
pub struct AgentExamplesPlugin;

impl Plugin for AgentExamplesPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<CalcAdd>()
			.register_type::<CalcSubtract>()
			.register_type::<CalcMultiply>()
			.register_type::<CalcDivide>()
			.install_types::<CalculatorToolset>();
	}
}
