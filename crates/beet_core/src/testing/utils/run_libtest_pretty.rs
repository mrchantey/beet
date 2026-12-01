//! Run libtest with pretty filenames for unit tests.
//!
//! Only available on the nightly `custom_test_frameworks` path, since it
//! depends on libtest's unstable `test::test_main`.

use crate::prelude::*;
use crate::testing::utils::*;

/// Run libtest with pretty filenames for unit tests. libtest exits with its
/// failure code when a test fails.
pub fn test_runner(tests: &[&test::TestDescAndFn]) {
	let args = env_ext::args()
		.into_iter()
		.map(|arg| arg.to_string())
		.collect::<Vec<_>>();
	let tests = apply_filenames(tests);
	// renamed tests are no longer sorted, and `test_main` keeps them unsorted
	let code = test::test_main(&args, &tests.iter().collect::<Vec<_>>());
	if code != std::process::ExitCode::SUCCESS {
		std::process::exit(test::ERROR_EXIT_CODE.into());
	}
}

fn clone_static(test: &test::TestDescAndFn) -> test::TestDescAndFn {
	match test.testfn {
		test::TestFn::StaticTestFn(f) => test::TestDescAndFn {
			testfn: test::TestFn::StaticTestFn(f),
			desc: test.desc.clone(),
		},
		test::TestFn::StaticBenchFn(f) => test::TestDescAndFn {
			testfn: test::TestFn::StaticBenchFn(f),
			desc: test.desc.clone(),
		},
		_ => panic!("non-static tests cannot be cloned"),
	}
}

fn apply_filenames(tests: &[&test::TestDescAndFn]) -> Vec<test::TestDescAndFn> {
	tests
		.iter()
		.map(|test| {
			let mut test = clone_static(test);
			let desc: TestDesc = (&test.desc).into();
			test.desc.name = test::DynTestName(desc.short_file_and_name());
			test
		})
		.collect()
}
