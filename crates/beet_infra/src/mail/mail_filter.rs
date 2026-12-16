//! Server side mail rules: a mailbox's declared filters, rendered to the one
//! Sieve script provision installs on its account.
use beet_core::prelude::*;

/// One server side rule on a [`Mailbox`]: mail matching any condition is filed
/// into `folder`, optionally marked read.
///
/// Rendered by [`MailFilter::sieve`] into the account's one `beet` script, so
/// it applies at delivery whatever client reads the mailbox, and the folder is
/// created subscribed by provision before the script runs. Filters run in
/// declaration order and the first match wins.
///
/// ```
/// # use beet_infra::prelude::*;
/// let filter = MailFilter::new("Notifications")
/// 	.with_read(true)
/// 	.with_from(vec!["@github.com".into()]);
/// filter.validate().unwrap();
/// ```
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Get,
	SetWith,
	Serialize,
	Deserialize,
	Reflect,
)]
#[reflect(Default)]
#[serde(default)]
pub struct MailFilter {
	/// The folder matching mail is filed into, `/` nesting, ie
	/// `Notifications/GitHub`.
	folder: SmolStr,
	/// Mark matching mail read (`\Seen`) as it is filed.
	read: bool,
	/// Sender addresses: a full address matches exactly, `@example.com` the
	/// whole domain.
	from: Vec<SmolStr>,
	/// Recipient addresses, matched against the `To` and `Cc` headers and the
	/// envelope recipient, so an alias and a Bcc both match: a full address
	/// exactly, `@example.com` the whole domain.
	to: Vec<SmolStr>,
	/// Case-insensitive substrings of the subject.
	subject: Vec<SmolStr>,
}

impl MailFilter {
	/// The name of the one script provision installs per account.
	pub const SCRIPT_NAME: &'static str = "beet";

	/// A filter filing into `folder`, matching nothing until a condition is
	/// added.
	pub fn new(folder: impl Into<SmolStr>) -> Self {
		Self {
			folder: folder.into(),
			..default()
		}
	}

	/// The folder's path, one segment per level.
	pub fn folder_path(&self) -> Vec<&str> { self.folder.split('/').collect() }

	/// Reject a filter that could misfile or drop mail: no condition, an empty
	/// or untrimmed folder segment, Inbox as the folder, an empty condition
	/// (an empty substring matches everything), an address with no `@`, or a
	/// control character anywhere.
	pub fn validate(&self) -> Result {
		let all = || {
			core::iter::once(&self.folder)
				.chain(&self.from)
				.chain(&self.to)
				.chain(&self.subject)
		};
		if let Some(text) =
			all().find(|text| text.chars().any(char::is_control))
		{
			bevybail!("mail filter value {text:?} holds a control character");
		}
		if self.from.is_empty() && self.to.is_empty() && self.subject.is_empty()
		{
			bevybail!(
				"mail filter into '{}' has no condition, so it would file every message",
				self.folder
			);
		}
		if self
			.folder_path()
			.iter()
			.any(|segment| segment.is_empty() || segment.trim() != *segment)
		{
			bevybail!(
				"mail filter folder '{}' has an empty or space padded segment",
				self.folder
			);
		}
		if self.folder.eq_ignore_ascii_case("inbox") {
			bevybail!(
				"mail filter folder '{}' is the Inbox, where unfiltered mail already goes",
				self.folder
			);
		}
		if let Some(empty) = all().skip(1).find(|text| text.trim().is_empty()) {
			bevybail!(
				"mail filter into '{}' has an empty condition {empty:?}, which matches every message",
				self.folder
			);
		}
		if let Some(address) = self
			.from
			.iter()
			.chain(&self.to)
			.find(|address| !address.contains('@'))
		{
			bevybail!(
				"mail filter address '{address}' has no '@': write a full address or '@domain'"
			);
		}
		Ok(())
	}

	/// The account's script for `filters`, `None` when there are none: a
	/// header comment, a `require` of only the extensions used, then one
	/// `if anyof (..) { fileinto ..; stop; }` per filter in declaration order.
	///
	/// Files without `:create`, which creates an unsubscribed folder: provision
	/// creates each folder subscribed instead, and a folder deleted by hand
	/// delivers to Inbox until the next provision recreates it.
	pub fn sieve(filters: &[MailFilter]) -> Option<String> {
		if filters.is_empty() {
			return None;
		}
		let mut require = vec!["fileinto"];
		if filters.iter().any(|filter| !filter.to.is_empty()) {
			require.push("envelope");
		}
		if filters.iter().any(|filter| filter.read) {
			require.push("imap4flags");
		}
		require.sort();
		let mut script = format!(
			"# Rendered from this mailbox's declared filters and replaced on every\n\
			# provision: edit the declaration, not this script.\n\
			require {};\n",
			Self::string_list(require.iter().copied())
		);
		for filter in filters {
			script.push('\n');
			script.push_str(&filter.rule());
		}
		Some(script)
	}

	/// This filter's `if` block.
	fn rule(&self) -> String {
		let tests = Self::address_tests(&self.from, "address", "\"from\"")
			.into_iter()
			.chain(Self::address_tests(&self.to, "address", "[\"to\", \"cc\"]"))
			.chain(Self::address_tests(&self.to, "envelope", "\"to\""))
			.chain((!self.subject.is_empty()).then(|| {
				format!(
					"header :contains \"subject\" {}",
					Self::string_list(self.subject.iter().map(SmolStr::as_str))
				)
			}))
			.collect::<Vec<_>>();
		let flags = match self.read {
			true => format!(":flags {} ", Self::string("\\Seen")),
			false => String::new(),
		};
		format!(
			"if anyof (\n\t{}\n) {{\n\tfileinto {flags}{};\n\tstop;\n}}\n",
			tests.join(",\n\t"),
			Self::string(&self.folder)
		)
	}

	/// The `:all` test for full addresses and the `:domain` test for
	/// `@domain` entries, each present only when it has a value.
	fn address_tests(
		addresses: &[SmolStr],
		test: &str,
		headers: &str,
	) -> Vec<String> {
		let (domains, full) = addresses
			.iter()
			.partition::<Vec<_>, _>(|address| address.starts_with('@'));
		[
			(
				":all",
				full.iter().map(|address| address.as_str()).collect(),
			),
			(
				":domain",
				domains
					.iter()
					.map(|domain| domain.trim_start_matches('@'))
					.collect::<Vec<_>>(),
			),
		]
		.into_iter()
		.filter(|(_, values)| !values.is_empty())
		.map(|(part, values)| {
			format!(
				"{test} {part} :is {headers} {}",
				Self::string_list(values.into_iter())
			)
		})
		.collect()
	}

	/// A Sieve quoted string, escaping `\` and `"` (RFC 5228, 2.4.2).
	fn string(text: &str) -> String {
		format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
	}

	/// A Sieve string list, ie `["a", "b"]`.
	fn string_list<'a>(items: impl Iterator<Item = &'a str>) -> String {
		format!(
			"[{}]",
			items.map(Self::string).collect::<Vec<_>>().join(", ")
		)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn reports() -> MailFilter {
		MailFilter::new("Reports/Robots")
			.with_read(true)
			.with_from(vec![
				"noreply@example.com".into(),
				"@alerts.example.com".into(),
			])
			.with_to(vec!["robots@beetmash.com".into()])
			.with_subject(vec!["Daily digest".into()])
	}

	#[beet_core::test]
	fn renders_a_filter_to_sieve() {
		MailFilter::sieve(&[reports()]).unwrap().xpect_snapshot();
	}

	#[beet_core::test]
	fn escapes_sieve_strings() {
		MailFilter::string(r#"a "quoted" \ path"#)
			.xpect_eq(r#""a \"quoted\" \\ path""#);
		MailFilter::sieve(&[MailFilter::new("Odd \"Folder\"")
			.with_subject(vec!["back\\slash".into()])])
		.unwrap()
		.xpect_contains(r#"fileinto "Odd \"Folder\"";"#)
		.xpect_contains(r#"header :contains "subject" ["back\\slash"]"#);
	}

	#[beet_core::test]
	fn no_filters_render_no_script() { MailFilter::sieve(&[]).xpect_none(); }

	/// Only what a script uses is required: no `read` needs no `imap4flags`,
	/// no `to` no `envelope`.
	#[beet_core::test]
	fn requires_only_the_extensions_used() {
		MailFilter::sieve(&[
			MailFilter::new("News").with_from(vec!["@news.example.com".into()])
		])
		.unwrap()
		.xpect_contains("require [\"fileinto\"];")
		.xnot()
		.xpect_contains(":flags");
	}

	/// Declaration order is kept and each rule stops, so the first match wins.
	#[beet_core::test]
	fn first_match_wins() {
		let script = MailFilter::sieve(&[
			MailFilter::new("First").with_subject(vec!["a".into()]),
			MailFilter::new("Second").with_subject(vec!["a".into()]),
		])
		.unwrap();
		let first = script.find("\"First\"").unwrap();
		let second = script.find("\"Second\"").unwrap();
		(first < second).xpect_true();
		script.matches("stop;").count().xpect_eq(2);
	}

	#[beet_core::test]
	fn refuses_a_filter_without_a_condition() {
		MailFilter::new("Reports")
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("no condition");
		MailFilter::new("Reports")
			.with_subject(vec![" ".into()])
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("empty condition");
		MailFilter::new("Reports")
			.with_from(vec!["example.com".into()])
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("no '@'");
		reports().validate().unwrap();
	}

	#[beet_core::test]
	fn refuses_inbox_as_a_folder() {
		MailFilter::new("INBOX")
			.with_subject(vec!["a".into()])
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("Inbox");
		for folder in ["Reports/", "/Reports", "Reports/ Robots", ""] {
			MailFilter::new(folder)
				.with_subject(vec!["a".into()])
				.validate()
				.unwrap_err();
		}
		MailFilter::new("Reports\n")
			.with_subject(vec!["a".into()])
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("control character");
	}
}
