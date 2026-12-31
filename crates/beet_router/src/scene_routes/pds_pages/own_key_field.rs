//! The form that makes a key of a person's own.
use super::pds_visitor::*;
use super::widgets::*;
use beet_core::prelude::*;
use beet_ui::prelude::*;

/// The form naming a new key, made by the browser it is open in, which
/// shows its private half to the person and sends the public one alone.
pub(super) fn own_key_form(
	visitor: &PdsVisitor,
	whose: &str,
) -> impl Bundle + use<> {
	const SCRIPT: &str = include_str!("./own_key.js");
	let key = PdsField::new("Its public half", "key")
		.with_value(visitor.field("key"))
		.with_help(
			"Filled in as you make one here, or paste the `did:key` of one \
			 you made elsewhere.",
		)
		.render();
	let code = PdsField::code().render();
	let whose = format!("The key of {whose}, keep it as you would a passport");
	rsx! {
		<form method="post" action=PdsVisitor::ACCOUNT>
			<input type="hidden" name="do" value="key"/>
			<button
				type="button"
				{Classes::new([classes::BTN, classes::BTN_TONAL])}
				{Attribute::bundle("data-own-key", "")}
				{Attribute::bundle("hidden", "")}
			>"Make a key on this device"</button>
			<div
				{Attribute::bundle("data-own-key-kept", "")}
				{Attribute::bundle("hidden", "")}
			>
				<label>
					"Your key"
					<textarea
						{Classes::new([classes::INPUT, classes::INPUT_OUTLINED])}
						{Attribute::bundle("readonly", "")}
						{Attribute::bundle("data-whose", whose)}
					></textarea>
				</label>
				<p>"Keep it somewhere that is neither this device alone nor this host: a password manager, or paper in a drawer. It was never sent anywhere and is not shown again. "
					<a download="account-key.txt">"Save it as a file"</a></p>
			</div>
			{key}
			{code}
			<Button variant=ButtonVariant::Filled>"I have kept it, use it"</Button>
		</form>
		<script {VouchedScript::new(SCRIPT)}>{SCRIPT}</script>
	}
}
