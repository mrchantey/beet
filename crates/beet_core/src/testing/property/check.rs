use super::Arbitrary;
use super::PropGen;
use crate::prelude::*;
use crate::utils::PanicContext;
use crate::utils::PanicResult;

/// The seed a landing uses, so its made-up inputs are the same every run and a
/// red landing is never a surprise. The night overrides it from entropy.
const DEFAULT_SEED: u64 = 0xB33F_0001;
/// How many inputs a rule is checked against by default.
const DEFAULT_CASES: usize = 256;
/// The default length budget for a generated string or collection.
const DEFAULT_SIZE: usize = 32;
/// A ceiling on shrink steps, so cutting a failure down always terminates.
const MAX_SHRINK_STEPS: usize = 4096;

/// Checks that `rule` holds for every made-up value of `T`.
///
/// The rule is run against [`DEFAULT_CASES`] inputs (override with
/// `BEET_PROPTEST_CASES`), each drawn from a seeded [`PropGen`]. It may assert
/// with the usual matchers or panic: a case that panics or returns through a
/// caught error is a failure. The first failing input is cut down with
/// [`Arbitrary::shrink`] to the simplest value that still fails, and that
/// value, with the seed, is returned as the error.
///
/// The seed is [`DEFAULT_SEED`] unless `BEET_PROPTEST_SEED` names another: an
/// integer pins a run, and `random` seeds from entropy and prints the seed it
/// chose (how the night finds inputs a landing never would). When it finds a
/// fault, copy the printed input into an ordinary test so the fault stays
/// found, then mend it.
///
/// ```
/// # use beet_core::prelude::*;
/// // addition commutes for every pair of integers
/// check(|(left, right): &(i32, i32)| {
/// 	left.wrapping_add(*right).xpect_eq(right.wrapping_add(*left));
/// })
/// .unwrap();
/// ```
pub fn check<T: Arbitrary>(rule: impl Fn(&T)) -> Result<(), String> {
	let config = Config::from_env();
	let mut source = PropGen::new(config.seed, config.size);
	for case in 0..config.cases {
		let input = T::arbitrary(&mut source);
		if let Some(reason) = run_case(&rule, &input) {
			let (minimal, reason) = shrink(&rule, input, reason);
			return Err(report(&config, case, &minimal, &reason));
		}
	}
	Ok(())
}

/// Runs the rule against one input, catching a panic or an error as the reason
/// it failed, or [`None`] when it held.
fn run_case<T>(rule: &impl Fn(&T), input: &T) -> Option<String> {
	match PanicContext::catch(|| {
		rule(input);
		Ok(())
	}) {
		PanicResult::Ok => None,
		PanicResult::Err(reason) => Some(reason),
		PanicResult::Panic(body) => Some(body.to_string()),
	}
}

/// Greedily cuts `failing` down: at each step it keeps the first shrink
/// candidate that still fails and starts again, stopping when none does or the
/// step ceiling is reached.
fn shrink<T: Arbitrary>(
	rule: &impl Fn(&T),
	mut failing: T,
	mut reason: String,
) -> (T, String) {
	let mut steps = 0;
	'cut: loop {
		for candidate in failing.shrink() {
			if steps >= MAX_SHRINK_STEPS {
				break 'cut;
			}
			steps += 1;
			if let Some(candidate_reason) = run_case(rule, &candidate) {
				failing = candidate;
				reason = candidate_reason;
				continue 'cut;
			}
		}
		break;
	}
	(failing, reason)
}

/// The report returned for a failing rule: the simplest input, the reason, the
/// seed to reproduce it, and how to keep the fault found.
fn report<T: core::fmt::Debug>(
	config: &Config,
	case: usize,
	minimal: &T,
	reason: &str,
) -> String {
	format!(
		"property failed on case {case} of {} (seed {}, size {})\n  \
		 simplest failing input: {minimal:?}\n  \
		 reason: {reason}\n  \
		 reproduce with BEET_PROPTEST_SEED={}, or pin the input above in a test \
		 of its own and mend it",
		config.cases, config.seed, config.size, config.seed,
	)
}

/// How a run of [`check`] is configured, read once from the environment.
struct Config {
	seed: u64,
	cases: usize,
	size: usize,
}

impl Config {
	fn from_env() -> Self {
		Self {
			seed: seed_from_env(),
			cases: usize_from_env("BEET_PROPTEST_CASES", DEFAULT_CASES),
			size: usize_from_env("BEET_PROPTEST_SIZE", DEFAULT_SIZE),
		}
	}
}

/// The seed from `BEET_PROPTEST_SEED`: an integer pins the run, `random` draws
/// one from entropy and prints it, and anything else falls back to the
/// landing default.
fn seed_from_env() -> u64 {
	match env_ext::var("BEET_PROPTEST_SEED") {
		Ok(value) if value == "random" => {
			let seed = FastRandom::default().random::<u64>();
			warn!("property tests using random seed {seed}");
			seed
		}
		Ok(value) => value.parse().unwrap_or(DEFAULT_SEED),
		Err(_) => DEFAULT_SEED,
	}
}

fn usize_from_env(key: &str, fallback: usize) -> usize {
	env_ext::var(key)
		.ok()
		.and_then(|value| value.parse().ok())
		.unwrap_or(fallback)
}

#[cfg(test)]
mod test {
	use super::*;

	/// A rule that holds for every value passes.
	#[crate::test]
	fn a_true_rule_passes() {
		check(|value: &u32| {
			value.wrapping_add(1).xpect_eq(value.wrapping_add(1));
		})
		.unwrap();
	}

	/// A rule that fails is caught, and the input is cut down to the simplest
	/// that still fails: the smallest value past the threshold the rule allows.
	#[crate::test]
	fn a_false_rule_shrinks_to_the_boundary() {
		let report = check(|value: &u32| {
			(*value <= 100).xpect_true();
		})
		.unwrap_err();
		// 101 is the simplest value that breaks `<= 100`.
		report.xpect_contains("simplest failing input: 101");
	}

	/// A rule a panicking matcher breaks is caught like any other failure,
	/// rather than aborting the whole run.
	#[crate::test]
	fn a_panicking_rule_is_caught() {
		check(|value: &u8| {
			(*value < 10).xpect_true();
		})
		.unwrap_err()
		.xpect_contains("simplest failing input: 10");
	}

	/// The same seed draws the same sequence, so a landing never flakes.
	#[crate::test]
	fn a_seed_repeats_its_sequence() {
		let draw = |seed| {
			let mut source = PropGen::new(seed, 32);
			(0..16)
				.map(|_| u64::arbitrary(&mut source))
				.collect::<Vec<_>>()
		};
		draw(1).xpect_eq(draw(1));
		draw(1).xpect_not_eq(draw(2));
	}
}
