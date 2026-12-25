use beet_core::prelude::*;

/// Sending the operator to an authorization page: always a notice through
/// the [`OperatorPrompt`] (the url printed, so a terminal makes it a link),
/// and on a desktop the page opened in the default browser as well.
pub struct OAuthBrowser;

impl OAuthBrowser {
	/// Show `url` to the operator as `subject`, ie `an Identity Center sign
	/// in`, opening it where the platform can.
	pub async fn open(subject: &str, url: &str) -> Result {
		OperatorPrompt::ask(
			OperatorAsk::notice(
				subject,
				format!("open this url in a browser to sign in:\n\n  {url}\n"),
			)
			.with_instead(
				"run the login in a terminal, or pass `--no-browser` from a \
				machine without one",
			),
		)
		.await?;
		Self::launch(url);
		OK
	}

	/// [`open`](Self::open) `url`, then ask for the address the browser landed
	/// on, for a redirect nothing on this machine receives.
	pub async fn open_and_paste(subject: &str, url: &str) -> Result<String> {
		Self::open(subject, url).await?;
		OperatorPrompt::ask(
			OperatorAsk::secret_line(
				subject,
				"once approved, paste the address the browser landed on:",
			)
			.with_instead("run the login in a terminal"),
		)
		.await
	}

	/// Show `code` to the operator as `subject`, to confirm at `url` from any
	/// machine.
	pub async fn show_code(subject: &str, url: &str, code: &str) -> Result {
		OperatorPrompt::ask(
			OperatorAsk::notice(
				subject,
				format!(
					"open this url on any machine and confirm the code \
					{code}:\n\n  {url}\n"
				),
			)
			.with_instead("run the login in a terminal"),
		)
		.await?;
		OK
	}

	/// Open `url` with the platform's opener, best effort: a machine without
	/// one has the url as it was shown.
	pub fn launch(url: &str) {
		cfg_if! {
			if #[cfg(all(feature = "fs", not(target_arch = "wasm32")))] {
				let opener = match cfg!(target_os = "macos") {
					true => "open",
					false => "xdg-open",
				};
				// detached: the opener hands the url on and must outlive
				// this call, where a dropped handle would kill it first
				match ChildProcess::new(opener).with_args([url]).spawn() {
					Ok(opener) => opener.detach(),
					Err(err) => {
						debug!("no browser opened ({err}): the url above is the way in")
					}
				}
			} else {
				let _ = url;
			}
		}
	}
}
