//! What a world logs of the mistakes in the documents it reads:
//! [`MistakeLog`].
use beet_core::prelude::*;
use bevy::platform::sync::Arc;
use bevy::platform::sync::Mutex;
use bevy::platform::sync::MutexGuard;

/// Logs each mistake in a document where it is found, for whoever wrote it: one
/// that does not compile, and a name nothing registers
/// ([`UnregisteredReport`](crate::prelude::UnregisteredReport)).
///
/// Shared by everything a world compiles, so a compile says what changed: a
/// launch compiles a package more than once, one followed for days compiles at
/// every edit, and a document nobody mends is no news.
///
/// A command that answers a package's mistakes itself ([`AnswersMistakes`])
/// has them said nowhere else: a launch [holds](Self::hold) what it finds until
/// it knows its command, then [releases](Self::release) it.
#[derive(Debug, Default, Clone, Resource)]
pub struct MistakeLog(Arc<Mutex<MistakeLogState>>);

#[derive(Debug, Default)]
struct MistakeLogState {
	/// What the last compile of each package said.
	told: HashMap<SmolStr, HashSet<String>>,
	/// What was said while it holds, in order.
	held: Option<Vec<Mistake>>,
}

/// Marks a route answering every mistake of the package it is given, ie
/// `beet check`, so a command line naming it logs none of them beside its
/// answer.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct AnswersMistakes;

/// A mistake in a document, as its author is told of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Mistake {
	/// Logged as an error, ie a document that does not compile.
	#[cfg_attr(not(feature = "compile"), allow(dead_code))]
	Error(String),
	/// Logged as a warning, ie a derived file not made yet.
	Warn(String),
}

impl Mistake {
	fn text(&self) -> &String {
		match self {
			Self::Error(text) | Self::Warn(text) => text,
		}
	}

	fn log(&self) {
		match self {
			Self::Error(text) => error!("{text}"),
			Self::Warn(text) => warn!("{text}"),
		}
	}
}

impl MistakeLog {
	/// Keep what is said rather than log it.
	pub fn hold(&self) { self.state().held.get_or_insert_default(); }

	/// Whether it keeps what is said.
	pub fn is_held(&self) -> bool { self.state().held.is_some() }

	/// Log what was held, and what is said from here.
	pub fn release(&self) {
		let held = self.state().held.take();
		for mistake in held.into_iter().flatten() {
			mistake.log();
		}
	}

	/// Say `mistake`.
	pub(crate) fn say(&self, mistake: Mistake) {
		match &mut self.state().held {
			Some(held) => held.push(mistake),
			None => mistake.log(),
		}
	}

	/// Say `mistakes`, all a compile of the package `package` names found, less
	/// those its last one did.
	#[cfg_attr(not(feature = "compile"), allow(dead_code))]
	pub(crate) fn say_compiled(&self, package: &str, mistakes: Vec<Mistake>) {
		for mistake in self.untold(package, mistakes) {
			self.say(mistake);
		}
	}

	/// Which of `mistakes`, all a compile of `package` found, the last one did
	/// not.
	fn untold(&self, package: &str, mistakes: Vec<Mistake>) -> Vec<Mistake> {
		let told = self
			.state()
			.told
			.insert(
				package.into(),
				mistakes
					.iter()
					.map(|mistake| mistake.text().clone())
					.collect(),
			)
			.unwrap_or_default();
		mistakes
			.into_iter()
			.filter(|mistake| !told.contains(mistake.text()))
			.collect()
	}

	fn state(&self) -> MutexGuard<'_, MistakeLogState> {
		self.0
			.lock()
			.unwrap_or_else(|poisoned| poisoned.into_inner())
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn errors(mistakes: &[&str]) -> Vec<Mistake> {
		mistakes
			.iter()
			.map(|mistake| Mistake::Error(mistake.to_string()))
			.collect()
	}

	/// REGRESSION: a server following a package logged the one document that
	/// did not compile at every edit of any other, hundreds of times over.
	#[beet_core::test]
	fn a_mistake_is_told_once() {
		let log = MistakeLog::default();
		let untold =
			|mistakes: &[&str]| log.untold("main.bsx", errors(mistakes));
		untold(&["a:1", "b:1"]).xpect_eq(errors(&["a:1", "b:1"]));
		untold(&["a:1", "b:1"]).xpect_eq(vec![]);
		untold(&["a:2", "b:1"]).xpect_eq(errors(&["a:2"]));
		untold(&["b:1"]).xpect_eq(vec![]);
		untold(&["a:2", "b:1"]).xpect_eq(errors(&["a:2"]));
	}

	/// What is said while it holds is kept, by every clone, until released.
	#[beet_core::test]
	fn holds_until_released() {
		let log = MistakeLog::default();
		log.hold();
		log.clone().say_compiled("main.bsx", errors(&["a:1"]));
		log.say_compiled("main.bsx", errors(&["a:1", "b:1"]));
		log.say(Mistake::Error("c:1".into()));
		log.state()
			.held
			.clone()
			.xpect_eq(Some(errors(&["a:1", "b:1", "c:1"])));
		log.release();
		log.is_held().xpect_false();
	}
}
