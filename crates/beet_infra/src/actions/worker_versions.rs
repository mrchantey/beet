//! [`WorkerVersions`]: the versions Cloudflare holds of a Worker, by the
//! release each pins.
use crate::actions::cloudflare_api_ext;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The versions of one Worker the account still holds, each its code, assets,
/// vars, secrets and bindings as one deploy uploaded them.
///
/// A deploy pins the release it serves in the version's `vars`, so the version
/// that served a release is found by the release alone, with nothing recorded
/// beside it.
pub(crate) struct WorkerVersions {
	/// The Worker's own url at the api.
	url: SmolStr,
	/// The bearer of every call.
	token: SmolStr,
}

impl WorkerVersions {
	/// The var a version names its release's cid in, as the runtime parses it.
	const CID_VAR: &'static str = "BEET_PACKAGE_CID";

	/// The versions of `worker` in `account`, reached with `token`.
	pub(crate) fn new(
		account: &CloudflareAccount,
		worker: &str,
		token: SmolStr,
	) -> Self {
		Self {
			url: format!(
				"{}/accounts/{}/workers/scripts/{worker}",
				cloudflare_api_ext::API_BASE,
				account.id()
			)
			.into(),
			token,
		}
	}

	/// Send all traffic to the newest version that served the release `cid`,
	/// answering its id, or `None` where the account holds none, ie one
	/// further back than the 100 newest.
	///
	/// ## Errors
	/// Errors where a call is refused, as a
	/// [`cloudflare_api_ext::CloudflareApiError`], ie Cloudflare will not
	/// deploy a version where a secret changed since.
	pub(crate) async fn restore(&self, cid: &Cid) -> Result<Option<SmolStr>> {
		let Some(id) = self.serving(cid).await? else {
			return None.xok();
		};
		cloudflare_api_ext::send(
			Request::post(format!("{}/deployments", self.url))
				.with_auth_bearer(&self.token)
				.with_json_body(&value!({
					"strategy": "percentage",
					"versions": [{ "version_id": &id, "percentage": 100 }],
				}))?,
			"deploying the Worker version that served the release",
		)
		.await?;
		Some(id).xok()
	}

	/// The id of the newest deployable version pinning the release `cid`. The
	/// listing holds no vars, so each is read in turn, newest first.
	async fn serving(&self, cid: &Cid) -> Result<Option<SmolStr>> {
		let cid = cid.to_string();
		let listed = cloudflare_api_ext::send(
			Request::get(format!("{}/versions?deployable=true", self.url))
				.with_auth_bearer(&self.token),
			"listing the Worker's versions",
		)
		.await?;
		for version in listed["result"]["items"].as_list()?.iter() {
			let id = version["id"].as_str()?;
			let version = cloudflare_api_ext::send(
				Request::get(format!("{}/versions/{id}", self.url))
					.with_auth_bearer(&self.token),
				"reading a Worker version",
			)
			.await?;
			if Self::pinned(&version["result"]) == Some(cid.as_str()) {
				return Some(id.into()).xok();
			}
		}
		None.xok()
	}

	/// The cid of the release `version` pins.
	fn pinned(version: &Value) -> Option<&str> {
		version["resources"]["bindings"]
			.as_list()
			.ok()?
			.iter()
			.find(|binding| {
				binding["name"].as_str().ok() == Some(Self::CID_VAR)
			})?["text"]
			.as_str()
			.ok()
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use std::io::Read;
	use std::io::Write;

	/// An account holding version `three` and `two` of the release `new` and
	/// `one` of `old`, answering `calls` calls, each request line and body it
	/// was sent handed back.
	fn account(
		calls: usize,
	) -> (WorkerVersions, std::thread::JoinHandle<Vec<String>>) {
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let url = format!("http://{}", listener.local_addr().unwrap()).into();
		let answer = |line: &str| {
			let pins = |release: &[u8]| {
				format!(
					r#"{{"resources":{{"bindings":[{{"name":"SITE","type":"r2_bucket"}},{{"name":"BEET_PACKAGE_CID","type":"plain_text","text":"{}"}}]}}}}"#,
					Cid::raw(release)
				)
			};
			let result = match line.split(' ').nth(1).unwrap() {
				"/versions?deployable=true" => {
					r#"{"items":[{"id":"three"},{"id":"two"},{"id":"one"}]}"#
						.to_string()
				}
				"/versions/one" => pins(b"old"),
				"/deployments" => "{}".into(),
				_ => pins(b"new"),
			};
			format!(r#"{{"success":true,"result":{result}}}"#)
		};
		let server = std::thread::spawn(move || {
			(0..calls)
				.map(|_| {
					let (mut stream, _) = listener.accept().unwrap();
					let mut request = String::new();
					let mut chunk = [0; 4096];
					// whole once its head has ended and its body, if any, has
					while !request.split_once("\r\n\r\n").is_some_and(
						|(head, body)| {
							!head.starts_with("POST") || body.ends_with('}')
						},
					) {
						let read = stream.read(&mut chunk).unwrap();
						request.push_str(
							core::str::from_utf8(&chunk[..read]).unwrap(),
						);
					}
					let (head, body) = request.split_once("\r\n\r\n").unwrap();
					let line = head.lines().next().unwrap();
					let answer = answer(line);
					write!(
						stream,
						"HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\
						connection: close\r\n\r\n{answer}",
						answer.len()
					)
					.unwrap();
					format!("{line} {body}")
				})
				.collect()
		});
		(
			WorkerVersions {
				url,
				token: "token".into(),
			},
			server,
		)
	}

	/// A release goes back to the newest version that served it, whole and
	/// with nothing built.
	#[beet_core::test]
	async fn restores_the_version_that_served_a_release() {
		let (versions, server) = account(5);
		versions
			.restore(&Cid::raw(b"old"))
			.await
			.unwrap()
			.xpect_eq(Some("one".into()));
		let sent = server.join().unwrap();
		let deployed = sent.last().unwrap();
		deployed.as_str().xpect_starts_with("POST /deployments ");
		deployed
			.as_str()
			.xpect_contains(r#""version_id":"one""#)
			.xpect_contains(r#""percentage":100"#);

		// two versions served it: the newest is read first
		let (versions, server) = account(3);
		versions
			.restore(&Cid::raw(b"new"))
			.await
			.unwrap()
			.xpect_eq(Some("three".into()));
		server.join().unwrap().len().xpect_eq(3);
	}

	/// A release no version pins deploys nothing.
	#[beet_core::test]
	async fn answers_none_for_a_release_no_version_served() {
		let (versions, server) = account(4);
		versions
			.restore(&Cid::raw(b"never"))
			.await
			.unwrap()
			.xpect_none();
		server
			.join()
			.unwrap()
			.iter()
			.any(|line| line.starts_with("POST"))
			.xpect_false();
	}
}
