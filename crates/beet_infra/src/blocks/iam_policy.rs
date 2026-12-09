//! The AWS IAM lowering: the [`AccessGrant`]s a stack declared in, an inline
//! policy document out, shared by every AWS compute block.

use crate::prelude::*;
use beet_core::prelude::*;

/// An inline IAM policy document under construction: the statements a compute
/// block's runtime identity carries, LOWERED from the [`AccessGrants`] the
/// stack's blocks declared plus the operational statements the compute seeds
/// for itself.
///
/// Provider-agnostic on the declaring side, provider-specific here: a block says
/// "this process reads that bucket" and every AWS compute renders the same IAM
/// statements from it, while a Cloudflare compute renders wrangler bindings from
/// the identical grant. A kind this lowering cannot render FAILS the deploy
/// naming it and the compute that could not lower it: a grant silently dropped
/// is a box that serves until the first request touching that resource, and a
/// FullAccess policy in its place is the same failure inverted, working until it
/// should not.
///
/// Statements render in call order, so a compute places its own relative to the
/// lowered ones. [`read_bucket`](Self::read_bucket) seeds a bucket the compute
/// reads on its own account INTO the lowered read statement, so it is called
/// before [`lower`](Self::lower).
///
/// Every ARN takes its region from the stack, the one place a region is
/// answered, so a grant never carries one of its own. The account segment is a
/// wildcard because the account id is not known at render time; the resource
/// names are already stage-scoped, and a policy cannot grant cross-account
/// access anyway (that needs a resource policy on the far side).
#[derive(Debug, Clone)]
pub struct IamPolicy {
	/// The compute named in the failure when a kind has no lowering, ie
	/// `lightsail instance`.
	compute: SmolStr,
	/// The region every ARN composes with, resolved by the stack.
	region: SmolStr,
	/// Buckets the identity may read, seeded by the compute and appended to by
	/// [`lower`](Self::lower).
	read_buckets: Vec<String>,
	/// Extra actions this compute's write statement carries beyond the shared
	/// set, ie `s3:AbortMultipartUpload` for a box whose blob store multiparts.
	/// Per-compute so one tenant's need never widens another's policy.
	write_actions: Vec<String>,
	/// The document's statements, in render order.
	statements: Vec<Value>,
}

impl IamPolicy {
	/// A policy for `compute`'s runtime identity, every ARN in `region`.
	pub fn new(
		region: impl Into<SmolStr>,
		compute: impl Into<SmolStr>,
	) -> Self {
		Self {
			compute: compute.into(),
			region: region.into(),
			read_buckets: Vec::new(),
			write_actions: Vec::new(),
			statements: Vec::new(),
		}
	}

	/// Append an extra action to the write statement, ie
	/// `s3:AbortMultipartUpload`. Call before [`lower`](Self::lower), which
	/// renders it.
	pub fn write_action(mut self, action: impl Into<String>) -> Self {
		self.write_actions.push(action.into());
		self
	}

	/// Seed a bucket this compute reads on its own account, ie the package bucket
	/// a box pulls its binary from at boot, whose declaration may grant
	/// nothing (a `StoreUriBlock`). Call before [`lower`](Self::lower), which
	/// renders the read statement, deduplicated against the declared grants.
	pub fn read_bucket(mut self, name: impl Into<String>) -> Self {
		self.read_buckets.push(name.into());
		self
	}

	/// Seed a statement of the compute's own, ie its log group.
	pub fn statement(mut self, statement: Value) -> Self {
		self.statements.push(statement);
		self
	}

	/// Grant read on exactly `secrets`, each a `SecureString` at its
	/// parameter store path under `stack` ([`ResolvedStack::secret_path`]),
	/// with the decryption that read needs
	/// ([`decrypt_secure_strings`](Self::decrypt_secure_strings)).
	/// Never the stack's prefix: a box reads the secrets its
	/// [`ReadsSecrets`] names and no other. Nothing when `secrets` is empty.
	pub fn read_secrets(
		self,
		stack: &ResolvedStack,
		secrets: &[SecretRef],
	) -> Self {
		if secrets.is_empty() {
			return self;
		}
		let resource = secrets
			.iter()
			.map(|secret| {
				format!(
					"arn:aws:ssm:{}:*:parameter{}",
					self.region,
					stack.secret_path(secret)
				)
			})
			.collect::<Vec<_>>();
		self.statement(value!({
			"Sid": "StackSecrets",
			"Effect": "Allow",
			"Action": ["ssm:GetParameter"],
			"Resource": Value::new_list(resource)
		}))
		.decrypt_secure_strings()
	}

	/// Allow `kms:Decrypt` through parameter store alone, for an identity
	/// that reads `SecureString` parameters.
	///
	/// The key is addressed by condition rather than by arn: the account's
	/// `aws/ssm` key id is not knowable at render time, and `kms:ViaService`
	/// bounds the grant to decryption SSM itself performs, which is the only
	/// way a beet runtime ever asks.
	///
	/// An unboundaried principal reads a `SecureString` with no `kms:` grant
	/// of its own, because that key policy allows `{"AWS": "*"}` under a
	/// `kms:ViaService` condition. Whether the same holds for a principal
	/// wearing a [`RuntimeBoundary`] is NOT settled: AWS exempts a
	/// resource-based policy from a boundary where it grants to the principal
	/// directly, and enforces the boundary where it delegates to the account
	/// root, and a `"*"` principal is arguably the first of those. The
	/// simulator calls this statement redundant, and also allows an
	/// account-root delegation under a boundary, which the documented rule
	/// forbids, so it does not settle it either.
	///
	/// It is stated anyway, because the bet is asymmetric. One action under
	/// one service condition costs nothing if redundant; if it were needed
	/// and absent, a running box would pass every check made when the
	/// boundary landed and fail at its next read. Declaring it also keeps the
	/// derivation honest, since the boundary is the union of what the stacks
	/// render and this is a thing the runtime genuinely does.
	pub fn decrypt_secure_strings(self) -> Self {
		let region = self.region.clone();
		self.statement(value!({
			"Sid": "SsmSecureStringDecrypt",
			"Effect": "Allow",
			"Action": ["kms:Decrypt"],
			"Resource": "*",
			"Condition": {
				"StringEquals": {
					"kms:ViaService": format!("ssm.{region}.amazonaws.com")
				}
			}
		}))
	}

	/// Lower every declared grant, grouped by kind and scoped to each grant's
	/// own [`AccessPermissions`]. Fails naming any kind this lowering does not
	/// know, which is what replaces the compile-time exhaustiveness a closed
	/// resource enum promised and never delivered (its readers all had
	/// catch-alls).
	pub fn lower(mut self, access: &AccessGrants) -> Result<Self> {
		let compute = self.compute.clone();
		let mut write_buckets = Vec::<String>::new();
		#[cfg(any(feature = "rds_postgres_block", feature = "cloudflare_dns"))]
		let mut parameters = Vec::<String>::new();
		#[cfg(feature = "bindings_aws_dynamo")]
		let mut read_tables = Vec::<String>::new();
		#[cfg(feature = "bindings_aws_dynamo")]
		let mut write_tables = Vec::<String>::new();
		#[cfg(feature = "mail")]
		let mut metric_namespaces = Vec::<String>::new();
		for grant in access.iter() {
			match grant.kind.as_str() {
				S3BucketBlock::ACCESS_KIND => match grant.permissions {
					AccessPermissions::Read => {
						self.read_buckets.push(grant.name.clone())
					}
					AccessPermissions::ReadWrite => {
						write_buckets.push(grant.name.clone())
					}
				},
				#[cfg(feature = "rds_postgres_block")]
				RdsPostgresBlock::ACCESS_KIND => parameters.push(grant.name.clone()),
				// an R2 bucket answers to a token, not to this identity: what
				// the process needs is to read the parked pair the token lives
				// in, which the block names as its grants.
				#[cfg(feature = "cloudflare_dns")]
				R2BucketBlock::ACCESS_KIND => parameters.push(grant.name.clone()),
				#[cfg(feature = "bindings_aws_dynamo")]
				DynamoTableBlock::ACCESS_KIND => match grant.permissions {
					AccessPermissions::Read => {
						read_tables.push(grant.name.clone())
					}
					AccessPermissions::ReadWrite => {
						write_tables.push(grant.name.clone())
					}
				},
				#[cfg(feature = "mail")]
				crate::prelude::ComailRelay::ACCESS_KIND => {
					metric_namespaces.push(grant.name.clone())
				}
				kind => bevybail!(
					"a `{kind}` resource was declared alongside this {compute}, \
					which has no IAM lowering for that kind. Add one to \
					`IamPolicy::lower`, or declare the resource in a stack this \
					compute does not deploy into."
				),
			}
		}

		// any declared parameter living OUTSIDE the stack's secret prefix (an
		// overridden secret name); usually redundant with a prefix statement
		// the compute seeds and harmlessly so. ONE statement for all of them:
		// a `Sid` must be unique within an identity policy.
		#[cfg(any(feature = "rds_postgres_block", feature = "cloudflare_dns"))]
		if !parameters.is_empty() {
			let region = &self.region;
			self.statements.push(value!({
				"Sid": "DeclaredParameters",
				"Effect": "Allow",
				"Action": ["ssm:GetParameter"],
				"Resource": Value::new_list(parameters
					.iter()
					.map(|name| format!(
						"arn:aws:ssm:{region}:*:parameter{name}"
					)))
			}));
		}

		// every read-only bucket: the deploy publishes them, the process serves
		// them. Absent entirely when nothing is read, rather than a wildcard.
		// A seeded bucket the stack also declares renders once.
		self.read_buckets.sort();
		self.read_buckets.dedup();
		if !self.read_buckets.is_empty() {
			let resource = Self::bucket_arns(&self.read_buckets);
			self.statements.push(value!({
				"Sid": "ReadStores",
				"Effect": "Allow",
				"Action": ["s3:GetObject", "s3:ListBucket"],
				"Resource": Value::new_list(resource)
			}));
		}
		if !write_buckets.is_empty() {
			let resource = Self::bucket_arns(&write_buckets);
			let actions = [
				"s3:GetObject",
				"s3:ListBucket",
				"s3:PutObject",
				"s3:DeleteObject",
			]
			.iter()
			.map(|action| action.to_string())
			.chain(self.write_actions.iter().cloned())
			.collect::<Vec<_>>();
			self.statements.push(value!({
				"Sid": "WriteStores",
				"Effect": "Allow",
				"Action": Value::new_list(actions),
				"Resource": Value::new_list(resource)
			}));
		}

		// one statement per permission, never one per table: a `Sid` must be
		// unique within an identity policy, so a stack declaring two read/write
		// tables would otherwise render two `DeclaredTables` statements and AWS
		// would reject the whole document as malformed.
		#[cfg(feature = "bindings_aws_dynamo")]
		if !read_tables.is_empty() {
			let resource = self.table_arns(&read_tables);
			self.statements.push(value!({
				"Sid": "ReadTables",
				"Effect": "Allow",
				"Action": Value::new_list(Self::READ_TABLE_ACTIONS.iter().copied()),
				"Resource": Value::new_list(resource)
			}));
		}
		// `cloudwatch:PutMetricData` takes no resource-level permission at all,
		// so the scope is the CONDITION: this identity may write these
		// namespaces and no other, which is the difference between "the job
		// reports its own numbers" and "the job may rewrite any metric in the
		// account". One statement for every namespace, since a `Sid` must be
		// unique within an identity policy.
		#[cfg(feature = "mail")]
		if !metric_namespaces.is_empty() {
			metric_namespaces.sort();
			metric_namespaces.dedup();
			self.statements.push(value!({
				"Sid": "PublishMetrics",
				"Effect": "Allow",
				"Action": ["cloudwatch:PutMetricData"],
				"Resource": "*",
				"Condition": {
					"StringEquals": { "cloudwatch:namespace": Value::new_list(metric_namespaces) }
				}
			}));
		}

		#[cfg(feature = "bindings_aws_dynamo")]
		if !write_tables.is_empty() {
			let resource = self.table_arns(&write_tables);
			self.statements.push(value!({
				"Sid": "DeclaredTables",
				"Effect": "Allow",
				"Action": Value::new_list(Self::READ_WRITE_TABLE_ACTIONS.iter().copied()),
				"Resource": Value::new_list(resource)
			}));
		}

		self.xok()
	}

	/// Whether this policy would grant nothing at all, ie a stack declaring no
	/// resources for a compute that seeds none of its own. An empty `Statement`
	/// list is not a valid IAM document, so the compute emits no policy resource
	/// rather than an empty one.
	pub fn is_empty(&self) -> bool { self.statements.is_empty() }

	/// The policy document, refusing a `Sid` stated twice: AWS rejects the
	/// whole document for one (`MalformedPolicyDocument`), and only at the
	/// apply, after everything not depending on the policy has changed.
	pub fn render(&self) -> Result<String> {
		let mut seen = HashSet::<&str>::default();
		for sid in self
			.statements
			.iter()
			.filter_map(|statement| statement["Sid"].as_str().ok())
		{
			if !seen.insert(sid) {
				bevybail!(
					"the {} policy states `{sid}` twice, which AWS rejects \
					as a malformed document",
					self.compute
				);
			}
		}
		value!({ "Version": "2012-10-17", "Statement": self.statements.clone() })
			.to_json_string()
			.xok()
	}

	/// The dynamodb actions a read-only table grant lowers to.
	const READ_TABLE_ACTIONS: &'static [&'static str] = &[
		"dynamodb:DescribeTable",
		"dynamodb:GetItem",
		"dynamodb:Query",
		"dynamodb:Scan",
		"dynamodb:BatchGetItem",
	];

	/// The dynamodb actions a read/write table grant lowers to.
	const READ_WRITE_TABLE_ACTIONS: &'static [&'static str] = &[
		"dynamodb:DescribeTable",
		"dynamodb:GetItem",
		"dynamodb:PutItem",
		"dynamodb:UpdateItem",
		"dynamodb:DeleteItem",
		"dynamodb:Query",
		"dynamodb:Scan",
		"dynamodb:BatchGetItem",
		"dynamodb:BatchWriteItem",
		"dynamodb:ConditionCheckItem",
	];

	/// The bucket-level and object-level arn for each of `buckets`: an s3 action
	/// set spans both, and a statement naming only one of them silently fails
	/// half the calls.
	fn bucket_arns(buckets: &[String]) -> Vec<String> {
		buckets
			.iter()
			.flat_map(|bucket| {
				[
					format!("arn:aws:s3:::{bucket}"),
					format!("arn:aws:s3:::{bucket}/*"),
				]
			})
			.collect()
	}

	/// The arn of each of `tables`, in this policy's region. A table is one arn,
	/// unlike a bucket, since the dynamodb actions all address the table itself.
	#[cfg(feature = "bindings_aws_dynamo")]
	///
	/// Each table's global secondary indexes beside it, which a `Query` of an
	/// index slot is authorized against.
	fn table_arns(&self, tables: &[String]) -> Vec<String> {
		let region = &self.region;
		tables
			.iter()
			.flat_map(|table| {
				[
					format!("arn:aws:dynamodb:{region}:*:table/{table}"),
					format!(
						"arn:aws:dynamodb:{region}:*:table/{table}/index/*"
					),
				]
			})
			.collect()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Statements render in CALL order, so a compute decides where its own sit
	/// relative to the lowered ones, and a seeded bucket joins the lowered read
	/// statement rather than opening a second one.
	#[beet_core::test]
	fn renders_in_call_order() {
		let policy = IamPolicy::new("us-west-2", "test compute")
			.read_bucket("seeded-bucket")
			.lower(&AccessGrants::new(vec![AccessGrant::read(
				S3BucketBlock::ACCESS_KIND,
				"declared-bucket",
			)]))
			.unwrap()
			.statement(value!({ "Sid": "OwnThing" }))
			.render()
			.unwrap();
		Value::parse_json(&policy).unwrap()["Statement"]
			.as_list()
			.unwrap()
			.len()
			.xpect_eq(2);
		policy
			.as_str()
			.xpect_contains("seeded-bucket")
			.xpect_contains("declared-bucket");
		policy
			.find("OwnThing")
			.unwrap()
			.xpect_greater_than(policy.find("ReadStores").unwrap());
	}

	/// A stack declaring nothing a compute seeds nothing for grants nothing:
	/// an empty document is not valid IAM, so the compute skips the resource.
	#[beet_core::test]
	fn nothing_declared_grants_nothing() {
		IamPolicy::new("us-west-2", "test compute")
			.lower(&default())
			.unwrap()
			.is_empty()
			.xpect_true();
	}

	/// A `Sid` stated twice refuses at render rather than at the apply,
	/// where AWS rejects it only after the rest of the stack has changed.
	#[beet_core::test]
	fn refuses_a_sid_stated_twice() {
		let stack = Stack::new(stack_name!("beetmash"))
			.with_stage(StageName::PROD)
			.resolve(&RuntimeConfig::default())
			.with_aws_region("us-west-2");
		IamPolicy::new("us-west-2", "test compute")
			.read_secrets(&stack, &[SecretRef::new("one")])
			.decrypt_secure_strings()
			.render()
			.unwrap_err()
			.to_string()
			.xpect_contains("states `SsmSecureStringDecrypt` twice");
	}

	/// A `Sid` must be unique within an identity policy, so every grant of one
	/// permission collapses into ONE statement. Rendering a statement per table
	/// produced two `DeclaredTables` and AWS rejected the whole document
	/// (`UNIQUE_SIDS_REQUIRED`), which the site hit the moment it declared a
	/// second read/write table.
	#[cfg(feature = "bindings_aws_dynamo")]
	#[beet_core::test]
	fn one_statement_per_permission_keeps_sids_unique() {
		let policy = IamPolicy::new("us-west-2", "test compute")
			.lower(&AccessGrants::new(vec![
				AccessGrant::read_write(
					DynamoTableBlock::ACCESS_KIND,
					"events",
				),
				AccessGrant::read_write(
					DynamoTableBlock::ACCESS_KIND,
					"aggregates",
				),
				AccessGrant::read(DynamoTableBlock::ACCESS_KIND, "reference"),
				AccessGrant::read(S3BucketBlock::ACCESS_KIND, "content"),
				AccessGrant::read_write(S3BucketBlock::ACCESS_KIND, "ops"),
			]))
			.unwrap()
			.render()
			.unwrap();
		let statements = Value::parse_json(&policy).unwrap()["Statement"]
			.as_list()
			.unwrap()
			.clone();
		let sids = statements
			.iter()
			.map(|statement| statement["Sid"].as_str().unwrap().to_string())
			.collect::<Vec<_>>();
		// four permissions declared, four statements, four distinct sids
		sids.len().xpect_eq(4);
		sids.iter().collect::<HashSet<_>>().len().xpect_eq(4);
		// ..and both read/write tables ride the one statement
		policy
			.as_str()
			.xpect_contains("table/events")
			.xpect_contains("table/aggregates")
			.xpect_contains("table/reference");
	}

	/// A kind with no lowering fails the deploy naming both it and the compute
	/// that could not lower it.
	#[beet_core::test]
	fn unknown_kind_names_the_compute() {
		IamPolicy::new("us-west-2", "test compute")
			.lower(&AccessGrants::new(vec![AccessGrant::read(
				"gcs_bucket",
				"some-bucket",
			)]))
			.unwrap_err()
			.to_string()
			.xpect_contains("`gcs_bucket`")
			.xpect_contains("no IAM lowering")
			.xpect_contains("test compute");
	}
}
