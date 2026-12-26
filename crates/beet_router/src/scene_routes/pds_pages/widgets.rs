//! What the pages are made of.
use super::pds_visitor::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// The class of a page, which holds its column in the middle.
pub(super) const PDS_MAIN: ClassName = ClassName::new_static("pds-main");
/// The class of a page's one column.
pub(super) const PDS_PAGE: ClassName = ClassName::new_static("pds-page");

/// How the pages are laid out: a column narrow enough to read, its sections
/// apart and its fields as wide as it is.
pub(crate) fn pds_page_rules() -> Vec<Rule> {
	let within = |tag: &'static str| {
		Rule::new().with_selector(Selector::descendant(
			Selector::class(PDS_PAGE),
			Selector::tag(tag),
		))
	};
	let column = |rule: Rule, gap: f32| {
		rule.with_value(style::properties::DisplayProp, style::Display::Flex)
			.with_value(
				style::properties::FlexDirectionProp,
				style::Direction::Vertical,
			)
			.with_value(style::properties::RowGapProp, style::Length::Rem(gap))
	};
	let width = |rule: Rule| {
		rule.with_value(style::properties::Width, style::Length::Percent(100.))
	};
	vec![
		Rule::new()
			.with_selector(Selector::class(PDS_MAIN))
			.with_value(style::properties::DisplayProp, style::Display::Flex)
			.with_value(
				style::properties::JustifyContentProp,
				style::JustifyContent::Center,
			),
		column(
			width(Rule::new().with_selector(Selector::class(PDS_PAGE))),
			1.25,
		)
		.with_value(style::properties::MaxWidth, style::Length::Rem(36.))
		.with_value(
			style::properties::Padding,
			style::Spacing::all(style::Length::Rem(1.5)),
		),
		column(within("section"), 1.),
		column(within("details"), 1.),
		width(within("input")),
		width(within("textarea")),
	]
	.into_iter()
	// spaced by the columns alone
	.chain(["h1", "h2", "p", "ul"].map(|tag| {
		within(tag)
			.with_value(style::properties::MarginProp, style::Spacing::DEFAULT)
	}))
	.collect()
}

/// One field of a form, its label above it.
#[derive(Clone)]
pub(super) struct PdsField {
	label: SmolStr,
	name: &'static str,
	kind: &'static str,
	autocomplete: &'static str,
	value: Option<String>,
	help: Option<String>,
	optional: bool,
}

impl PdsField {
	pub fn new(label: impl Into<SmolStr>, name: &'static str) -> Self {
		Self {
			label: label.into(),
			name,
			kind: "text",
			autocomplete: "off",
			value: None,
			help: None,
			optional: false,
		}
	}

	pub fn password(
		label: impl Into<SmolStr>,
		name: &'static str,
		autocomplete: &'static str,
	) -> Self {
		Self {
			kind: "password",
			..Self::new(label, name).with_autocomplete(autocomplete)
		}
	}

	pub fn email(visitor: &PdsVisitor) -> Self {
		Self {
			kind: "email",
			value: visitor.field("email").map(str::to_string),
			..Self::new("Email address", "email").with_autocomplete("email")
		}
	}

	pub fn code() -> Self {
		Self::new("The code you were sent", "code")
			.with_autocomplete("one-time-code")
	}

	pub fn new_password() -> Self {
		Self::password("New password", "password", "new-password").with_help(
			format!(
				"At least {} characters. A few unrelated words are easy to \
				 remember and hard to guess.",
				PasswordVerifier::MIN_LEN
			),
		)
	}

	/// The handle of an account to be made, `help` saying what it is.
	pub fn new_handle(visitor: &PdsVisitor, help: &str) -> Self {
		let domains = visitor
			.host
			.options()
			.handle_domains
			.iter()
			.map(|domain| format!(".{domain}"))
			.collect::<Vec<_>>()
			.join(" or ");
		Self::new("Handle", "handle")
			.with_value(visitor.field("handle"))
			.with_help(format!("{help} It ends in {domains}."))
	}

	pub fn with_autocomplete(mut self, autocomplete: &'static str) -> Self {
		self.autocomplete = autocomplete;
		self
	}

	pub fn with_value(mut self, value: Option<&str>) -> Self {
		self.value = value.map(str::to_string);
		self
	}

	pub fn with_help(mut self, help: impl Into<String>) -> Self {
		self.help = Some(help.into());
		self
	}

	pub fn render(self) -> impl Bundle {
		let help = self.help.map(|help| {
			rsx! { <small>{help}</small> }
		});
		rsx! {
			<label>
				{self.label.to_string()}
				<input
					{Classes::new([classes::INPUT, classes::INPUT_OUTLINED])}
					name={self.name}
					type={self.kind}
					autocomplete={self.autocomplete}
					{Attribute::bundle("autocapitalize", "none")}
					{Attribute::bundle("spellcheck", "false")}
					{Attribute::bundle_option("value", self.value)}
					{Attribute::bundle_option("required", (!self.optional).then_some(""))}
				/>
				{help}
			</label>
		}
	}
}

/// A form of `fields` to the page at `path`, doing `act`.
pub(super) fn form(
	path: &str,
	act: &'static str,
	hidden: &[(&'static str, Option<&str>)],
	fields: Vec<PdsField>,
	button: (&'static str, ButtonVariant),
) -> impl Bundle + use<> {
	let hidden = hidden
		.iter()
		.chain([&("do", Some(act))])
		.filter_map(|(name, value)| {
			let value = value.as_ref()?.to_string();
			rsx! { <input type="hidden" name=*name value=value/> }.xsome()
		})
		.collect::<Vec<_>>();
	let fields = fields.into_iter().map(PdsField::render).collect::<Vec<_>>();
	let (words, variant) = button;
	let action = path.to_string();
	rsx! {
		<form method="post" action=action>
			{hidden}
			{fields}
			<Button variant=variant>{words}</Button>
		</form>
	}
}

/// What happened, above everything else on the page.
pub(super) fn notice(notice: &PdsNotice) -> Option<impl Bundle + use<>> {
	if notice.text.is_empty() {
		return None;
	}
	let (role, class) = match notice.failed {
		true => ("alert", classes::ERROR_BOX),
		false => ("status", classes::CARD_OUTLINED),
	};
	let text = notice.text.clone();
	let secret = notice.secret.clone().map(|secret| {
		rsx! { <p><code>{secret}</code></p> }
	});
	rsx! {
		<div {Classes::new([class])} role=role>
			<p>{text}</p>
			{secret}
		</div>
	}
	.xsome()
}

/// The form that signs a person in, `name` whom an app expects.
pub(super) fn sign_in_form(
	visitor: &PdsVisitor,
	path: &str,
	name: Option<&str>,
) -> Result<impl Bundle + use<>> {
	let form = form(
		path,
		"sign-in",
		&[("request_uri", visitor.request_uri())],
		vec![
			PdsField::new("Handle or email address", "name")
				.with_autocomplete("username")
				.with_value(visitor.field("name").or(name)),
			PdsField {
				// one signed in to as another account has none
				optional: visitor.visit.is_some(),
				..PdsField::password("Password", "password", "current-password")
			},
		],
		("Sign in", ButtonVariant::Filled),
	);
	let create = visitor.link(PdsVisitor::CREATE)?;
	let reset = visitor.link(PdsVisitor::RESET)?;
	rsx! {
		{form}
		<p><a href=create>"Create an account"</a></p>
		<p><a href=reset>"Forgot your password?"</a></p>
	}
	.xok()
}

/// The way to found a group, on a host of them.
pub(super) fn group_link(
	visitor: &PdsVisitor,
) -> Result<Option<impl Bundle + use<>>> {
	if visitor.host.options().groups.is_none() {
		return Ok(None);
	}
	let link = visitor.link(PdsVisitor::GROUP)?;
	rsx! { <p><a href=link>"Make a group"</a></p> }
		.xsome()
		.xok()
}

/// The forms that sign a person in to act as a group, on the page at `path`:
/// one for whoever has an account here, one for whoever has theirs elsewhere.
pub(super) fn member_forms(
	visitor: &PdsVisitor,
	path: &str,
) -> impl Bundle + use<> {
	let hidden = [
		("request_uri", visitor.request_uri()),
		("group", visitor.field("group")),
	];
	let host = visitor.host.name().to_string();
	let here = form(
		path,
		"sign-in",
		&hidden,
		vec![
			PdsField::new("Your handle or email address", "name")
				.with_autocomplete("username")
				.with_value(visitor.field("name")),
			PdsField::password("Password", "password", "current-password"),
		],
		("Sign in", ButtonVariant::Filled),
	);
	let elsewhere = member_elsewhere(visitor, path);
	rsx! {
		<section>
			<h2>"Your account is kept by "{host}</h2>
			{here}
		</section>
		{elsewhere}
	}
}

/// The form that has a member whose account is kept elsewhere show who they
/// are there, and come back to the page at `path`.
pub(super) fn member_elsewhere(
	visitor: &PdsVisitor,
	path: &str,
) -> impl Bundle + use<> {
	let elsewhere = form(
		path,
		PdsVisitor::ELSEWHERE,
		&[
			("request_uri", visitor.request_uri()),
			("group", visitor.field("group")),
		],
		vec![
			PdsField::new("Your handle", "person")
				.with_autocomplete("username")
				.with_value(visitor.field("person"))
				.with_help(
					"You sign in at your own host and come back here, which is \
					 told who you are and nothing else.",
				),
		],
		("Continue at my host", ButtonVariant::Outlined),
	);
	rsx! {
		<section>
			<h2>"Your account is kept by another host"</h2>
			{elsewhere}
		</section>
	}
}
