//! Reading back the authentication reports the server analysed.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// `<MailReports/>`: summarize the DMARC aggregate and TLS-RPT reports the
/// server analysed, one line per report.
///
/// Reports addressed to a domain's published report addresses never reach a
/// mailbox: provision turns on inbound analysis for exactly those addresses
/// ([`StalwartPlan::report_settings`]), so the server parses each into an
/// `x:DmarcExternalReport` or `x:TlsExternalReport`, and this verb is how a
/// person reads them. Each line is the received date, the reporter, the
/// policy domains, the period covered, and how many messages (DMARC) or
/// sessions (TLS) passed and failed, DMARC also counting the
/// [`Partial`](DmarcVerdict::Partial) messages that passed on one identifier.
///
/// Signs in as the server's administrator ([`MailStack::admin_client`]), and
/// reads only what the server still holds, 30 days by default.
#[action]
#[derive(Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn MailReports(
	/// Only reports with a failing or partial row, each listed: a DMARC source
	/// ip, its message count, its verdict and its dkim and spf results, or a
	/// TLS failure type, its session count and the receiving host.
	#[param]
	failures: bool,
	/// How far back to read, unit-suffixed, ie `30d` (default 7d).
	#[param]
	since: Option<Duration>,
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let mail = MailStack::of(&cx.caller).await?;
	let client = mail.admin_client().await?;
	let dmarc = MailReports::read::<DmarcExternalReport>(
		&client,
		DmarcExternalReport::OBJECT,
	)
	.await?;
	let tls = MailReports::read::<TlsExternalReport>(
		&client,
		TlsExternalReport::OBJECT,
	)
	.await?;
	let since = Timestamp::now() - since.unwrap_or(MailReports::DEFAULT_SINCE);
	cross_log!("{}", MailReports::summarize(&dmarc, &tls, since, failures));
	Pass(cx.input).xok()
}

impl MailReports {
	/// How far back `mail/reports` reads when no `--since` is given.
	pub const DEFAULT_SINCE: Duration = Duration::from_secs(7 * 86_400);

	/// The summary `mail/reports` prints: every report received at or after
	/// `since`, oldest first, only those with a failing or partial row when
	/// `failures`, which also lists each such row below its report.
	pub fn summarize(
		dmarc: &[DmarcExternalReport],
		tls: &[TlsExternalReport],
		since: Timestamp,
		failures: bool,
	) -> String {
		let mut lines = dmarc
			.iter()
			.map(DmarcExternalReport::line)
			.chain(tls.iter().map(TlsExternalReport::line))
			.filter(|line| line.received >= since)
			.collect::<Vec<_>>();
		let received = lines.len();
		lines.retain(|line| !failures || line.has_findings());
		lines.sort_by_key(|line| line.received);

		let since = Date::from(since);
		match (lines.is_empty(), failures) {
			(true, false) => format!("no reports received since {since}"),
			(true, true) => format!(
				"no failing reports since {since}, of {received} received"
			),
			(false, _) => lines
				.iter()
				.map(|line| line.render(failures))
				.collect::<Vec<_>>()
				.join("\n"),
		}
	}

	/// Every stored object of `object_type`, a body that does not parse
	/// skipped with a warning, so one report in an unexpected shape never
	/// hides the rest.
	async fn read<T: serde::de::DeserializeOwned>(
		client: &JmapClient,
		object_type: &str,
	) -> Result<Vec<T>> {
		client
			.list(object_type)
			.await?
			.into_iter()
			.filter_map(|body| {
				let id =
					body["id"].as_str().ok().unwrap_or_default().to_string();
				body.into_serde::<T>()
					.map_err(|err| warn!("skipped {object_type} {id}: {err}"))
					.ok()
			})
			.collect::<Vec<_>>()
			.xok()
	}
}

/// A DMARC aggregate report the server analysed, as `x:DmarcExternalReport`
/// stores it. Only the properties [`MailReports`] reads.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DmarcExternalReport {
	/// The address the report came from, ie `noreply-dmarc-support@google.com`.
	pub from: SmolStr,
	/// When the report message arrived.
	#[serde(with = "timestamp_iso8601")]
	pub received_at: Timestamp,
	/// The parsed aggregate.
	pub report: DmarcReport,
}

/// The aggregate inside a [`DmarcExternalReport`], ie `x:DmarcReport`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DmarcReport {
	/// The organization reporting, ie `google.com`.
	#[serde(default)]
	pub org_name: SmolStr,
	/// The domain whose published policy the records were evaluated against.
	#[serde(default)]
	pub policy_domain: SmolStr,
	/// The start of the period reported.
	#[serde(with = "timestamp_iso8601")]
	pub date_range_begin: Timestamp,
	/// The end of the period reported.
	#[serde(with = "timestamp_iso8601")]
	pub date_range_end: Timestamp,
	/// One row per source and result.
	#[serde(default)]
	pub records: JmapList<DmarcReportRecord>,
}

/// One row of a [`DmarcReport`]: the messages one source sent with one result.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DmarcReportRecord {
	/// The sending server's address.
	#[serde(default)]
	pub source_ip: Option<SmolStr>,
	/// How many messages this row covers.
	#[serde(default)]
	pub count: u64,
	/// The `From` header's domain.
	#[serde(default)]
	pub header_from: SmolStr,
	/// What the receiver did with the messages.
	#[serde(default)]
	pub evaluated_disposition: DmarcDisposition,
	/// The aligned DKIM result.
	#[serde(default)]
	pub evaluated_dkim: DmarcResult,
	/// The aligned SPF result.
	#[serde(default)]
	pub evaluated_spf: DmarcResult,
}

impl DmarcReportRecord {
	/// How this row's messages fared, read off the two aligned results.
	pub fn verdict(&self) -> DmarcVerdict {
		match (
			self.evaluated_dkim == DmarcResult::Pass,
			self.evaluated_spf == DmarcResult::Pass,
		) {
			(true, true) => DmarcVerdict::Pass,
			(false, false) => DmarcVerdict::Fail,
			_ => DmarcVerdict::Partial,
		}
	}
}

/// A [`DmarcReportRecord`]'s outcome, the DMARC verdict split by how many
/// aligned identifiers carried it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DmarcVerdict {
	/// Both DKIM and SPF passed aligned.
	Pass,
	/// DMARC passed on one identifier alone: a forwarder (SPF broken, the
	/// DKIM signature intact), or a sender of this domain missing a signature
	/// or an SPF entry, which survives only while the other holds.
	Partial,
	/// Neither passed, so DMARC failed: a spoof, or a sender of this domain
	/// neither signing nor listed.
	Fail,
}

/// An aligned DKIM or SPF result in a [`DmarcReportRecord`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DmarcResult {
	/// The identifier authenticated and aligned.
	Pass,
	/// It did not.
	Fail,
	/// The reporter gave no result, or one this release does not know.
	#[default]
	#[serde(other)]
	Unspecified,
}

impl DmarcResult {
	/// The schema's own name for the result.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Pass => "pass",
			Self::Fail => "fail",
			Self::Unspecified => "unspecified",
		}
	}
}

/// What a receiver did with the messages of a [`DmarcReportRecord`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DmarcDisposition {
	/// Delivered as is.
	None,
	/// Delivered, the policy passing.
	Pass,
	/// Delivered to spam.
	Quarantine,
	/// Refused.
	Reject,
	/// The reporter gave none, or one this release does not know.
	#[default]
	#[serde(other)]
	Unspecified,
}

impl DmarcDisposition {
	/// The schema's own name for the disposition.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::None => "none",
			Self::Pass => "pass",
			Self::Quarantine => "quarantine",
			Self::Reject => "reject",
			Self::Unspecified => "unspecified",
		}
	}
}

/// A TLS-RPT report the server analysed, as `x:TlsExternalReport` stores it.
/// Only the properties [`MailReports`] reads.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TlsExternalReport {
	/// The address the report came from.
	pub from: SmolStr,
	/// When the report message arrived.
	#[serde(with = "timestamp_iso8601")]
	pub received_at: Timestamp,
	/// The parsed report.
	pub report: TlsReport,
}

/// The report inside a [`TlsExternalReport`], ie `x:TlsReport`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TlsReport {
	/// The organization reporting, ie `Google Inc.`.
	#[serde(default)]
	pub organization_name: Option<SmolStr>,
	/// The start of the period reported.
	#[serde(with = "timestamp_iso8601")]
	pub date_range_start: Timestamp,
	/// The end of the period reported.
	#[serde(with = "timestamp_iso8601")]
	pub date_range_end: Timestamp,
	/// One entry per policy the reporter evaluated.
	#[serde(default)]
	pub policies: JmapList<TlsReportPolicy>,
}

/// The sessions one [`TlsReport`] counted against one domain's policy.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TlsReportPolicy {
	/// The domain the policy belongs to.
	#[serde(default)]
	pub policy_domain: SmolStr,
	/// Sessions that negotiated TLS as the policy requires.
	#[serde(default)]
	pub total_successful_sessions: u64,
	/// Sessions that did not.
	#[serde(default)]
	pub total_failed_sessions: u64,
	/// Why they did not, grouped by cause.
	#[serde(default)]
	pub failure_details: JmapList<TlsFailureDetails>,
}

/// One cause of failed sessions in a [`TlsReportPolicy`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TlsFailureDetails {
	/// The failure, as the schema's `TlsResultType`, ie `certificateExpired`.
	#[serde(default)]
	pub result_type: SmolStr,
	/// How many sessions failed this way.
	#[serde(default)]
	pub failed_session_count: u64,
	/// The receiving server's name.
	#[serde(default)]
	pub receiving_mx_hostname: Option<SmolStr>,
	/// The receiving server's address.
	#[serde(default)]
	pub receiving_ip: Option<SmolStr>,
	/// The address the reporter sent from.
	#[serde(default)]
	pub sending_mta_ip: Option<SmolStr>,
}

impl DmarcExternalReport {
	/// The object type the server stores these as.
	pub const OBJECT: &'static str = "x:DmarcExternalReport";

	/// Messages are counted, each record's `count` taking its
	/// [`verdict`](DmarcReportRecord::verdict) whole.
	fn line(&self) -> ReportLine {
		let report = &self.report;
		let messages = |verdict: DmarcVerdict| {
			report
				.records
				.iter()
				.filter(|record| record.verdict() == verdict)
				.map(|record| record.count)
				.sum()
		};
		ReportLine {
			received: self.received_at,
			kind: "dmarc",
			reporter: ReportLine::reporter(&report.org_name, &self.from),
			domains: report.policy_domain.to_string(),
			begin: report.date_range_begin,
			end: report.date_range_end,
			passed: messages(DmarcVerdict::Pass),
			partial: Some(messages(DmarcVerdict::Partial)),
			failed: messages(DmarcVerdict::Fail),
			findings: report
				.records
				.iter()
				.filter(|record| record.verdict() != DmarcVerdict::Pass)
				.map(|record| {
					format!(
						"{} x{} from {}: dmarc {} (dkim {}, spf {}), {}",
						record.source_ip.as_deref().unwrap_or("(no ip)"),
						record.count,
						record.header_from,
						match record.verdict() {
							DmarcVerdict::Fail => "fail",
							_ => "pass",
						},
						record.evaluated_dkim.as_str(),
						record.evaluated_spf.as_str(),
						record.evaluated_disposition.as_str(),
					)
				})
				.collect(),
		}
	}
}

impl TlsExternalReport {
	/// The object type the server stores these as.
	pub const OBJECT: &'static str = "x:TlsExternalReport";

	/// Sessions are counted, summed over every policy.
	fn line(&self) -> ReportLine {
		let report = &self.report;
		let mut domains = Vec::<&str>::new();
		for policy in report.policies.iter() {
			if !domains.contains(&policy.policy_domain.as_str()) {
				domains.push(&policy.policy_domain);
			}
		}
		ReportLine {
			received: self.received_at,
			kind: "tls",
			reporter: ReportLine::reporter(
				report.organization_name.as_deref().unwrap_or_default(),
				&self.from,
			),
			domains: domains.join(","),
			begin: report.date_range_start,
			end: report.date_range_end,
			passed: report
				.policies
				.iter()
				.map(|policy| policy.total_successful_sessions)
				.sum(),
			partial: None,
			failed: report
				.policies
				.iter()
				.map(|policy| policy.total_failed_sessions)
				.sum(),
			findings: report
				.policies
				.iter()
				.flat_map(|policy| policy.failure_details.iter())
				.map(|detail| {
					let receiver = match (
						&detail.receiving_mx_hostname,
						&detail.receiving_ip,
					) {
						(Some(host), Some(ip)) => format!("{host} ({ip})"),
						(Some(host), None) => host.to_string(),
						(None, Some(ip)) => ip.to_string(),
						(None, None) => "(no receiver)".to_string(),
					};
					format!(
						"{} x{} at {receiver}, from {}",
						detail.result_type,
						detail.failed_session_count,
						detail.sending_mta_ip.as_deref().unwrap_or("(no ip)"),
					)
				})
				.collect(),
		}
	}
}

/// One report as [`MailReports::summarize`] prints it, either kind.
struct ReportLine {
	received: Timestamp,
	kind: &'static str,
	reporter: SmolStr,
	domains: String,
	begin: Timestamp,
	end: Timestamp,
	/// Messages (DMARC) or sessions (TLS) that passed.
	passed: u64,
	/// DMARC messages that passed on one identifier, `None` for TLS, which
	/// has no such middle.
	partial: Option<u64>,
	/// Messages or sessions that failed.
	failed: u64,
	/// One line per partial or failing source, or failure cause.
	findings: Vec<String>,
}

impl ReportLine {
	/// A reporter's name, else the address its report came from.
	fn reporter(name: &str, from: &SmolStr) -> SmolStr {
		match name.trim().is_empty() {
			true => from.clone(),
			false => name.into(),
		}
	}

	/// Whether anything here is worth `--failures` listing.
	fn has_findings(&self) -> bool {
		self.failed > 0 || self.partial.unwrap_or_default() > 0
	}

	/// `2026-12-15  dmarc  google.com  beetmash.com  2026-12-14  12 pass, 0 partial, 0 fail`,
	/// each finding indented below when `failures`.
	fn render(&self, failures: bool) -> String {
		let (begin, end) = (Date::from(self.begin), Date::from(self.end));
		let period = match begin == end {
			true => begin.to_string(),
			false => format!("{begin}..{end}"),
		};
		let partial = self
			.partial
			.map(|partial| format!("{partial} partial, "))
			.unwrap_or_default();
		let mut out = format!(
			"{}  {:<5}  {}  {}  {period}  {} pass, {partial}{} fail",
			Date::from(self.received),
			self.kind,
			self.reporter,
			self.domains,
			self.passed,
			self.failed,
		);
		if failures {
			for finding in &self.findings {
				out.push_str("\n  ");
				out.push_str(finding);
			}
		}
		out
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A `List` as the wire keys it, `{"0": .., "1": ..}`.
	fn keyed(items: Vec<Value>) -> Value {
		items
			.into_iter()
			.enumerate()
			.map(|(index, item)| (SmolStr::from(index.to_string()), item))
			.collect::<Map>()
			.xmap(Value::Map)
	}

	/// A day's report from one reporter, built from the pinned schema's shape.
	fn dmarc(records: Vec<Value>) -> DmarcExternalReport {
		value!({
			"id": "a1",
			"from": "noreply-dmarc-support@google.com",
			"to": { "dmarc@beetmash.com": true },
			"subject": "Report domain: beetmash.com",
			"receivedAt": "2026-12-15T03:12:00Z",
			"expiresAt": "2027-01-14T03:12:00Z",
			"report": {
				"orgName": "google.com",
				"reportId": "1234",
				"email": "noreply-dmarc-support@google.com",
				"dateRangeBegin": "2026-12-14T00:00:00Z",
				"dateRangeEnd": "2026-12-14T23:59:59Z",
				"policyDomain": "beetmash.com",
				"policyDisposition": "reject",
				"records": keyed(records),
			},
		})
		.into_serde()
		.unwrap()
	}

	fn tls(failed: u64, details: Vec<Value>) -> TlsExternalReport {
		value!({
			"id": "b1",
			"from": "noreply-smtp-tls-reporting@google.com",
			"receivedAt": "2026-12-16T05:00:00Z",
			"report": {
				"organizationName": "Google Inc.",
				"reportId": "5678",
				"dateRangeStart": "2026-12-14T00:00:00Z",
				"dateRangeEnd": "2026-12-15T00:00:00Z",
				"policies": keyed(vec![value!({
					"policyType": "sts",
					"policyDomain": "beetmash.com",
					"totalSuccessfulSessions": 40,
					"totalFailedSessions": failed,
					"failureDetails": keyed(details),
				})]),
			},
		})
		.into_serde()
		.unwrap()
	}

	fn record(ip: &str, count: u64, dkim: &str, spf: &str) -> Value {
		value!({
			"sourceIp": ip,
			"count": count,
			"headerFrom": "beetmash.com",
			"evaluatedDisposition": match (dkim, spf) {
				("pass", _) | (_, "pass") => "none",
				_ => "reject",
			},
			"evaluatedDkim": dkim,
			"evaluatedSpf": spf,
			"dkimResults": keyed(vec![value!({ "domain": "beetmash.com", "selector": "stalwart", "result": dkim })]),
			"spfResults": keyed(vec![value!({ "domain": "beetmash.com", "scope": "mfrom", "result": spf })]),
		})
	}

	fn since() -> Timestamp {
		Timestamp::parse_rfc3339("2026-12-09T00:00:00Z").unwrap()
	}

	/// A forwarder's row (dkim passing, spf failing) still passes DMARC, so it
	/// counts as partial and only the spoofed row as failing.
	#[beet_core::test]
	fn summarizes_a_dmarc_report() {
		let report = dmarc(vec![
			record("203.0.113.5", 12, "pass", "pass"),
			record("198.51.100.7", 2, "pass", "fail"),
			record("192.0.2.9", 3, "fail", "fail"),
		]);
		MailReports::summarize(&[report], &[], since(), false).xpect_eq(
			"2026-12-15  dmarc  google.com  beetmash.com  2026-12-14  12 pass, 2 partial, 3 fail",
		);
	}

	#[beet_core::test]
	fn summarizes_a_tls_report() {
		MailReports::summarize(&[], &[tls(0, vec![])], since(), false)
			.xpect_eq(
				"2026-12-16  tls    Google Inc.  beetmash.com  2026-12-14..2026-12-15  40 pass, 0 fail",
			);
	}

	/// A clean report is left out, a partial or failing row is listed with its
	/// verdict, and a TLS failure with its cause.
	#[beet_core::test]
	fn lists_only_failures() {
		let clean = dmarc(vec![record("203.0.113.5", 12, "pass", "pass")]);
		let spoofed = dmarc(vec![
			record("203.0.113.5", 12, "pass", "pass"),
			record("198.51.100.7", 2, "pass", "fail"),
			record("192.0.2.9", 3, "fail", "fail"),
		]);
		let failing_tls = tls(2, vec![value!({
			"resultType": "certificateExpired",
			"failedSessionCount": 2,
			"receivingMxHostname": "mail.beetmash.com",
			"receivingIp": "203.0.113.1",
			"sendingMtaIp": "209.85.0.1",
		})]);
		MailReports::summarize(
			&[clean, spoofed],
			&[failing_tls],
			since(),
			true,
		)
		.xpect_eq(
			"2026-12-15  dmarc  google.com  beetmash.com  2026-12-14  12 pass, 2 partial, 3 fail\n  198.51.100.7 x2 from beetmash.com: dmarc pass (dkim pass, spf fail), none\n  192.0.2.9 x3 from beetmash.com: dmarc fail (dkim fail, spf fail), reject\n2026-12-16  tls    Google Inc.  beetmash.com  2026-12-14..2026-12-15  40 pass, 2 fail\n  certificateExpired x2 at mail.beetmash.com (203.0.113.1), from 209.85.0.1",
		);
	}

	#[beet_core::test]
	fn an_empty_window_says_so() {
		let clean = dmarc(vec![record("203.0.113.5", 12, "pass", "pass")]);
		let later = Timestamp::parse_rfc3339("2026-12-16T00:00:00Z").unwrap();
		MailReports::summarize(&[clean.clone()], &[], later, false)
			.xpect_eq("no reports received since 2026-12-16");
		MailReports::summarize(&[clean], &[], since(), true)
			.xpect_eq("no failing reports since 2026-12-09, of 1 received");
	}

	/// A result this release does not know reads as unspecified rather than
	/// failing the whole report.
	#[beet_core::test]
	fn an_unknown_result_is_unspecified() {
		let report = dmarc(vec![record("203.0.113.5", 1, "temperror", "none")]);
		report.report.records[0]
			.evaluated_dkim
			.xpect_eq(DmarcResult::Unspecified);
	}

	/// REGRESSION: every list in a stored report is keyed by index, and was
	/// read as an array, so each live report was skipped. Google's first
	/// DMARC and TLS reports for the stack, verbatim but trimmed to one row per list.
	#[beet_core::test]
	fn reads_a_stored_report() {
		let dmarc = value!({
			"report": {
				"version": 1.0,
				"orgName": "google.com",
				"email": "noreply-dmarc-support@google.com",
				"extraContactInfo": "https://support.google.com/a/answer/2466580",
				"reportId": "5581235828630750239",
				"dateRangeBegin": "2026-12-16T00:00:00Z",
				"dateRangeEnd": "2026-12-16T23:59:59Z",
				"errors": {},
				"policyDomain": "beetmash.com",
				"policyVersion": null,
				"policyAdkim": "relaxed",
				"policyAspf": "relaxed",
				"policyDisposition": "reject",
				"policySubdomainDisposition": "reject",
				"policyTestingMode": false,
				"policyFailureReportingOptions": {},
				"records": {
					"0": {
						"sourceIp": "2607:f8b0:4864:20::647",
						"count": 1,
						"evaluatedDisposition": "none",
						"evaluatedDkim": "pass",
						"evaluatedSpf": "fail",
						"policyOverrideReasons": {},
						"envelopeTo": null,
						"envelopeFrom": "",
						"headerFrom": "beetmash.com",
						"dkimResults": {
							"0": { "domain": "beetmash.com", "selector": "stalwart", "result": "fail", "humanResult": null }
						},
						"spfResults": {
							"0": { "domain": "bounce.beetmash.com", "scope": "unspecified", "result": "fail", "humanResult": null }
						},
						"extensions": {}
					}
				},
				"extensions": {},
				"generator": null,
				"policyNp": "reject",
				"policyDiscoveryMethod": "unspecified"
			},
			"from": "noreply-dmarc-support@google.com",
			"subject": "Report domain: beetmash.com Submitter: google.com Report-ID: 5581235828630750239",
			"to": { "dmarc@beetmash.com": true },
			"receivedAt": "2026-12-17T10:30:44Z",
			"expiresAt": "2027-01-16T10:30:44Z",
			"memberTenantId": null,
			"id": "jtycwxyyacqa"
		})
		.into_serde::<DmarcExternalReport>()
		.unwrap();
		let tls = value!({
			"report": {
				"organizationName": "Google Inc.",
				"contactInfo": "smtp-tls-reporting@google.com",
				"reportId": "2026-12-16T00:00:00Z_beetmash.com",
				"dateRangeStart": "2026-12-16T00:00:00Z",
				"dateRangeEnd": "2026-12-16T23:59:59Z",
				"policies": {
					"0": {
						"policyType": "sts",
						"policyStrings": { "version: STSv1": true, "mode: enforce": true },
						"policyDomain": "beetmash.com",
						"mxHosts": { "mail.beetmash.com": true },
						"totalSuccessfulSessions": 5,
						"totalFailedSessions": 0,
						"failureDetails": {}
					}
				}
			},
			"from": "noreply-smtp-tls-reporting@google.com",
			"to": { "tlsrpt@beetmash.com": true },
			"receivedAt": "2026-12-17T13:38:23Z",
			"expiresAt": "2027-01-16T13:38:23Z",
			"memberTenantId": null,
			"id": "jtyyf0xwaeaa"
		})
		.into_serde::<TlsExternalReport>()
		.unwrap();
		MailReports::summarize(&[dmarc], &[tls], since(), true).xpect_eq(
			"2026-12-17  dmarc  google.com  beetmash.com  2026-12-16  0 pass, 1 partial, 0 fail\n  2607:f8b0:4864:20::647 x1 from beetmash.com: dmarc pass (dkim pass, spf fail), none",
		);
	}
}
