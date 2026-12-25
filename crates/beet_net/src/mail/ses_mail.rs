//! [`SesMail`]: mail through Amazon SES.
use crate::prelude::*;
use beet_core::prelude::*;

/// Sends mail through Amazon SES as the launch's own identity, on every
/// target: one signed request, no SMTP credential.
///
/// ```bsx
/// <SesMail from="accounts@pds.example" region="us-west-2"/>
/// ```
///
/// Its domain is an identity SES has verified, as beet_infra's
/// `<MailDomainBlock/>` declares one. A new AWS account sends only to
/// addresses it has verified, until AWS lifts that.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = MailSender::on_insert::<Self>)]
pub struct SesMail {
	/// The address it sends from.
	pub from: SmolStr,
	/// The region of its identity, the launch's where none is named.
	#[reflect(default)]
	pub region: Option<SmolStr>,
	/// The configuration set its bounces are counted by.
	#[reflect(default)]
	pub configuration_set: Option<SmolStr>,
}

impl SesMail {
	/// Send `mail` through `client`, signed as whoever it is signed as.
	pub async fn send_through(
		&self,
		client: &AwsClient,
		mail: Mail,
	) -> Result {
		let text = |text: &str| value!({ "Data": text, "Charset": "UTF-8" });
		let mut body = value!({
			"FromEmailAddress": (self.from.as_str()),
			"Destination": { "ToAddresses": [(mail.to.as_str())] },
			"Content": { "Simple": {
				"Subject": (text(&mail.subject)),
				"Body": { "Text": (text(&mail.text)) },
			}},
		});
		if let Some(set) = &self.configuration_set {
			body.insert("ConfigurationSetName", set.as_str())?;
		}
		client
			.send_json(
				AwsRequest::post("SendEmail", "/v2/email/outbound-emails")
					.with_json(&body)?
					// a code in it is no business of an error's
					.with_secret(&mail.text),
			)
			.await?;
		OK
	}
}

impl MailProvider for SesMail {
	fn describe(&self) -> String { format!("SES as {}", self.from) }

	fn send(&self, mail: Mail) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			let region = this
				.region
				.clone()
				.or_else(AwsClient::launch_region)
				.ok_or_else(|| {
					bevyhow!(
						"`<SesMail/>` names no `region`, and neither does the \
						 launch"
					)
				})?;
			this.send_through(&AwsClient::new(AwsService::SES, region), mail)
				.await
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// The request is the one SES documents, and a refusal is an error naming
	/// why and never what was being sent.
	#[beet_core::test]
	async fn sends_as_documented() {
		let sent = Store::<Option<(String, Value)>>::default();
		let ses = SesMail {
			from: "accounts@pds.example".into(),
			region: None,
			configuration_set: Some("accounts".into()),
		};
		let client = |refuse: bool| {
			AwsClient::new(AwsService::SES, "us-west-2")
				.with_credentials(AwsCredentials::new("AKID", "secret"))
				.with_transport(move |request| {
					Box::pin(async move {
						let path = request.path_string();
						let body = request
							.body
							.into_value(Some(MediaType::Json))
							.await?;
						if refuse {
							let echo = body["Content"].to_json_string();
							return Response::status_text(
								StatusCode::BAD_REQUEST,
								echo,
							)
							.with_header(
								"x-amzn-errortype",
								"MessageRejected",
							)
							.xok();
						}
						sent.set(Some((path, body)));
						Response::with_json(&value!({ "MessageId": "1" }))
					})
				})
		};
		let mail = || {
			Mail::new(
				MailAddress::parse("ada@example.com").unwrap(),
				"Your code",
				"123456",
			)
		};
		ses.send_through(&client(false), mail()).await.unwrap();
		let (path, body) = sent.get().unwrap();
		path.xpect_eq("/v2/email/outbound-emails");
		body["Destination"]["ToAddresses"][0]
			.as_str()
			.unwrap()
			.xpect_eq("ada@example.com");
		body["Content"]["Simple"]["Body"]["Text"]["Data"]
			.as_str()
			.unwrap()
			.xpect_eq("123456");
		body["ConfigurationSetName"]
			.as_str()
			.unwrap()
			.xpect_eq("accounts");
		ses.send_through(&client(true), mail())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("MessageRejected")
			.xnot()
			.xpect_contains("123456");
	}
}
