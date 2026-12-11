//! Events the analytics tests record, shared by every crate testing the
//! rollup.
use crate::prelude::*;
use beet_core::prelude::*;

/// A day in milliseconds.
const DAY_MS: u64 = 86_400_000;

/// A page view of `path` `days` ago, in session `session`.
pub fn page_view(days: u64, path: &str, session: u128) -> AnalyticsEvent {
	AnalyticsEvent::new(path, AnalyticsEventData::PageView {
		duration_ms: 12_000,
		referrer: None,
		title: None,
		client: default(),
	})
	.with_session(Some(Uuid::from_u128(session)))
	.with_timestamp(Timestamp::now() - Duration::from_millis(days * DAY_MS))
}
