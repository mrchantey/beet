//! [`Background`]: why a package works for a user while none of their devices
//! is on.
use crate::prelude::*;

/// `org.beet.core#background`, declared once in the entry: the package does
/// something for a user while every device of theirs is off, by the runtime
/// keeping their records ([`RecordsKept::Runtime`]), ie answering a message as
/// it arrives.
///
/// ```html
/// <Background reason="Answers your guests while your phone is off"/>
/// ```
///
/// A runtime does nothing in the background for an account until its person
/// was shown this reason and agreed to it, and stops as they take that back.
/// Without one a package's actions run only as a device calls them.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, SceneMeta, LexiconDef, Serialize, Deserialize)]
pub struct Background {
	/// What it does then, as its user reads it.
	pub reason: SmolStr,
	/// How many times in an hour the clock may run it for one account, what is
	/// due past that waiting for the next hour. What a vendor tells it of is
	/// answered as it comes.
	#[serde(default = "Background::default_runs_per_hour")]
	#[reflect(default = "Background::default_runs_per_hour")]
	pub runs_per_hour: u32,
}

impl Background {
	/// How many times in an hour a package runs for an account where it says
	/// nothing.
	pub const RUNS_PER_HOUR: u32 = 60;

	fn default_runs_per_hour() -> u32 { Self::RUNS_PER_HOUR }
}

impl SceneMeta for Background {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		let declared = cx.get::<Self>()?.clone();
		if cx.is_held() {
			return Err(cx.error(
				"a `<Background>` is declared in the entry, never in a \
				 `<template>`",
			));
		}
		if declared.reason.trim().is_empty() {
			return Err(cx.error(
				"a `<Background>` says why, which its user is asked to agree \
				 to: `<Background reason=\"..\"/>`",
			));
		}
		if declared.runs_per_hour == 0 {
			return Err(cx.error(
				"a `<Background runs_per_hour=0>` never runs, so declare none",
			));
		}
		let held = cx.meta_mut::<Self>();
		if !held.reason.is_empty() {
			return Err(cx.error("a package declares one `<Background>`"));
		}
		*held.into_inner() = declared;
		OK
	}
}
