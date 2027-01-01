use crate::prelude::*;

/// A command line read as a request: positionals as path segments, named
/// arguments as ordered [`RequestParams`].
///
/// The one spelling of a value is `=`, as in a query: `--key value` is the
/// bare key `key` and the positional `value`, since no parser blind to the
/// params' schemas can tell which tokens are values. A short flag is an alias
/// its contract resolves, `-abc` is the key `abc` and never a cluster, and
/// every token after `--` is a [`RequestParams::NESTED_ARGS`] occurrence.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct CliArgs {
	/// Positional arguments forming the path.
	pub path: Vec<SmolStr>,
	/// Named arguments, in the order written.
	pub params: RequestParams,
}

impl CliArgs {
	/// Parses the CLI args from the environment, excluding program name.
	///
	/// The arguments arrive already tokenized by the shell, so they are fed
	/// straight to [`parse_tokens`](Self::parse_tokens) without re-grouping.
	/// This preserves quotes within a value, eg a JSON `--body`. On a bare-metal
	/// no_std target [`env_ext::args`] has no process argv to read, so this yields
	/// empty args (the load-lifecycle verbs that call it then get an empty input).
	pub fn parse_env() -> Self { Self::parse_tokens(env_ext::args()) }

	/// Parses CLI arguments from a string, grouping quoted sections into
	/// single tokens before parsing.
	pub fn parse(args: &str) -> Self {
		Self::parse_tokens(Self::group_quotations(args))
	}

	/// Parses pre-tokenized CLI arguments into path and params.
	///
	/// Tokens are taken verbatim, so any quoting must already be resolved.
	pub fn parse_tokens(tokens: impl IntoIterator<Item = SmolStr>) -> Self {
		let Self { path, params } = Self::parse_whole_tokens(tokens);
		let mut segments = Vec::new();
		for token in path {
			if token == "/" {
				// the root route, as `--help` lists it, is no segment
			} else if token.starts_with('/') || token.contains("://") {
				// an absolute path (`beet load /abs/x.json`) or a url
				// (`pretty_curl https://example.com`) is one value, never a
				// route: kept whole so its `/`s survive
				segments.push(token);
			} else {
				// a relative positional splits into route segments, so
				// `blog/post-1` is `["blog", "post-1"]`
				segments.extend(
					token
						.split('/')
						.filter(|segment| !segment.is_empty())
						.map(SmolStr::from),
				);
			}
		}
		Self {
			path: segments,
			params,
		}
	}

	/// Parses as [`parse_tokens`](Self::parse_tokens) does, each positional
	/// kept whole, for a command line whose positionals are no route, ie a
	/// test runner's filters.
	pub fn parse_whole_tokens(
		tokens: impl IntoIterator<Item = SmolStr>,
	) -> Self {
		let mut path = Vec::new();
		let mut params = RequestParams::new();
		let mut tokens = tokens.into_iter();
		while let Some(token) = tokens.next() {
			if token == "--" {
				for nested in tokens.by_ref() {
					params.push_text(RequestParams::NESTED_ARGS, nested);
				}
			} else if let Some(entry) = RequestParams::parse_cli_token(&token) {
				params.push(entry.key, entry.input);
			} else {
				path.push(token);
			}
		}
		Self { path, params }
	}

	/// Groups arguments respecting quotations (single and double quotes).
	/// Quotes are stripped from the output. Standard CLI parsing rules:
	/// - Single quotes preserve everything literally (no escape sequences)
	/// - Double quotes allow backslash escaping (\", \\, etc.)
	/// - Outside quotes, backslash escapes the next character
	fn group_quotations(args: &str) -> Vec<SmolStr> {
		let mut result = Vec::new();
		let mut current = String::new();
		let mut chars = args.chars().peekable();
		let mut in_single_quote = false;
		let mut in_double_quote = false;

		while let Some(ch) = chars.next() {
			match ch {
				'\'' if !in_double_quote => {
					in_single_quote = !in_single_quote;
				}
				'"' if !in_single_quote => {
					in_double_quote = !in_double_quote;
				}
				'\\' if in_double_quote => {
					// In double quotes, backslash escapes next char
					if let Some(next) = chars.next() {
						match next {
							'"' => current.push('"'),
							'\\' => current.push('\\'),
							'n' => current.push('\n'),
							't' => current.push('\t'),
							_ => {
								current.push('\\');
								current.push(next);
							}
						}
					}
				}
				'\\' if !in_single_quote && !in_double_quote => {
					// Outside quotes, backslash escapes the next character
					if let Some(next) = chars.next() {
						current.push(next);
					}
				}
				c if (c == ' ' || c == '\t' || c == '\n')
					&& !in_single_quote
					&& !in_double_quote =>
				{
					// Whitespace outside quotes is a separator
					if !current.is_empty() {
						result.push(current.as_str().into());
						current.clear();
					}
				}
				c => {
					current.push(c);
				}
			}
		}

		// Push the final token if any
		if !current.is_empty() {
			result.push(current.into());
		}

		result
	}

	/// The argument vector this parses back from: each path segment as a
	/// positional, then each param in order, the `--` tail last. The inverse
	/// of [`parse_tokens`](Self::parse_tokens), for forwarding to a
	/// subprocess.
	pub fn into_args(self) -> Vec<String> {
		self.path
			.into_iter()
			.map(String::from)
			.chain(self.params.to_argv())
			.collect()
	}
}

#[cfg(test)]
mod tests {
	use crate::prelude::*;

	/// The occurrences `args` parses to, each as its CLI token.
	fn tokens(args: &str) -> Vec<String> {
		CliArgs::parse(args)
			.params
			.iter()
			.map(ParamEntry::to_cli_token)
			.collect()
	}

	#[crate::test]
	fn parse_empty() { CliArgs::parse("").xpect_eq(CliArgs::default()); }

	#[crate::test]
	fn parse_paths() {
		CliArgs::parse("foo bar baz").path.xpect_eq(vec![
			"foo".to_string(),
			"bar".into(),
			"baz".into(),
		]);
		// a relative positional with slashes splits into route segments
		CliArgs::parse("blog/post-1")
			.path
			.xpect_eq(vec!["blog".to_string(), "post-1".into()]);
		// trailing slashes produce no empty segments
		CliArgs::parse("docs/web/")
			.path
			.xpect_eq(vec!["docs".to_string(), "web".into()]);
	}

	/// An absolute path or a url is one value, never a route, so its `/`s
	/// survive.
	#[crate::test]
	fn parse_whole_positionals() {
		CliArgs::parse("load /abs/scene.json")
			.path
			.xpect_eq(vec!["load".to_string(), "/abs/scene.json".into()]);
		CliArgs::parse("https://example.com/a?b=1")
			.path
			.xpect_eq(vec!["https://example.com/a?b=1".to_string()]);
	}

	/// A positional that is no route keeps its `/`s.
	#[crate::test]
	fn parse_whole_tokens() {
		let args = CliArgs::parse_whole_tokens(
			["src/main.rs", "--quiet", "/"].map(SmolStr::new),
		);
		args.path
			.xpect_eq(vec!["src/main.rs".to_string(), "/".into()]);
		args.params.contains("quiet").xpect_true();
	}

	/// Every input keeps its spelling and its place.
	#[crate::test]
	fn parse_each_input_in_order() {
		tokens("--bb=2 --aa --cc= --dd:=[1] --ee:= -f --bb=3").xpect_eq(vec![
			"--bb=2".to_string(),
			"--aa".into(),
			"--cc=".into(),
			"--dd:=[1]".into(),
			"--ee:=".into(),
			"-f".into(),
			"--bb=3".into(),
		]);
		// a value holding `=` keeps it
		tokens("--key=val=ue").xpect_eq(vec!["--key=val=ue".to_string()]);
		// a single dash with a longer key is that key, never a cluster
		tokens("-abc").xpect_eq(vec!["--abc".to_string()]);
	}

	/// There is no space form: `--key value` is the bare key and a
	/// positional, whatever the key's type.
	#[crate::test]
	fn no_space_form() {
		let cli = CliArgs::parse("path1 --key path2 path3");
		cli.path.xpect_eq(vec![
			"path1".to_string(),
			"path2".into(),
			"path3".into(),
		]);
		tokens("path1 --key path2").xpect_eq(vec!["--key".to_string()]);
	}

	/// The root route may be written as it is listed, where a longer rooted
	/// path is a file's.
	#[crate::test]
	fn the_root_is_no_segment() {
		CliArgs::parse("/ --stage=dev").path.xpect_empty();
		CliArgs::parse("load /abs/x.json")
			.path
			.xpect_eq(vec!["load".to_string(), "/abs/x.json".into()]);
	}

	/// Inner JSON quotes survive a shell-resolved argv verbatim.
	#[crate::test]
	fn parse_tokens_preserves_quoted_value() {
		CliArgs::parse_tokens([
			SmolStr::new("create"),
			SmolStr::new(
				r#"--body={"description":"take out garbage","done":false}"#,
			),
		])
		.params
		.get("body")
		.unwrap()
		.xpect_eq(r#"{"description":"take out garbage","done":false}"#);
	}

	/// Every token after `--` is a nested arg, in order, dashes and all.
	#[crate::test]
	fn parse_nested_args() {
		let cli = CliArgs::parse("foo --name=bob -- nested1 --flag");
		cli.path.xpect_eq(vec!["foo".to_string()]);
		cli.params.nested_args().xpect_eq(vec!["nested1", "--flag"]);
		cli.params.get("name").xpect_eq(Some("bob"));
	}

	/// The argv round trips, the `--` tail last and nothing reordered.
	#[crate::test]
	fn argv_round_trips() {
		let args = "run --zz:= --yy --xx= -- a --b";
		let cli = CliArgs::parse(args);
		cli.clone().into_args().join(" ").xpect_eq(args);
		CliArgs::parse_tokens(
			cli.clone().into_args().into_iter().map(SmolStr::from),
		)
		.xpect_eq(cli);
	}

	// Tests for group_quotations
	#[crate::test]
	fn group_quotations_empty() {
		let result = CliArgs::group_quotations("");
		result.xpect_empty();
	}

	#[crate::test]
	fn group_quotations_no_quotes() {
		let result = CliArgs::group_quotations("foo bar baz");
		result.xpect_eq(vec![
			"foo".to_string(),
			"bar".to_string(),
			"baz".to_string(),
		]);
	}

	#[crate::test]
	fn group_quotations_single_quotes() {
		let result = CliArgs::group_quotations("foo bar 'bazz boo'");
		result.xpect_eq(vec![
			"foo".to_string(),
			"bar".to_string(),
			"bazz boo".to_string(),
		]);
	}

	#[crate::test]
	fn group_quotations_double_quotes() {
		let result = CliArgs::group_quotations("foo --bar=\"boo bong\"");
		result.xpect_eq(vec!["foo".to_string(), "--bar=boo bong".to_string()]);
	}

	#[crate::test]
	fn group_quotations_single_quotes_multiword() {
		let result = CliArgs::group_quotations("'hello world how are you'");
		result.xpect_eq(vec!["hello world how are you".to_string()]);
	}

	#[crate::test]
	fn group_quotations_mixed_quotes() {
		let result = CliArgs::group_quotations("foo 'bar baz' \"qux quux\"");
		result.xpect_eq(vec![
			"foo".to_string(),
			"bar baz".to_string(),
			"qux quux".to_string(),
		]);
	}

	#[crate::test]
	fn group_quotations_escaped_double_quote() {
		let result = CliArgs::group_quotations("\"hello \\\"world\\\"\"");
		result.xpect_eq(vec!["hello \"world\"".to_string()]);
	}

	#[crate::test]
	fn group_quotations_escaped_backslash() {
		let result = CliArgs::group_quotations("\"path\\\\to\\\\file\"");
		result.xpect_eq(vec!["path\\to\\file".to_string()]);
	}

	#[crate::test]
	fn group_quotations_single_quote_no_escaping() {
		let result = CliArgs::group_quotations("'hello \\world'");
		// Single quotes don't process escapes, backslashes are literal
		result.xpect_eq(vec!["hello \\world".to_string()]);
	}

	#[crate::test]
	fn group_quotations_nested_different_quotes() {
		let result = CliArgs::group_quotations("\"it's fine\"");
		result.xpect_eq(vec!["it's fine".to_string()]);

		let result2 = CliArgs::group_quotations("'say \"hello\"'");
		result2.xpect_eq(vec!["say \"hello\"".to_string()]);
	}

	#[crate::test]
	fn group_quotations_unmatched_quote_continues() {
		let result = CliArgs::group_quotations("'hello world");
		// Unmatched quote continues to end
		result.xpect_eq(vec!["hello world".to_string()]);
	}

	#[crate::test]
	fn group_quotations_multiple_spaces() {
		let result = CliArgs::group_quotations("foo   bar");
		result.xpect_eq(vec!["foo".to_string(), "bar".to_string()]);
	}

	#[crate::test]
	fn group_quotations_quotes_in_middle() {
		let result = CliArgs::group_quotations("--name='John Doe'");
		result.xpect_eq(vec!["--name=John Doe".to_string()]);
	}

	#[crate::test]
	fn group_quotations_empty_quotes() {
		let result = CliArgs::group_quotations("'' \"\"");
		result.xpect_empty();
	}

	#[crate::test]
	fn group_quotations_escaped_outside_quotes() {
		let result = CliArgs::group_quotations("foo\\ bar");
		result.xpect_eq(vec!["foo bar".to_string()]);
	}

	#[crate::test]
	fn group_quotations_complex_command() {
		let result = CliArgs::group_quotations(
			"build --message='Initial commit' --author=\"John Doe\"",
		);
		result.xpect_eq(vec![
			"build".to_string(),
			"--message=Initial commit".to_string(),
			"--author=John Doe".to_string(),
		]);
	}

	// Integration tests with parse
	#[crate::test]
	fn parse_with_quoted_path() {
		let cli = CliArgs::parse("foo 'bar baz'");
		cli.path
			.xpect_eq(vec!["foo".to_string(), "bar baz".to_string()]);
	}

	#[crate::test]
	fn parse_with_quoted_query_value() {
		let cli = CliArgs::parse("--message='hello world'");
		cli.params.get("message").xpect_eq(Some("hello world"));
	}

	#[crate::test]
	fn parse_with_quoted_equals_value() {
		CliArgs::parse("--text=\"foo bar\"")
			.params
			.get("text")
			.unwrap()
			.xpect_eq("foo bar");
	}

	#[crate::test]
	fn group_quotations_consecutive_quoted_args() {
		let result = CliArgs::group_quotations("'foo bar' 'baz qux'");
		result.xpect_eq(vec!["foo bar".to_string(), "baz qux".to_string()]);
	}

	#[crate::test]
	fn group_quotations_quote_then_unquoted() {
		let result = CliArgs::group_quotations("'hello world' normal");
		result.xpect_eq(vec!["hello world".to_string(), "normal".to_string()]);
	}

	#[crate::test]
	fn group_quotations_special_chars_in_quotes() {
		let result = CliArgs::group_quotations("'foo=bar&baz=qux'");
		result.xpect_eq(vec!["foo=bar&baz=qux".to_string()]);
	}

	#[crate::test]
	fn group_quotations_tab_and_newline() {
		let result = CliArgs::group_quotations("foo\tbar baz\nqux");
		// Tabs and newlines act as separators outside quotes
		result.xpect_eq(vec![
			"foo".to_string(),
			"bar".to_string(),
			"baz".to_string(),
			"qux".to_string(),
		]);
	}

	#[crate::test]
	fn group_quotations_preserve_whitespace_in_quotes() {
		let result = CliArgs::group_quotations("'foo\tbar\nbaz'");
		result.xpect_eq(vec!["foo\tbar\nbaz".to_string()]);
	}

	#[crate::test]
	fn group_quotations_escape_space() {
		let result = CliArgs::group_quotations("foo\\ bar\\ baz");
		result.xpect_eq(vec!["foo bar baz".to_string()]);
	}

	#[crate::test]
	fn group_quotations_mixed_escape_and_quotes() {
		let result = CliArgs::group_quotations("foo\\ bar 'baz qux'");
		result.xpect_eq(vec!["foo bar".to_string(), "baz qux".to_string()]);
	}

	#[crate::test]
	fn parse_str_with_quotes() {
		let cli = CliArgs::parse("foo 'bar baz' --key='value with spaces'");
		cli.path
			.xpect_eq(vec!["foo".to_string(), "bar baz".to_string()]);
		cli.params.get("key").unwrap().xpect_eq("value with spaces");
	}

	#[crate::test]
	fn parse_str_complex_quoted_command() {
		let cli = CliArgs::parse(
			r#"build --msg="Initial commit" --author='John Doe' src/main.rs"#,
		);
		// positionals are request-style paths, so `src/main.rs` splits into segments
		cli.path.xpect_eq(vec![
			"build".to_string(),
			"src".to_string(),
			"main.rs".to_string(),
		]);
		cli.params.len().xpect_eq(2);
		cli.params.get("msg").unwrap().xpect_eq("Initial commit");
		cli.params.get("author").unwrap().xpect_eq("John Doe");
	}
}
