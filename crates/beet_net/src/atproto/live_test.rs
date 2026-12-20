//! The suites that talk to the network: unauthenticated reads of real
//! accounts, and writes to the test org the module docs' runbook sets up,
//! skipped with a note naming its secret when it is absent.
//!
//! Ignored by default, since they need the network: `just test-atproto-live`
//! compiles them with a transport and opts in.
use crate::prelude::*;
use beet_core::prelude::*;

/// beet.org's did, whose profile carries a blob.
const BEET_ORG: &str = "did:plc:vgxy56shhs3t3b2mu2avizjf";

/// A record read from a real PDS answers the cid the emulator computes for
/// its body, which is what keeps a PDS in a bucket and one on the network
/// interchangeable.
#[ignore = "live: talks to the public network"]
#[beet_core::test(timeout_ms = 30_000)]
async fn a_live_record_cid_matches() {
	let entry = Pds::new(XrpcPds::new(Did::parse(BEET_ORG).unwrap()))
		.get_record(&nsid!("app.bsky.actor.profile"), &Rkey::SELF)
		.await
		.unwrap()
		.unwrap();
	entry.value.cid().xpect_eq(entry.cid);
}

/// Both resolvers agree on beet.org's handles.
#[ignore = "live: talks to the public network"]
#[beet_core::test(timeout_ms = 30_000)]
async fn resolves_live_handles() {
	let did = Did::parse(BEET_ORG).unwrap();
	HandleResolver::default()
		.resolve("beet.org")
		.await
		.unwrap()
		.xpect_eq(did.clone());
	HandleResolver::service(AppView::PUBLIC)
		.resolve("@beet.org")
		.await
		.unwrap()
		.xpect_eq(did.clone());
	DidResolver::default()
		.resolve(&did)
		.await
		.unwrap()
		.handle()
		.xpect_eq(Some("beet.org"));
}

/// A read-only repo refuses a write naming the missing secret, before any
/// request.
#[ignore = "live: talks to the public network"]
#[beet_core::test(timeout_ms = 30_000)]
async fn a_read_only_repo_refuses_writes() {
	Pds::new(XrpcPds::new(Did::parse(BEET_ORG).unwrap()))
		.put_record(
			&nsid!("com.example.doc"),
			Rkeyed::new(
				Rkey::parse("never").unwrap(),
				value!({}).try_into().unwrap(),
			),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("names no `secret`");
}

/// The converge suite the emulator passes, against the test org, whose
/// handle resolves to it once claimed.
#[ignore = "live: talks to the public network"]
#[beet_core::test(timeout_ms = 120_000)]
async fn converges_a_live_repo() {
	let Some(pds) = XrpcPds::test_org() else {
		return;
	};
	HandleResolver::default()
		.resolve(XrpcPds::TEST_ORG_HANDLE)
		.await
		.unwrap()
		.xpect_eq(pds.did().clone());
	super::converge::test::converge_suite(&pds).await;
}

/// The test org's PDS runs a version whose proxy checks a `did#service`
/// audience (`@atproto/pds` 0.5.31), and signs a service auth token for a
/// call of the records' methods, which verifies against the account's did
/// document through the public PLC directory.
#[ignore = "live: talks to the public network"]
#[beet_core::test(timeout_ms = 60_000)]
async fn signs_a_live_service_auth() {
	let Some(repo) = XrpcPds::test_org_repo() else {
		return;
	};
	let health = Request::get(format!(
		"{}/xrpc/_health",
		repo.endpoint().await.unwrap()
	))
	.send()
	.await
	.unwrap()
	.json::<Value>()
	.await
	.unwrap();
	runs_at_least_0_5_31(health["version"].as_str().unwrap())
		.await
		.xpect_true();
	let aud = RecordsClient::service("beet.org");
	let lxm = RecordsClient::GET_RECORD;
	let token = repo
		.call("com.atproto.server.getServiceAuth", true, |url| {
			Request::get(url)
				.with_param("aud", &aud)
				.with_param("lxm", lxm.as_str())
				.xok()
		})
		.await
		.unwrap()
		.json::<Value>()
		.await
		.unwrap()["token"]
		.as_str()
		.unwrap()
		.to_string();
	ServiceAuth::verify(
		&token,
		&aud,
		&lxm,
		&DidResolver::default(),
		Timestamp::now(),
	)
	.await
	.unwrap()
	.iss
	.xpect_eq(Did::parse(XrpcPds::TEST_ORG_DID).unwrap());
}

/// Whether a PDS reporting `version` at `_health` runs `@atproto/pds`
/// 0.5.31 or later: a release by its number, else a build of Bluesky's
/// hosted PDS, which reports its commit, by GitHub's comparison of that
/// commit with the release's tag.
async fn runs_at_least_0_5_31(version: &str) -> bool {
	const TAG: &str = "@atproto/pds@0.5.31";
	let release = version
		.split('.')
		.map(|part| part.parse::<u32>())
		.collect::<Result<Vec<_>, _>>();
	if let Ok(release) = release {
		return release >= vec![0, 5, 31];
	}
	let compare = Request::get(format!(
		"https://api.github.com/repos/bluesky-social/atproto/compare/{TAG}...{version}"
	))
	.with_user_agent("beet-live-test")
	.send()
	.await
	.unwrap()
	.json::<Value>()
	.await
	.unwrap();
	matches!(compare["status"].as_str(), Ok("ahead" | "identical"))
}

/// The AppView's hydration paths: a published feed page, the same posts
/// fetched again by uri, and the thread of the first.
#[ignore = "live: talks to the public network"]
#[beet_core::test(timeout_ms = 60_000)]
async fn reads_the_live_appview() {
	let appview = AppView::default();
	let page = appview
		.get_feed(AppView::DISCOVER_FEED, 3, None)
		.await
		.unwrap()
		.feed;
	// the AppView omits entries it will not serve (deleted, moderated), so a
	// page is at most the limit asked for
	page.len().xpect_greater_than(0).xpect_less_or_equal_to(3);
	let uris = page
		.iter()
		.map(|item| item.post.uri.clone())
		.collect::<Vec<_>>();
	appview
		.get_posts(&uris)
		.await
		.unwrap()
		.into_iter()
		.map(|post| post.uri)
		.collect::<Vec<_>>()
		.xpect_eq(uris.clone());
	appview
		.get_post_thread(&uris[0], 1, 0)
		.await
		.unwrap()
		.post()
		.unwrap()
		.post
		.uri
		.xpect_eq(uris[0].clone());
}

/// beet.org's author feed lists its own posts, each authored by it, paged to
/// its end.
#[ignore = "live: talks to the public network"]
#[beet_core::test(timeout_ms = 60_000)]
async fn reads_a_live_author_feed() {
	let did = Did::parse(BEET_ORG).unwrap();
	let posts = AppView::default().author_posts(&did).await.unwrap();
	posts.len().xpect_greater_than(0);
	posts.iter().all(|post| post.author.did == did).xpect_true();
}
