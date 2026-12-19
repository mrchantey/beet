//! `<StandardSiteProbe/>`: the published records checked against the live
//! site.
use super::publishing::*;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Assert the live site claims every record its publications' public repos
/// hold, the way a standard.site reader verifies them:
///
/// - each publication's well-known file answers its uri;
/// - each document's canonical page answers 200 and links both its
///   publication and the document in its head;
/// - the committed index matches the public repos, else `publish` rewrites it;
/// - each announcement is listed in its account's author feed on the
///   [`AppView`] above the step, the public one where none is declared, an
///   AppView listing one post an author dates an instant.
///
/// Reports the documents with no announcement beside, which is no failure.
/// Read only and unauthenticated, the shape of `<AtprotoHandleProbe/>`: run
/// it after a deploy serves a new index. Every failure is collected, so one
/// run names them all.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn StandardSiteProbe(
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let site = PublishingSite::resolve(&cx.caller).await?;
	let step = cx.caller.id();
	let app_view = cx
		.caller
		.world()
		.with_state::<AncestorQuery<&AppView>, _>(move |app_views| {
			app_views.get(step).cloned().unwrap_or_default()
		})
		.await;
	StandardSiteProbe::audit(
		&site,
		async |url: Url| {
			Request::get(url).with_accept(MediaType::Html).send().await
		},
		|did: Did| {
			let app_view = app_view.clone();
			async move {
				app_view
					.author_posts(&did)
					.await?
					.into_iter()
					.map(|post| post.uri)
					.collect::<Vec<_>>()
					.xok()
			}
		},
	)
	.await?;
	Ok(Pass(cx.input))
}

impl StandardSiteProbe {
	/// Check `site`'s records against the site `fetch` answers for an
	/// absolute url, and its announcements against the posts `author_feed`
	/// answers an account's author feed lists. Plain [`Fn`]s rather than
	/// [`AsyncFn`]s, whose borrowing call futures rustc cannot prove `Send`
	/// inside an action.
	async fn audit<
		Fut: Future<Output = Result<Response>>,
		FeedFut: Future<Output = Result<Vec<AtUri>>>,
	>(
		site: &PublishingSite,
		fetch: impl Fn(Url) -> Fut,
		author_feed: impl Fn(Did) -> FeedFut,
	) -> Result {
		let index = site.index().await?;
		let mut failures = Vec::new();
		for publishing in &site.publications {
			let Some(entry) = index.at(&publishing.publication.path) else {
				failures.push(format!(
					"{} holds no publication at `{}`: `{}` writes it",
					publishing.pds.describe(),
					publishing.url,
					StandardSite::WRITTEN_BY
				));
				continue;
			};
			let publication = entry.publication.uri.to_string();
			// the well-known file names the publication
			let well_known = publishing.package.absolute_url(
				StandardSite::well_known_path(&entry.path).as_str(),
			)?;
			match Self::get(&fetch, well_known.clone()).await {
				Ok(body) if body.trim() == publication => {}
				Ok(body) => failures.push(format!(
					"{well_known} answers `{}`, not {publication}",
					body.trim()
				)),
				Err(err) => failures.push(err.to_string()),
			}
			// each document's page links both records
			for document in &entry.documents {
				let url = Url::parse(&publishing.canonical(&document.path))?;
				match Self::get(&fetch, url.clone()).await {
					Ok(html) => {
						for (rel, href) in [
							("site.standard.publication", publication.clone()),
							(
								"site.standard.document",
								document.uri.to_string(),
							),
						] {
							if !html.contains(&format!(
								r#"rel="{rel}" href="{href}""#
							)) {
								failures.push(format!(
									"{url} carries no `<link rel=\"{rel}\" \
									 href=\"{href}\">`"
								));
							}
						}
					}
					Err(err) => failures.push(err.to_string()),
				}
			}
		}
		// each announcement shows in its account's author feed
		for publishing in &site.publications {
			let records = publishing.records().await?;
			let posts = publishing.pds.list::<FeedPost>().await?;
			let mut announced = Vec::new();
			for item in &publishing.announceables {
				if let Some(post) =
					publishing.announced(&records, item, &posts)?
				{
					announced.push((item.label(), post.uri.clone()));
				}
			}
			if announced.is_empty() {
				continue;
			}
			let listed = match author_feed(publishing.pds.did().clone()).await {
				Ok(listed) => listed,
				Err(err) => {
					failures.push(format!(
						"reading {}'s author feed: {err}",
						publishing.pds.describe()
					));
					continue;
				}
			};
			for (label, uri) in announced {
				if !listed.contains(&uri) {
					failures.push(format!(
						"`{label}`'s announcement {uri} is missing from {}'s \
						 author feed, which an AppView lists one post an author \
						 dates an instant in: post it afresh, \
						 `--reannounce={label}`",
						publishing.pds.describe()
					));
				}
			}
		}
		// the committed index is the public repos'
		let derivation = site.declaration.derivation();
		match derivation.read(&site.store).await? {
			None => failures.push(format!(
				"no index at `{}`: `{}` writes it",
				derivation.path,
				StandardSite::WRITTEN_BY
			)),
			Some(body) if body.get_typed::<StandardSiteIndex>()? != index => {
				failures.push(format!(
					"the index at `{}` differs from the public repos: `{}` \
					 rewrites it",
					derivation.path,
					StandardSite::WRITTEN_BY
				))
			}
			Some(_) => {}
		}
		let unannounced = index
			.publications
			.iter()
			.flat_map(|entry| &entry.documents)
			.filter(|document| document.bsky_post.is_none())
			.map(|document| document.path.as_str())
			.collect::<Vec<_>>();
		if !unannounced.is_empty() {
			info!("not yet announced: {}", unannounced.join(", "));
		}
		if !failures.is_empty() {
			bevybail!(
				"standard site probe failed:\n{}",
				failures
					.iter()
					.map(|failure| format!("- {failure}"))
					.collect::<Vec<_>>()
					.join("\n")
			);
		}
		info!(
			"standard site probe passed: {} publication(s) and {} document(s) \
			 verify",
			index.publications.len(),
			index
				.publications
				.iter()
				.map(|entry| entry.documents.len())
				.sum::<usize>()
		);
		Ok(())
	}

	/// The body `fetch` answers for `url`, an error naming it unless 200.
	async fn get<Fut: Future<Output = Result<Response>>>(
		fetch: &impl Fn(Url) -> Fut,
		url: Url,
	) -> Result<String> {
		let response = fetch(url.clone()).await?;
		let status = response.status();
		if status != StatusCode::OK {
			bevybail!("{url} answers {status}");
		}
		response.text().await
	}
}

// over the publishing fixture, a compiled package
#[cfg(all(test, feature = "compile"))]
mod test {
	use super::super::publishing::test::*;
	use super::super::publishing::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// Probe `site` against what its own router serves, each author feed
	/// listing every post.
	#[cfg(feature = "compile")]
	async fn probe(site: &mut Site) -> Result { probe_hiding(site, &[]).await }

	/// Probe `site` against what its own router serves, each author feed
	/// listing every post its account holds but `hidden`, as an AppView
	/// collapsing them would.
	#[cfg(feature = "compile")]
	async fn probe_hiding(site: &mut Site, hidden: &[AtUri]) -> Result {
		let (root, standard_site) = (site.root, site.standard_site);
		let step = site.world.spawn(StandardSiteRef(standard_site)).id();
		let hidden = hidden.to_vec();
		site.world
			.run_async_then(async move |world| {
				let site = PublishingSite::resolve(&world.entity(step)).await?;
				let mut feeds = HashMap::<Did, Vec<AtUri>>::default();
				for publishing in &site.publications {
					let listed = publishing
						.pds
						.list::<FeedPost>()
						.await?
						.into_iter()
						.map(|entry| entry.uri)
						.filter(|uri| !hidden.contains(uri))
						.collect();
					feeds.insert(publishing.pds.did().clone(), listed);
				}
				StandardSiteProbe::audit(
					&site,
					|url: Url| {
						let entity = world.entity(root);
						async move {
							entity
								.exchange(Request::get(url.path_string()))
								.await
								.xok()
						}
					},
					|did: Did| {
						let listed =
							feeds.get(&did).cloned().unwrap_or_default();
						async move { listed.xok() }
					},
				)
				.await
			})
			.await
	}

	/// A published site verifies; a document published since its index was
	/// written fails twice, its page linking no document and the index
	/// behind the public repo.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn verifies_the_served_site() {
		let mut site = Site::new().await;
		probe(&mut site)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`publish` writes it");
		site.publish("--only=blog/full-stack-bevy").await.unwrap();
		probe(&mut site).await.unwrap();
		let standard_site = site.standard_site;
		site.run(
			(StandardSiteRef(standard_site), ExchangeSequence, children![
				StandardSitePublish
			]),
			"--all",
		)
		.await
		.unwrap();
		probe(&mut site)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"blog/ecs-router carries no `<link rel=\"site.standard.document\"",
			)
			.xpect_contains("differs from the public repos");
	}

	/// An announcement the author feed leaves out fails the probe, naming
	/// the reannouncement that posts it afresh.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn the_probe_fails_a_collapsed_post() {
		let mut site = Site::new().await;
		let post = announced(&mut site).await;
		probe(&mut site).await.unwrap();
		probe_hiding(&mut site, &[post.uri.clone()])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("missing from")
			.xpect_contains("`--reannounce=blog/full-stack-bevy`");
	}
}
