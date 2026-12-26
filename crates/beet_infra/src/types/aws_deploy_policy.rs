//! The IAM policy a package's AWS deploy credential needs, LOWERED from the
//! provider types the stacks it deploys declare.

use crate::prelude::*;
use beet_core::prelude::*;

/// The deploy-side counterpart of [`IamPolicy`]: that lowers a stack's
/// [`AccessGrant`]s into what the RUNNING process may do, this lowers the
/// provider types a stack RENDERS into what the credential applying it may do.
/// One policy per stack name: every stage of it by name, and the services the
/// launch's own stage renders.
///
/// The input is the rendered [`terra::Config`] and nothing else, so the policy
/// follows the declarations: a block added to a stack widens it on the next
/// mint, and a type this lowering does not know FAILS naming it, the same
/// loud-on-unknown rule grant lowering has and for the same reason (a silently
/// dropped service is a deploy that works until the apply that touches it).
///
/// ## What it grants
///
/// - `sts:GetCallerIdentity`, which every launch calls to derive its state
///   bucket, and any global service the stacks use.
/// - the state bucket, read-only at the bucket level and read/write on the keys
///   named for this stack name alone (`<stack-name>--*`, ie `beetmania--*`,
///   which is every stage's state object and the lock beside each), so one
///   stack name's policy cannot touch another's state.
/// - `s3:*` on this stack name's own bucket namespace (`<stack-name>--*`, ie
///   `beetmania--*`), which is every bucket a stack of it composes, in any
///   stage.
/// - `iam:*` on this stack name's own roles, users, policies and instance
///   profiles (`<stack-name>--*`, ie `beetmania--*`), when a stack renders any;
///   a stack with no IAM resource gets no IAM statement at all.
/// - `ssm:*` under this stack name's own parameter prefix (`/<stack-name>/`, ie
///   `/beetmania/`), which is the stack's secret store, granted whether or not
///   the config renders a parameter: a verb that parks a secret writes through
///   the store, and tofu's own parameter calls for a rendered one (a
///   `<SecretBlock/>`) name the same prefix. Listing that store (a teardown's
///   sweep, `secrets/ls`, the provider's read of a parameter) is
///   `ssm:DescribeParameters`, the one parameter call that takes no resource,
///   so it is granted on `*` alongside. A parameter DATA source adds AWS's
///   public `/aws/service/` tree (an AMI id).
/// - `<service>:*` on `*` for every other service, conditioned on the regions
///   the stacks declare.
///
/// The last line is where this stops being least privilege: an action-level
/// policy per service would be a list nobody can verify without applying every
/// path of every stack, and a provider refresh reads far more than a deploy
/// writes. What the scoping does buy is that a leaked deploy key is one stack
/// name's blast radius in one region, with no IAM outside that stack name, no
/// access to another stack name's buckets or state, and nothing at the account
/// level.
///
/// Every name pattern is per STACK NAME and not per stage, so one mint covers every
/// stage of it. That is not a scoping the pair has to give up: a credential is
/// per entry, so the same key deploys `dev` and `prod`, and a policy
/// split by stage would draw a boundary the key does not have.
///
/// The SERVICES are one stage's, and that is the design rather than a
/// limitation to route around. A launch renders one stage, a stage may declare
/// more than another (a prod site has a certificate and a custom domain where
/// its dev stage has neither), and a policy should describe the stage that
/// actually deploys. So a credential is lowered at the launch's stage AND at
/// `prod` ([`DeployCredential::render_stages`]): an elevated deploy of any
/// stage carries what prod declares, and never narrows it to what dev does.
///
/// A mint that re-launched itself per stage and unioned the services was
/// considered and rejected: a self-relaunch is a new failure surface bought
/// for a problem that has happened once and was caught by the warning that
/// already exists. Revisit only if a third stage appears, or if a stage ever
/// declares something prod does not, which is the one case this cannot cover.
///
/// ## What it cannot know, and what that looks like
///
/// Two cases need a statement no lowering can derive. Neither happens in this
/// account today, so the seam is added when a case appears rather than invented
/// for a hypothetical; what is recorded here is the SYMPTOM, because an
/// `AccessDenied` is what a reader actually meets.
///
/// - **A bucket outside the stack name's namespace**, ie a `<StoreUriBlock>`
///   naming another stack name's store. The deploy fails with `AccessDenied` on
///   an `s3:` call against a bucket whose name does not start `<stack-name>--`
///   (ie `beetmania--`), and no re-mint helps, because the policy follows the
///   declarations and the declaration is in another stack name.
/// - **A resource the config no longer declares but the state still holds**, ie
///   a block removed before its resource was destroyed, or a destroy
///   interrupted partway. The policy is lowered from what the config declares,
///   so the key cannot read, let alone destroy, a resource of a service no
///   longer declared. The deploy gate refuses such a plan naming `--elevated`,
///   whose child runs as the administrator session
///   (`AwsDeployCredential::protects`).
#[derive(Debug, Clone)]
pub struct AwsDeployPolicy {
	/// The stack name everything is scoped to, ie `beet-site`.
	stack_name: SmolStr,
	/// The state bucket of the account the user lives in, ie
	/// `beet-state-<account id>`, which is not the launch's own while an
	/// elevated deploy moves the credential into a member account.
	state_bucket: SmolStr,
	/// The regions the stacks declare, which every regional service is
	/// conditioned on.
	regions: BTreeSet<SmolStr>,
	/// The IAM services the lowered types named.
	services: BTreeSet<&'static str>,
	/// Whether a stack reads a parameter as a DATA source, which is AWS's
	/// public `/aws/service/` tree (a compute block's AMI id) rather than the
	/// stack name's own prefix. A rendered parameter RESOURCE (a
	/// `<SecretBlock/>`) lives under the prefix and needs nothing beyond it.
	public_parameters: bool,
	/// The services whose service-linked role the lowered types need at the
	/// account ([`SERVICE_LINKED`](Self::SERVICE_LINKED)).
	service_linked: BTreeSet<&'static str>,
	/// The stages the lowered stacks declare, which the irreversible deny is
	/// scoped to alongside `prod`. Collected rather than assumed: a stack name
	/// whose only stage is `shared` gets its buckets protected too, where a
	/// hard-coded `prod` named nothing that exists.
	stages: BTreeSet<StageName>,
	/// Whether every principal the stack name's stacks render already carries
	/// its boundary. Until it does, the IAM statement is unconditioned, which
	/// is the one-time state a migration passes through.
	boundary: bool,
}

impl AwsDeployPolicy {
	/// Which IAM service a provider type's api calls belong to, by longest
	/// matching prefix, so a service's whole family rides one entry and an
	/// exception (`aws_cloudwatch_log_group` is `logs`, not `cloudwatch`)
	/// rides a longer one. Order is not load bearing.
	///
	/// A type beet renders through `add_untyped_resource` is covered by its
	/// family's prefix, which is why these are prefixes rather than the
	/// closed list of the bindings.
	const SERVICES: &'static [(&'static str, &'static str)] = &[
		("aws_acm_", "acm"),
		("aws_api_gateway_", "apigateway"),
		("aws_apigatewayv2_", "apigateway"),
		("aws_appautoscaling_", "application-autoscaling"),
		("aws_availability_zones", "ec2"),
		("aws_caller_identity", "sts"),
		("aws_cloudwatch_log_", "logs"),
		("aws_cloudwatch_", "cloudwatch"),
		("aws_db_", "rds"),
		("aws_dynamodb_", "dynamodb"),
		("aws_ebs_", "ec2"),
		("aws_ecr_", "ecr"),
		("aws_ecs_", "ecs"),
		("aws_eip", "ec2"),
		("aws_iam_", "iam"),
		("aws_instance", "ec2"),
		("aws_internet_gateway", "ec2"),
		("aws_key_pair", "ec2"),
		("aws_lambda_", "lambda"),
		("aws_lb", "elasticloadbalancing"),
		("aws_lightsail_", "lightsail"),
		("aws_nat_gateway", "ec2"),
		("aws_network_interface", "ec2"),
		("aws_rds_", "rds"),
		("aws_region", "ec2"),
		("aws_route53_", "route53"),
		("aws_route_table", "ec2"),
		("aws_route", "ec2"),
		("aws_s3_", "s3"),
		("aws_scheduler_", "scheduler"),
		("aws_security_group", "ec2"),
		("aws_ses", "ses"),
		("aws_sns_", "sns"),
		("aws_sqs_", "sqs"),
		("aws_ssm_", "ssm"),
		("aws_subnet", "ec2"),
		("aws_volume_attachment", "ec2"),
		("aws_vpc", "ec2"),
	];

	/// The services whose statements are scoped by NAME rather than by the
	/// regional wildcard: each has its own statement below, and including it
	/// in the wildcard one would undo the scoping.
	const NAME_SCOPED: &'static [&'static str] = &["iam", "s3", "ssm"];

	/// Services whose endpoint is global, so `aws:RequestedRegion` is
	/// `us-east-1` however the stack is configured and the regional condition
	/// would deny every call.
	const GLOBAL: &'static [&'static str] = &["route53", "sts"];

	/// Provider prefixes no IAM policy grants, for one of two reasons: the
	/// provider answers to its own credential ([`CloudflareDeployToken`] lowers
	/// what Cloudflare's asks for), or it makes no remote call at all
	/// (terraform's own builtins, the local providers). Absence here is not a
	/// silent pass: a prefix this does not name and
	/// [`SERVICES`](Self::SERVICES) does not place FAILS the mint.
	const NO_GRANT: &'static [&'static str] = &[
		"cloudflare_",
		"local_",
		"null_",
		"random_",
		"terraform_",
		"time_",
		"tls_",
	];

	/// The provider types whose first create makes AWS create a service-linked
	/// role in the account, by prefix, and the service that role is for.
	///
	/// This policy never lets the deploy credential create one: a
	/// service-linked role can carry no boundary
	/// ([`boundary_statements`](Self::boundary_statements)), so it is outside
	/// names under the stack name and `iam:CreateServiceLinkedRole` is never
	/// granted. An account that has never held such a resource lacks the role,
	/// and the apply fails mid-way (`AccessDeniedException: Caller does not
	/// have permissions to create a Service Linked Role`, seen live on an API
	/// Gateway custom domain in a new member account). So the elevated
	/// converge creates each one the declarations need as an administrator
	/// ([`AwsDeployCredential`]), and the key's grants record it, which makes
	/// a plain deploy into an account without it refuse before it writes.
	const SERVICE_LINKED: &'static [(&'static str, &'static str)] = &[
		(
			"aws_api_gateway_domain_name",
			"ops.apigateway.amazonaws.com",
		),
		(
			"aws_apigatewayv2_domain_name",
			"ops.apigateway.amazonaws.com",
		),
		("aws_db_instance", "rds.amazonaws.com"),
		("aws_ecs_cluster", "ecs.amazonaws.com"),
		("aws_lb", "elasticloadbalancing.amazonaws.com"),
		("aws_rds_cluster", "rds.amazonaws.com"),
	];

	/// A policy for `stack_name`, whose stacks keep their state in
	/// `state_bucket`.
	pub fn new(
		stack_name: impl Into<SmolStr>,
		state_bucket: impl Into<SmolStr>,
	) -> Self {
		Self {
			stack_name: stack_name.into(),
			state_bucket: state_bucket.into(),
			regions: BTreeSet::new(),
			services: BTreeSet::new(),
			public_parameters: false,
			service_linked: BTreeSet::new(),
			stages: BTreeSet::new(),
			boundary: false,
		}
	}

	/// Condition every IAM write on the stack name's [`RuntimeBoundary`], which
	/// is only safe once every principal already carries it: the
	/// `StringNotLike` deny on `iam:PermissionsBoundary` is TRUE for a
	/// principal that has none, so an apply that would attach the first one is
	/// denied. The mint decides by asking the account, so the order is enforced
	/// rather than remembered.
	pub fn with_boundary(mut self) -> Self {
		self.boundary = true;
		self
	}

	/// The arn pattern every one of this stack name's boundaries matches, one
	/// per stage ([`RuntimeBoundary::policy_name`]). A `StringLike` pattern
	/// rather than one arn, because a policy covers every stage of its stack
	/// name while a boundary's CONTENT is one stage's.
	fn boundary_pattern(&self) -> String {
		format!(
			"arn:aws:iam::*:policy/{}--*--{}",
			self.stack_name,
			RuntimeBoundary::SUFFIX
		)
	}

	/// The stack name everything is scoped to, ie `beet-site`.
	pub fn stack_name(&self) -> &SmolStr { &self.stack_name }

	/// Whether the IAM statement carries the boundary conditions
	/// ([`Self::with_boundary`]).
	pub fn bounded(&self) -> bool { self.boundary }

	/// The services whose service-linked role the lowered stacks need at the
	/// account, ie `ops.apigateway.amazonaws.com`, which the deploy credential
	/// may never create, so the elevated converge does.
	pub fn service_linked_roles(&self) -> &BTreeSet<&'static str> {
		&self.service_linked
	}

	/// The managed policy this lowering writes, ie `beet-site--deploy`.
	/// Deliberately outside the `<stack-name>--<stage>--<label>` (ie
	/// `beetmania--prod--events`) convention every resource name follows, so no
	/// stack's own IAM statement can reach the policy that grants it.
	pub fn policy_name(&self) -> String {
		format!("{}--deploy", self.stack_name)
	}

	/// Lower one of the stack name's stacks: the services its declared types
	/// name and the region its regional statement is conditioned on. Fails
	/// naming any type this lowering cannot place, and naming a stack whose
	/// name is not this policy's.
	pub fn lower(
		mut self,
		stack: &ResolvedStack,
		config: &terra::Config,
	) -> Result<Self> {
		if stack.name().as_str() != self.stack_name {
			bevybail!(
				"stack `{}--{}` is not a `{}` stack: one policy covers one \
				stack name's stages",
				stack.name(),
				stack.stage(),
				self.stack_name
			);
		}
		for declared in config.declared_types() {
			if let Some(service) = Self::service(declared)? {
				self.services.insert(service);
			}
			self.service_linked.extend(
				Self::SERVICE_LINKED
					.iter()
					.filter(|(prefix, _)| declared.starts_with(prefix))
					.map(|(_, service)| *service),
			);
		}
		self.public_parameters |=
			config.declares_data_source("aws_ssm_parameter");
		self.regions.insert(stack.aws_region()?.clone());
		self.stages.insert(stack.stage().clone());
		self.xok()
	}

	/// The IAM service `declared` belongs to, `None` for a provider no IAM
	/// policy grants ([`NO_GRANT`](Self::NO_GRANT)), an error for a type with
	/// no entry at all.
	pub(crate) fn service(declared: &str) -> Result<Option<&'static str>> {
		if Self::NO_GRANT
			.iter()
			.any(|prefix| declared.starts_with(prefix))
		{
			return None.xok();
		}
		Self::SERVICES
			.iter()
			.filter(|(prefix, _)| declared.starts_with(prefix))
			.max_by_key(|(prefix, _)| prefix.len())
			.map(|(_, service)| Some(*service))
			.ok_or_else(|| {
				bevyhow!(
					"no deploy permission is declared for `{declared}`: add \
					its service prefix to `AwsDeployPolicy::SERVICES`"
				)
			})
	}

	/// The policy document, ready for `iam create-policy`.
	pub fn to_json(&self) -> Value {
		let mut statements = vec![value!({
			"Sid": "Global",
			"Effect": "Allow",
			"Action": Value::new_list(self.global_actions()),
			"Resource": "*",
		})];
		if let Some(regional) = self.regional_actions() {
			statements.push(value!({
				"Sid": "Regional",
				"Effect": "Allow",
				"Action": Value::new_list(regional),
				"Resource": "*",
				// every regional service in one condition: a credential that
				// cannot call outside its stacks' regions cannot quietly run a
				// workload in one nobody looks at
				"Condition": {
					"StringEquals": {
						"aws:RequestedRegion": Value::new_list(&self.regions),
					}
				},
			}));
		}
		// the state bucket itself is shared by every stack name in the account,
		// so only its keys are scoped: the bucket-level reads are what
		// `ensure_exists` and the region discovery call on every verb
		statements.push(value!({
			"Sid": "StateBucket",
			"Effect": "Allow",
			"Action": [
				"s3:ListBucket",
				"s3:GetBucketLocation",
				"s3:GetBucketVersioning",
			],
			"Resource": format!("arn:aws:s3:::{}", self.state_bucket),
		}));
		statements.push(value!({
			"Sid": "State",
			"Effect": "Allow",
			"Action": ["s3:GetObject", "s3:PutObject", "s3:DeleteObject"],
			// every key named for this stack name: each stage's state object
			// (`<stack-name>--<stage>--tofu-tfstate`, ie
			// `beetmania--prod--tofu-tfstate`) and the `.tflock` beside it
			"Resource": format!(
				"arn:aws:s3:::{}/{}--*",
				self.state_bucket, self.stack_name
			),
		}));
		if self.services.contains("s3") {
			statements.push(value!({
				"Sid": "Buckets",
				"Effect": "Allow",
				"Action": "s3:*",
				"Resource": [
					format!("arn:aws:s3:::{}--*", self.stack_name),
					format!("arn:aws:s3:::{}--*/*", self.stack_name),
				],
			}));
		}
		if self.services.contains("iam") {
			statements.push(value!({
				"Sid": "Iam",
				"Effect": "Allow",
				"Action": "iam:*",
				"Resource": Value::new_list(self.iam_resources()),
			}));
			statements.push(value!({
				"Sid": "IamManagedRead",
				"Effect": "Allow",
				// an attachment of an aws-managed policy reads it first
				"Action": [
					"iam:GetPolicy",
					"iam:GetPolicyVersion",
					"iam:ListPolicyVersions",
				],
				"Resource": "arn:aws:iam::aws:policy/*",
			}));
			statements.extend(self.boundary_statements());
		}
		statements.push(self.irreversible_statement());
		statements.extend(self.data_volume_statement());
		// the stack name's own parameter prefix, unconditionally: a stack's
		// secret store defaults to exactly this prefix whether or not the
		// config RENDERS a parameter, and the verbs that park a secret
		// (`<EnsureSecret/>`, the bucket credential an elevated deploy parks)
		// write there through the store rather than through a rendered
		// resource. Gating this on a rendered `aws_ssm_*` denied those writes
		// for a stack that renders none, with an `AccessDenied` on
		// `ssm:PutParameter` that no re-mint could fix, since the lowering
		// follows the declarations.
		statements.push(value!({
			"Sid": "Ssm",
			"Effect": "Allow",
			"Action": "ssm:*",
			"Resource": format!("arn:aws:ssm:*:*:parameter/{}/*", self.stack_name),
		}));
		// listing that store, just as unconditionally: every teardown sweeps
		// it through `describe-parameters`, which supports no resource-level
		// permission, so `*` is the only form it takes. It
		// answers names and descriptions, never a value. Gating it on a
		// rendered parameter left every stack rendering none unable to sweep
		// its own store on destroy.
		statements.push(value!({
			"Sid": "SsmDescribe",
			"Effect": "Allow",
			"Action": "ssm:DescribeParameters",
			"Resource": "*",
		}));
		if self.public_parameters {
			// AWS's own public parameter tree, which a compute block reads its
			// AMI id out of: public, outside every stack name's prefix, and the
			// provider's read rather than a verb's, so gated on a parameter
			// data source. Every call tofu's provider makes for a parameter
			// RESOURCE (`PutParameter`, `GetParameter`, `ListTagsForResource`,
			// `AddTagsToResource`, `RemoveTagsFromResource`, `DeleteParameter`)
			// names the stack name's prefix, and `DescribeParameters` is
			// granted above.
			statements.push(value!({
				"Sid": "SsmPublic",
				"Effect": "Allow",
				"Action": ["ssm:GetParameter", "ssm:GetParameters"],
				"Resource": "arn:aws:ssm:*:*:parameter/aws/service/*",
			}));
		}
		value!({ "Version": "2012-10-17", "Statement": statements })
	}

	/// The unconditioned statement's actions: the identity call every launch
	/// makes, plus every global service the stacks use.
	fn global_actions(&self) -> Vec<String> {
		["sts:GetCallerIdentity".to_string()]
			.into_iter()
			.chain(
				self.services
					.iter()
					.filter(|service| {
						**service != "sts" && Self::GLOBAL.contains(service)
					})
					.map(|service| format!("{service}:*")),
			)
			.collect()
	}

	/// The region-conditioned statement's actions, `None` when every service
	/// the stacks use has a statement of its own.
	fn regional_actions(&self) -> Option<Vec<String>> {
		let actions = self
			.services
			.iter()
			.filter(|service| {
				!Self::NAME_SCOPED.contains(service)
					&& !Self::GLOBAL.contains(service)
			})
			.map(|service| format!("{service}:*"))
			.collect::<Vec<_>>();
		(!actions.is_empty()).then_some(actions)
	}

	/// The statements that stop `iam:*` on names under this stack name from
	/// being a route to an administrator, absent until the stack name's
	/// principals are all capped.
	///
	/// Without them the `Iam` statement above is an escalation in three calls:
	/// create `role/<stack-name>--prod--anything`, attach the AWS-managed
	/// `AdministratorAccess` to it (the resource `iam:AttachRolePolicy` checks
	/// is the role, which is in scope) and pass it to a compute the same
	/// policy may create.
	///
	/// - **create and edit only under the boundary.** `iam:PermissionsBoundary`
	///   names the boundary a `Create*` request SETS and the one an edited
	///   principal already CARRIES, so one condition both forces a new
	///   principal to be capped and refuses to touch an uncapped one.
	/// - **never uncap.** `Delete*PermissionsBoundary` is denied outright.
	/// - **never rewrite the cap.** The boundary and this policy are both
	///   `<stack-name>--*` (ie `beetmania--*`), which the `Iam` statement
	///   reaches, so the credential could otherwise publish a new version of
	///   the document that grants it.
	/// - **no service-linked roles.** They can never carry a boundary at all
	///   (`PutRolePermissionsBoundary` answers `UnmodifiableEntity`), so the
	///   only cap available is not creating them: the elevated converge
	///   creates the ones the declarations need
	///   ([`SERVICE_LINKED`](Self::SERVICE_LINKED)).
	///
	/// `iam:PassRole` takes no boundary condition, and is bounded instead by
	/// the `Iam` statement's own `role/<stack-name>--*` (ie
	/// `role/beetmania--*`) resource: with every role in that namespace capped,
	/// there is no uncapped role to pass.
	///
	/// **Every boundary deny is scoped to this stack name's own principals**,
	/// which is not tidiness: one deploy user carries one policy PER NAME, an
	/// explicit deny is a union across all of them, and a deny on `*` would
	/// therefore make each stack name's policy refuse every other stack name's
	/// deploys, since their boundaries differ. `NeverUncap` is the deliberate
	/// exception, being a deny nothing should ever be exempt from.
	fn boundary_statements(&self) -> Vec<Value> {
		if !self.boundary {
			return Vec::new();
		}
		let boundary = self.boundary_pattern();
		vec![
			value!({
				"Sid": "IamOnlyUnderTheBoundary",
				"Effect": "Deny",
				"Action": [
					"iam:CreateRole",
					"iam:CreateUser",
					"iam:PutRolePermissionsBoundary",
					"iam:PutUserPermissionsBoundary",
					"iam:PutRolePolicy",
					"iam:PutUserPolicy",
					"iam:AttachRolePolicy",
					"iam:AttachUserPolicy",
					"iam:DeleteRolePolicy",
					"iam:DeleteUserPolicy",
					"iam:DetachRolePolicy",
					"iam:DetachUserPolicy",
				],
				// this stack name's principals only: see the note above about
				// one user carrying one policy per stack name
				"Resource": Value::new_list(self.principal_resources()),
				// `StringNotLike`, since one policy covers every stage and
				// each stage has a boundary of its own.
				//
				// Every action here is one AWS populates `iam:PermissionsBoundary`
				// for, and that is load bearing rather than incidental: a
				// `StringNotLike` on an ABSENT key is true, so a condition on an
				// action the key is not defined for denies it outright. That is
				// why `iam:UpdateAssumeRolePolicy` is deliberately not in the
				// list -- it changes who may assume a role rather than what the
				// role may do, so AWS has no boundary to report for it, and the
				// deny would have fired on every trust-policy change as a bare
				// `AccessDenied`. It also buys nothing: the boundary is already
				// attached by then and `NeverUncap` below refuses its removal.
				"Condition": {
					"StringNotLike": { "iam:PermissionsBoundary": &boundary }
				},
			}),
			value!({
				"Sid": "NeverUncap",
				"Effect": "Deny",
				"Action": [
					"iam:DeleteRolePermissionsBoundary",
					"iam:DeleteUserPermissionsBoundary",
				],
				"Resource": Value::new_list(self.principal_resources()),
			}),
			value!({
				"Sid": "NeverMintOrRewriteACap",
				"Effect": "Deny",
				// `CreatePolicy` belongs here because the condition above
				// admits any boundary of this stack name: without it the
				// credential mints `<stack-name>--evil--runtime-boundary`
				// granting `*`, wears it, and the cap is decorative. The mint
				// runs as an administrator, so nothing legitimate loses
				// anything.
				"Action": [
					"iam:CreatePolicy",
					"iam:CreatePolicyVersion",
					"iam:DeletePolicy",
					"iam:DeletePolicyVersion",
					"iam:SetDefaultPolicyVersion",
				],
				"Resource": [
					&boundary,
					&format!(
						"arn:aws:iam::*:policy/{}",
						self.policy_name()
					),
				],
			}),
		]
	}

	/// The speed bump on the genuinely unrecoverable, `None` when the stack
	/// name's stacks render nothing that can be one.
	///
	/// Everything else this policy grants is recoverable by design: a bucket is
	/// versioned, a table has deletion protection, a noncurrent version has a
	/// window. What would make any of that final is here: deleting the bucket,
	/// deleting an object VERSION (which no deploy does; a prune or a sync
	/// writes delete markers), suspending versioning, or rewriting the
	/// lifecycle (a one-day noncurrent expiry is a deletion AWS performs). **A
	/// plain deploy never does any of them**: a bucket's versioning and
	/// lifecycle change only when their declaration does, and the deploy gate
	/// refuses that plan before it runs ([`AwsDeployCredential`]), so the
	/// change is an elevated deploy, made as an administrator this deny does
	/// not name. That also stops a `force_destroy` teardown of a prod bucket at
	/// its first version delete, with nothing deleted, where the `DeleteBucket`
	/// deny alone was reached only after the provider had emptied it.
	///
	/// It holds the account's Recycle Bin rules ([`AwsAccount`]) too, whatever
	/// the stack name renders: a deleted snapshot or data volume is restorable
	/// while its rule holds, the rules are locked, and starting an unlock's
	/// delay is the one way to weaken one, so `rbin:UnlockRule`, `UpdateRule`
	/// and `DeleteRule` are denied on every rule.
	///
	/// `BoolIfExists`, never `Bool`: `aws:MultiFactorAuthPresent` is ABSENT
	/// from a long-lived access key's requests rather than false, and a `Bool`
	/// deny would therefore not fire for exactly the credential it is aimed at.
	/// So this denies the deploy credential outright, and an operator who
	/// assumes a role with a code is the only principal that gets through.
	///
	/// Scoped to the stages this launch RENDERED, plus `prod` unconditionally
	/// and minus the [default stage](StageName::DEV), one
	/// resource per stage. The rendered stages are what protects a stack name
	/// whose only stage is `shared`: the assets buckets are a source of record
	/// and not a mirror, and a hard-coded `--prod--` pattern named nothing that
	/// exists for them, so their own deploy credential could delete them with
	/// no code. Prod stays named regardless so a converge under the wrong
	/// stage cannot quietly drop the deny from the stage that matters most.
	///
	/// **Tearing the default stage down stays free whatever stage the converge
	/// ran under**, because it is excluded here rather than merely absent from what
	/// a prod launch happens to render. It is the disposable stage: the
	/// infra-deploy skill stands a dev stack up and tears it down every cycle,
	/// so its teardown is routine rather than irreversible.
	///
	/// That exclusion is load-bearing, not tidiness. While the set was "rendered
	/// stages plus prod" alone, minting under `dev` (the bare mint, which is
	/// what creates a dev boundary in the first place) pulled `dev` into this
	/// deny and left `beet-site--dev--*` undeletable without a code.
	/// A dev teardown then failed on all three buckets (2026-10-02) and the only
	/// cure was a second mint under prod to undo the first. Pinned by
	/// `the_disposable_stage_is_never_irreversible`.
	///
	/// ## What is deliberately NOT here
	///
	/// Only actions a plain deploy never performs, because a deny is absolute
	/// and an action a converge needs would block every apply. Versioning and
	/// lifecycle were once left out on that ground (no condition key tells
	/// enabling from disabling, and every new bucket sets both); the deploy
	/// gate removed it, since a deploy that sets them now goes elevated first,
	/// so creating a bucket outside `dev` is an elevated deploy, once.
	///
	/// - **`iam:DeleteRole` and `iam:DeleteUser`**, because renaming a role or
	///   a user is destroy-then-create, and a rename is an ordinary change. An
	///   IAM principal is also not a source of record: it is re-mintable from
	///   the declarations, which is the whole of what makes it recoverable.
	fn irreversible_statement(&self) -> Value {
		let mut actions = Vec::<&str>::new();
		let mut resources = Vec::<String>::new();
		// PROD is in the set whatever this launch rendered. Scoping to the
		// rendered stages ALONE would mean a mint under the wrong stage dropped
		// prod from the deny, turning a wrong-stage mint from over-protecting
		// into silently under-protecting the one stage that matters. A deny
		// naming a stage a stack name does not have is inert.
		//
		// The DEFAULT stage is excluded outright, whatever a launch rendered: it
		// is the disposable one, stood up and torn down every release cycle, so
		// its teardown is routine rather than irreversible.
		let stages = self
			.stages
			.iter()
			.cloned()
			.chain([StageName::PROD])
			.filter(|stage| *stage != StageName::DEV)
			.collect::<BTreeSet<_>>();
		let mut per_stage = |template: &str| {
			resources.extend(stages.iter().map(|stage| {
				template
					.replace("{}", &format!("{}--{stage}--*", self.stack_name))
			}))
		};
		if self.services.contains("s3") {
			// the bucket, and the history that makes its contents recoverable:
			// a version deleted, versioning suspended, or a one-day noncurrent
			// expiry are each final, and a deploy changes none of them without
			// the gate sending it elevated first
			actions.extend([
				"s3:DeleteBucket",
				"s3:DeleteObjectVersion",
				"s3:PutBucketVersioning",
				"s3:PutLifecycleConfiguration",
			]);
			per_stage("arn:aws:s3:::{}");
			per_stage("arn:aws:s3:::{}/*");
		}
		if self.services.contains("dynamodb") {
			actions.push("dynamodb:DeleteTable");
			per_stage("arn:aws:dynamodb:*:*:table/{}");
		}
		if self.services.contains("rds") {
			actions.push("rds:DeleteDBInstance");
			per_stage("arn:aws:rds:*:*:db:{}");
		}
		// the account's Recycle Bin rules, whatever the stack name renders: a
		// deleted snapshot or data volume stays restorable only while its rule
		// holds, and the rules are locked, so the one way to weaken one is to
		// start its unlock delay, which a deploy credential never may
		actions.extend([
			"rbin:UnlockRule",
			"rbin:UpdateRule",
			"rbin:DeleteRule",
		]);
		resources.push("arn:aws:rbin:*:*:rule/*".into());
		value!({
			"Sid": "IrreversibleNeedsMfa",
			"Effect": "Deny",
			"Action": Value::new_list(actions),
			"Resource": Value::new_list(resources),
			"Condition": {
				"BoolIfExists": { "aws:MultiFactorAuthPresent": "false" }
			},
		})
	}

	/// The data volumes of this stack name outside the disposable stage, behind
	/// the same code as
	/// [`irreversible_statement`](Self::irreversible_statement), `None` when
	/// the stack name renders no `ec2`. A volume has no name an arn can
	/// pattern, so the deny keys on the `Project` and `Stage` tags every block
	/// gives its volume: a plain deploy never deletes one (a replaced
	/// instance's root volume goes with `DeleteOnTermination`, not this call),
	/// and the gate refuses a plan that would, before it runs.
	fn data_volume_statement(&self) -> Option<Value> {
		self.services.contains("ec2").then(|| {
			value!({
				"Sid": "DataVolumeNeedsMfa",
				"Effect": "Deny",
				"Action": ["ec2:DeleteVolume"],
				"Resource": "*",
				"Condition": {
					"BoolIfExists": { "aws:MultiFactorAuthPresent": "false" },
					"StringEquals": { "aws:ResourceTag/Project": &self.stack_name },
					"StringNotEquals": {
						"aws:ResourceTag/Stage": StageName::DEV.as_str()
					},
				},
			})
		})
	}

	/// The two arn patterns naming a PRINCIPAL of this stack name, which is
	/// what a boundary condition applies to; the policy and instance-profile
	/// patterns of [`iam_resources`](Self::iam_resources) carry no boundary.
	fn principal_resources(&self) -> Vec<String> {
		["role", "user"]
			.into_iter()
			.map(|kind| format!("arn:aws:iam::*:{kind}/{}--*", self.stack_name))
			.collect()
	}

	/// One IAM arn pattern per resource category, each under the stack name's
	/// own name, so the credential can create the roles its stacks declare and
	/// reach nothing else, its own user and policy included (both are named for
	/// the package and the policy, never `<stack-name>--` (ie `beetmania--`)).
	fn iam_resources(&self) -> Vec<String> {
		["role", "user", "policy", "instance-profile"]
			.into_iter()
			.map(|kind| format!("arn:aws:iam::*:{kind}/{}--*", self.stack_name))
			.collect()
	}
}

#[cfg(test)]
impl AwsDeployPolicy {
	/// The policy of `stack_name`'s prod stack holding one bucket and a
	/// resource of each type in `declared`, as a stack rendering them lowers
	/// it.
	pub(crate) fn test_lowered(stack_name: &str, declared: &[&str]) -> Self {
		let (scope, _dir) = RenderScope::test_render_stack(
			(
				Stack::new(StackName::parse(stack_name).unwrap())
					.with_stage(StageName::PROD),
				AwsRegion::new("us-west-2"),
			),
			|parent| {
				parent.spawn(
					S3BucketBlock::new("store").with_accept_data_loss(true),
				);
			},
		);
		let (stack, _deployment, mut config) = scope.finish().unwrap();
		for kind in declared {
			config
				.add_untyped_resource(kind, "test", &value!({}))
				.unwrap();
		}
		Self::new(stack_name, "beet-state-1234")
			.lower(&stack, &config)
			.unwrap()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A type's service is its longest matching prefix, an unknown one is a
	/// loud error, and a Cloudflare resource lowers to nothing.
	#[beet_core::test]
	fn places_every_type() {
		let service = |declared| AwsDeployPolicy::service(declared).unwrap();
		service("aws_s3_bucket_versioning").xpect_eq(Some("s3"));
		// the longer prefix wins: a log group is `logs`, an alarm `cloudwatch`
		service("aws_cloudwatch_log_group").xpect_eq(Some("logs"));
		service("aws_cloudwatch_metric_alarm").xpect_eq(Some("cloudwatch"));
		service("aws_route_table_association").xpect_eq(Some("ec2"));
		service("aws_route53_record").xpect_eq(Some("route53"));
		service("aws_sesv2_email_identity").xpect_eq(Some("ses"));
		service("aws_caller_identity").xpect_eq(Some("sts"));
		service("cloudflare_r2_bucket").xpect_eq(None);
		// terraform's own builtin: no remote call, so no grant
		service("terraform_data").xpect_eq(None);
		AwsDeployPolicy::service("aws_kinesis_stream")
			.unwrap_err()
			.to_string()
			.xpect_contains("aws_kinesis_stream");
	}

	/// The document of a bucket-only stack name: its own namespace, its own
	/// state key, no IAM statement and no regional wildcard.
	#[beet_core::test]
	fn lowers_a_bucket_stack() {
		let (scope, _dir) = RenderScope::test_render_stack(
			(
				Stack::new(stack_name!("my-egress"))
					.with_stage(StageName::PROD),
				AwsRegion::new("us-west-2"),
			),
			|parent| {
				parent.spawn(
					S3BucketBlock::new("store").with_accept_data_loss(true),
				);
			},
		);
		let (stack, _deployment, config) = scope.finish().unwrap();
		let policy = AwsDeployPolicy::new("my-egress", "beet-state-1234")
			.lower(&stack, &config)
			.unwrap();
		policy.policy_name().xpect_eq("my-egress--deploy");
		let document = policy.to_json().to_json_string();
		document
			.as_str()
			.xpect_contains("arn:aws:s3:::my-egress--*/*")
			// every stage of the stack name, so the mint does not depend on
			// `--stage`
			.xpect_contains("arn:aws:s3:::beet-state-1234/my-egress--*")
			.xpect_contains("sts:GetCallerIdentity")
			// a bucket needs no other service, so there is nothing to condition
			.xnot()
			.xpect_contains("Regional")
			.xnot()
			.xpect_contains("iam:");
	}

	/// The stack's secret store, its prefix and the listing a teardown sweeps
	/// it with, is granted whether or not the config renders a parameter,
	/// because the verbs that park a secret write through the store rather
	/// than through a rendered resource; the provider's public-tree read is
	/// not, and a rendered parameter resource does not ask for it either.
	#[beet_core::test]
	fn the_secret_store_is_granted_without_a_rendered_parameter() {
		let (scope, _dir) = RenderScope::test_render_stack(
			(
				Stack::new(stack_name!("my-egress"))
					.with_stage(StageName::PROD),
				AwsRegion::new("us-west-2"),
			),
			|parent| {
				parent.spawn(
					S3BucketBlock::new("store").with_accept_data_loss(true),
				);
			},
		);
		let (stack, _deployment, config) = scope.finish().unwrap();
		// no `aws_ssm_parameter` anywhere in this stack
		config
			.declared_types()
			.iter()
			.any(|declared| declared.starts_with("aws_ssm"))
			.xpect_false();
		AwsDeployPolicy::new("my-egress", "beet-state-1234")
			.lower(&stack, &config)
			.unwrap()
			.to_json()
			.to_json_string()
			.as_str()
			.xpect_contains("arn:aws:ssm:*:*:parameter/my-egress/*")
			// the store's listing, which `StackTeardown` sweeps it with
			.xpect_contains("ssm:DescribeParameters")
			// the provider's read is the gated half
			.xnot()
			.xpect_contains("parameter/aws/service/*");
	}

	/// An API Gateway custom domain needs its service's service-linked role at
	/// the account where a bucket needs none, and the document never grants
	/// creating one, which is the converge's to do as an administrator.
	#[beet_core::test]
	fn names_the_service_linked_roles_a_stack_needs() {
		AwsDeployPolicy::test_lowered("my-site", &[])
			.service_linked_roles()
			.is_empty()
			.xpect_true();
		let policy = AwsDeployPolicy::test_lowered("my-site", &[
			"aws_apigatewayv2_domain_name",
		]);
		policy
			.service_linked_roles()
			.iter()
			.copied()
			.collect::<Vec<_>>()
			.xpect_eq(vec!["ops.apigateway.amazonaws.com"]);
		policy
			.to_json()
			.to_json_string()
			.xnot()
			.xpect_contains("CreateServiceLinkedRole");
	}

	/// Two stages of one stack name share one policy and one state key pattern;
	/// a stack of another stack name is refused.
	#[beet_core::test]
	fn lowers_every_stage_of_one_app() {
		let render = |stage: &str| {
			let (scope, dir) = RenderScope::test_render_stack(
				(
					Stack::new(stack_name!("beet-site"))
						.with_stage(StageName::parse(stage).unwrap()),
					AwsRegion::new("us-west-2"),
				),
				|parent| {
					parent.spawn(S3BucketBlock::new("package"));
				},
			);
			(scope.finish().unwrap(), dir)
		};
		let ((prod, _, config), _prod_dir) = render("prod");
		let ((shared, _, shared_config), _shared_dir) = render("shared");
		let document = AwsDeployPolicy::new("beet-site", "beet-state-1234")
			.lower(&prod, &config)
			.unwrap()
			.lower(&shared, &shared_config)
			.unwrap()
			.to_json()
			.to_json_string();
		// one pattern covers both stages, so lowering the second adds nothing
		document
			.as_str()
			.xpect_contains("beet-state-1234/beet-site--*")
			.xnot()
			.xpect_contains("beet-site--prod--tofu-tfstate");
		AwsDeployPolicy::new("beet-site", "beet-state-1234")
			.lower(
				&Stack::new(stack_name!("other")).resolve(&default()),
				&config,
			)
			.unwrap_err()
			.to_string()
			.xpect_contains("one stack name's stages");
	}

	/// The escalation the boundary closes, and the shape that closes it: the
	/// broad `iam:*` Allow means only a DENY can restrict, so the condition is
	/// `StringNotLike` (a pattern, since one policy spans every stage), which
	/// is also true for a principal carrying no boundary at all and therefore
	/// refuses to edit an uncapped one.
	#[beet_core::test]
	fn boundary_conditions_deny_rather_than_allow() {
		let (scope, _dir) = RenderScope::test_render(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			parent.spawn(LambdaBlock::default());
		});
		let (stack, _deployment, config) = scope.finish().unwrap();
		let policy = AwsDeployPolicy::new(stack.name().clone(), "state")
			.lower(&stack, &config)
			.unwrap();
		// unconditioned until the account says every principal is capped
		policy
			.to_json()
			.to_json_string()
			.xpect_contains("iam:*")
			.xnot()
			.xpect_contains("PermissionsBoundary");
		let document = policy.with_boundary().to_json();
		let statement = |sid: &str| {
			document["Statement"]
				.as_list()
				.unwrap()
				.iter()
				.find(|statement| statement["Sid"] == Value::from(sid))
				.cloned()
				.unwrap()
		};
		let under = statement("IamOnlyUnderTheBoundary");
		under["Effect"].as_str().unwrap().xpect_eq("Deny");
		// a `StringNotLike` on an absent key is TRUE, so every action named
		// here must be one AWS populates `iam:PermissionsBoundary` for.
		// `UpdateAssumeRolePolicy` is not: it changes who may assume a role
		// rather than what it may do, so conditioning it would deny every
		// trust-policy change outright, and denying it buys nothing once the
		// boundary is attached.
		under["Action"]
			.to_json_string()
			.as_str()
			.xpect_contains("iam:CreateRole")
			.xnot()
			.xpect_contains("iam:UpdateAssumeRolePolicy");
		// `StringNotLike`, since one deploy policy covers every stage and each
		// stage carries a boundary of its own
		under["Condition"]["StringNotLike"]["iam:PermissionsBoundary"]
			.as_str()
			.unwrap()
			.xpect_eq(format!(
				"arn:aws:iam::*:policy/{}--*--runtime-boundary",
				stack.name()
			));
		// a capped principal cannot uncap itself, and the cap itself cannot
		// be rewritten by the policy it caps
		statement("NeverUncap")["Action"]
			.to_json_string()
			.xpect_contains("iam:DeleteRolePermissionsBoundary");
		// the condition admits ANY boundary of this stack name, so minting one
		// is what has to be denied or the cap is decorative
		let never_mint = statement("NeverMintOrRewriteACap");
		never_mint["Action"]
			.to_json_string()
			.xpect_contains("iam:CreatePolicy");
		never_mint["Resource"]
			.to_json_string()
			.xpect_contains("--*--runtime-boundary")
			.xpect_contains("--deploy");
	}

	/// One deploy user carries one policy PER NAME and an explicit deny is a
	/// union across all of them, so a boundary deny on `*` would make each
	/// stack name's policy refuse every other stack name's deploys. The package
	/// that found this has three stack names on one user.
	#[beet_core::test]
	fn one_stack_names_deny_does_not_reach_another() {
		let document = |stack_name: &str| {
			let (scope, _dir) = RenderScope::test_render_stack(
				(
					Stack::new(StackName::parse(stack_name).unwrap())
						.with_stage(StageName::PROD),
					AwsRegion::new("us-west-2"),
				),
				|parent| {
					parent.spawn(PackageStoreBlock::test_store());
					parent.spawn(LambdaBlock::default());
				},
			);
			let (stack, _deployment, config) = scope.finish().unwrap();
			AwsDeployPolicy::new(stack_name, "state")
				.lower(&stack, &config)
				.unwrap()
				.with_boundary()
				.to_json()
		};
		let deny = |stack_name: &str| {
			document(stack_name)["Statement"]
				.as_list()
				.unwrap()
				.iter()
				.find(|statement| {
					statement["Sid"].as_str().ok()
						== Some("IamOnlyUnderTheBoundary")
				})
				.unwrap()
				.clone()
		};
		// the two stack names a package really carries on one user, each scoped
		// to its own principals, so neither reaches the other's
		let site = deny("beet-site");
		let social = deny("beet-social");
		for (held, scoped, other) in [
			(&site, "beet-site", "beet-social"),
			(&social, "beet-social", "beet-site"),
		] {
			let resources = held["Resource"].to_json_string();
			resources
				.as_str()
				.xpect_contains(&format!("role/{scoped}--*"))
				.xpect_contains(&format!("user/{scoped}--*"))
				.xnot()
				.xpect_contains(other);
			// never `*`: a deny unions across every policy on the user, so a
			// deny on `*` makes each stack name's policy refuse the others'
			// deploys
			resources.contains("\"*\"").xpect_false();
		}
		// and the `--` separator is what keeps the stack name `beet` from
		// matching `beet-site--*`, which is what makes per-name scoping enough
		let beet = deny("beet")["Resource"].to_json_string();
		beet.as_str().xpect_contains("role/beet--*");
		beet.contains("beet-site").xpect_false();
	}

	/// Destroying production takes a human. `BoolIfExists` is the whole point:
	/// a long-lived key's requests carry no `aws:MultiFactorAuthPresent` at
	/// all, so a `Bool` deny would not fire for the credential it is aimed at.
	#[beet_core::test]
	fn irreversible_prod_actions_need_mfa() {
		let (scope, _dir) = RenderScope::test_render_stack(
			(
				Stack::new(stack_name!("my-egress"))
					.with_stage(StageName::PROD),
				AwsRegion::new("us-west-2"),
			),
			|parent| {
				parent.spawn(
					S3BucketBlock::new("store").with_accept_data_loss(true),
				);
			},
		);
		let (stack, _deployment, config) = scope.finish().unwrap();
		let document = AwsDeployPolicy::new("my-egress", "state")
			.lower(&stack, &config)
			.unwrap()
			.to_json();
		let deny = document["Statement"]
			.as_list()
			.unwrap()
			.iter()
			.find(|statement| {
				statement["Sid"].as_str().ok() == Some("IrreversibleNeedsMfa")
			})
			.unwrap()
			.clone();
		deny["Effect"].as_str().unwrap().xpect_eq("Deny");
		deny["Condition"]["BoolIfExists"]["aws:MultiFactorAuthPresent"]
			.as_str()
			.unwrap()
			.xpect_eq("false");
		// the bucket and the history that makes its contents recoverable, each
		// of which a plain deploy never changes: the gate sends a plan that
		// would elevated first. A rename is an ordinary change, so not a role.
		deny["Action"]
			.to_json_string()
			.xpect_contains("s3:DeleteBucket")
			.xpect_contains("s3:DeleteObjectVersion")
			.xpect_contains("s3:PutBucketVersioning")
			.xpect_contains("s3:PutLifecycleConfiguration")
			// the account's Recycle Bin rules, whose unlock clock no deploy
			// credential may start
			.xpect_contains("rbin:UnlockRule")
			.xpect_contains("rbin:UpdateRule")
			.xpect_contains("rbin:DeleteRule")
			.xnot()
			.xpect_contains("iam:DeleteRole");
		// the buckets and their objects, the rules, and a dev teardown stays
		// free, which the infra-deploy skill does often
		deny["Resource"]
			.to_json_string()
			.xpect_contains("arn:aws:s3:::my-egress--prod--*\"")
			.xpect_contains("arn:aws:s3:::my-egress--prod--*/*")
			.xpect_contains("arn:aws:rbin:*:*:rule/*")
			.xnot()
			.xpect_contains("my-egress--dev");
	}

	/// A stack name rendering `ec2` cannot delete one of its own data volumes
	/// outside the disposable stage without the code: the deny keys on the
	/// `Project` and `Stage` tags every block gives a volume, since a volume
	/// has no name an arn can pattern.
	#[beet_core::test]
	fn a_data_volume_needs_mfa() {
		let mut policy = AwsDeployPolicy::new("mail", "state");
		policy.services.insert("ec2".into());
		let document = policy.to_json();
		let deny = document["Statement"]
			.as_list()
			.unwrap()
			.iter()
			.find(|statement| {
				statement["Sid"].as_str().ok() == Some("DataVolumeNeedsMfa")
			})
			.unwrap()
			.clone();
		deny["Action"]
			.to_json_string()
			.xpect_contains("ec2:DeleteVolume");
		deny["Condition"]["StringEquals"]["aws:ResourceTag/Project"]
			.as_str()
			.unwrap()
			.xpect_eq("mail");
		deny["Condition"]["StringNotEquals"]["aws:ResourceTag/Stage"]
			.as_str()
			.unwrap()
			.xpect_eq(StageName::DEV.as_str());
		// and a stack name rendering no `ec2` carries no such statement
		AwsDeployPolicy::new("site", "state")
			.to_json()
			.to_json_string()
			.xnot()
			.xpect_contains("DataVolumeNeedsMfa");
	}

	/// The deny follows the stages the launch RENDERED, so a stack name whose
	/// only stage is `shared` has its buckets protected too. A hard-coded
	/// `prod` named nothing that existed for such a name, which left the assets
	/// buckets, a source of record and not a mirror, deletable by their own
	/// deploy credential with no code.
	#[beet_core::test]
	fn irreversible_follows_the_rendered_stages() {
		let render = |stage: &str| {
			let (scope, dir) = RenderScope::test_render_stack(
				(
					Stack::new(stack_name!("beet-site"))
						.with_stage(StageName::parse(stage).unwrap()),
					AwsRegion::new("us-west-2"),
				),
				|parent| {
					parent.spawn(
						S3BucketBlock::new("assets")
							.with_accept_data_loss(true),
					);
				},
			);
			(scope.finish().unwrap(), dir)
		};
		let resources = |stages: &[&str]| {
			let rendered =
				stages.iter().map(|stage| render(stage)).collect::<Vec<_>>();
			rendered
				.iter()
				.fold(
					AwsDeployPolicy::new("beet-site", "state"),
					|policy, ((stack, _deployment, config), _dir)| {
						policy.lower(stack, config).unwrap()
					},
				)
				.to_json()["Statement"]
				.as_list()
				.unwrap()
				.iter()
				.find(|statement| {
					statement["Sid"].as_str().ok()
						== Some("IrreversibleNeedsMfa")
				})
				.unwrap()["Resource"]
				.to_json_string()
		};
		// a shared-only stack name protects `shared`, where a hard-coded prod
		// protected a name no stack of it has; prod stays named regardless,
		// so a wrong-stage mint cannot drop it
		resources(&["shared"])
			.as_str()
			.xpect_contains("beet-site--shared--*")
			.xpect_contains("beet-site--prod--*");
		// and a stack name rendering both gets one resource each
		resources(&["prod", "shared"])
			.as_str()
			.xpect_contains("beet-site--prod--*")
			.xpect_contains("beet-site--shared--*");
	}

	/// The disposable stage is never in the deny, whatever stage the mint ran
	/// under, so tearing a dev stack down never needs a code.
	///
	/// It used to be in it whenever a launch rendered it, which made the mint's
	/// stage silently destructive: the bare mint is what creates a dev
	/// boundary, and the same run pulled `beet-site--dev--*` into this deny
	/// and left those buckets undeletable. A real dev teardown failed on all
	/// three (2026-10-02) and wanted a second mint under prod to undo the first.
	#[beet_core::test]
	fn the_disposable_stage_is_never_irreversible() {
		let (scope, _dir) = RenderScope::test_render_stack(
			(
				Stack::new(stack_name!("beet-site")).with_stage(StageName::DEV),
				AwsRegion::new("us-west-2"),
			),
			|parent| {
				parent.spawn(
					S3BucketBlock::new("assets").with_accept_data_loss(true),
				);
			},
		);
		let (stack, _deployment, config) = scope.finish().unwrap();
		let deny = AwsDeployPolicy::new("beet-site", "state")
			.lower(&stack, &config)
			.unwrap()
			.to_json()["Statement"]
			.as_list()
			.unwrap()
			.iter()
			.find(|statement| {
				statement["Sid"].as_str().ok() == Some("IrreversibleNeedsMfa")
			})
			.unwrap()["Resource"]
			.to_json_string();
		// a mint under `dev` still protects prod, and leaves dev deletable
		deny.as_str()
			.xpect_contains("beet-site--prod--*")
			.xnot()
			.xpect_contains("beet-site--dev");
	}
}
