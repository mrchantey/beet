//! [`ParamError`]: the request params a caller got wrong.

use crate::prelude::*;

/// Request params the caller got wrong: a client error, so a server answers it
/// `400` and a CLI exits with [`EXIT_CODE`](Self::EXIT_CODE).
///
/// Every [`ParamIssue`] a resolution found, in occurrence order, each naming
/// its path, the occurrence as written and what is wrong. A params type the
/// resolver cannot read at all is the route author's error, and stays an
/// internal one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamError {
	/// Never empty.
	issues: Vec<ParamIssue>,
}

/// One problem of a [`ParamError`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamIssue {
	/// The dotted path in its flag spelling, ie `stem.stroke-width`.
	path: SmolStr,
	/// The occurrence at fault, when one is: its 1-based position in the
	/// request and how it was written, a sensitive value as `***`.
	occurrence: Option<(usize, SmolStr)>,
	/// Whether the param is a segment of the route's path, not a flag.
	is_path: bool,
	/// What is wrong.
	problem: ParamProblem,
}

/// What is wrong with a [`ParamIssue`]'s param.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamProblem {
	/// A required param is absent.
	Missing,
	/// A bare `--key` on a param wanting a value, ie `--port` for a `u16`.
	NeedsValue {
		/// How the value is written, ie `u16`.
		kind: SmolStr,
	},
	/// A value its param cannot read, or an assignment it cannot take.
	Invalid {
		/// Why.
		reason: String,
	},
}

impl ParamError {
	/// The process exit code for a param the caller got wrong, ie `EX_USAGE`,
	/// the code a `400` answer exits a CLI with.
	pub const EXIT_CODE: i32 = 64;

	/// A required param absent from the request, `path` in any spelling.
	pub fn missing(path: &str) -> Self {
		ParamIssue::new(path, ParamProblem::Missing).into()
	}

	/// A bare `--key` on a param wanting a value written as `kind`.
	pub fn needs_value(path: &str, kind: &str) -> Self {
		ParamIssue::new(path, ParamProblem::NeedsValue { kind: kind.into() })
			.into()
	}

	/// A value the param at `path` cannot read, for `reason`.
	pub fn invalid(path: &str, reason: impl Into<String>) -> Self {
		ParamIssue::new(path, ParamProblem::Invalid {
			reason: reason.into(),
		})
		.into()
	}

	/// The error holding `issues`, `None` when there are none.
	pub fn from_issues(issues: Vec<ParamIssue>) -> Option<Self> {
		(!issues.is_empty()).then_some(Self { issues })
	}

	/// Every issue, in occurrence order.
	pub fn issues(&self) -> &[ParamIssue] { &self.issues }

	/// The first issue's root param in its flag spelling, ie `out-dir`.
	pub fn key(&self) -> &str { self.issues[0].root() }

	/// The first issue's problem.
	pub fn problem(&self) -> &ParamProblem { &self.issues[0].problem }
}

impl From<ParamIssue> for ParamError {
	fn from(issue: ParamIssue) -> Self {
		Self {
			issues: vec![issue],
		}
	}
}

impl ParamIssue {
	/// The issue `problem` with the param at `path`, in any spelling.
	pub fn new(path: &str, problem: ParamProblem) -> Self {
		Self {
			path: field_name_ext::flag_path(path.split('.')).into(),
			occurrence: None,
			is_path: false,
			problem,
		}
	}

	/// The issue `problem` with `field`, named as the flag or the path
	/// segment it is.
	pub fn of_field(field: &ParamField, problem: ParamProblem) -> Self {
		Self {
			is_path: field.path().is_some(),
			..Self::new(&field.flag(), problem)
		}
	}

	/// This issue at the occurrence `position` (1-based) written as
	/// `written`.
	pub fn with_occurrence(
		mut self,
		position: usize,
		written: impl Into<SmolStr>,
	) -> Self {
		self.occurrence = Some((position, written.into()));
		self
	}

	/// The dotted path in its flag spelling, ie `stem.stroke-width`.
	pub fn path(&self) -> &str { &self.path }

	/// The root param of the path, ie `stem` of `stem.height`.
	pub fn root(&self) -> &str {
		self.path.split('.').next().unwrap_or_default()
	}

	/// The occurrence at fault, its 1-based position and how it was written.
	pub fn occurrence(&self) -> Option<(usize, &str)> {
		self.occurrence
			.as_ref()
			.map(|(position, written)| (*position, written.as_str()))
	}

	/// What is wrong.
	pub fn problem(&self) -> &ParamProblem { &self.problem }

	/// Whether a path param is absent, which a route's match supplies.
	pub fn is_missing_path(&self) -> bool {
		self.is_path && self.problem == ParamProblem::Missing
	}
}

impl core::error::Error for ParamError {}

impl core::fmt::Display for ParamError {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		for (index, issue) in self.issues.iter().enumerate() {
			if index > 0 {
				writeln!(f)?;
			}
			write!(f, "{issue}")?;
		}
		Ok(())
	}
}

impl core::fmt::Display for ParamIssue {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let path = &self.path;
		let at = match &self.occurrence {
			Some((position, written)) => {
				format!(" (occurrence {position}, `{written}`)")
			}
			None => String::new(),
		};
		match &self.problem {
			ParamProblem::Missing if self.is_path => {
				write!(f, "missing path param `{path}`")
			}
			ParamProblem::Invalid { reason } if self.is_path => {
				write!(f, "invalid path param `{path}`{at}: {reason}")
			}
			ParamProblem::Missing => {
				write!(f, "missing required param `--{path}`")
			}
			ParamProblem::NeedsValue { kind } => write!(
				f,
				"`--{path}`{at} needs a value, ie `--{path}=<{kind}>`"
			),
			ParamProblem::Invalid { reason } => {
				write!(f, "invalid param `--{path}`{at}: {reason}")
			}
		}
	}
}
