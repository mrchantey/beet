use crate::bindings::*;
use crate::prelude::*;
use crate::terra::ResourceDef;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Opinionated terraform configuration for a standard web runtime:
/// - Serverless lambda function with API Gateway v2, running the release its
///   stack's package store serves ([`ServedRelease`]): its code a zip of the
///   release's runtime ([`code_path`](Self::code_path)), its environment the
///   release's package uri and the cid it must hash to
/// - Custom domains with a DNS-validated ACM certificate, when [`dns`] is set
///   or [`DnsRecord`] children are declared
///
/// Authored directly, ie `<LambdaBlock exec_route="serve"/>` serving http
/// or `<LambdaBlock label="rollup" http=false exec_route="jobs"/>`, an
/// invoke-only job. It boots http unless its bootstrap names its servers.
///
/// [`dns`]: Self::dns
#[derive(
	Debug, Clone, Get, SetWith, Serialize, Deserialize, Component, Reflect,
)]
#[reflect(Component, Default)]
#[component(immutable, on_insert = ErasedBlock::on_insert::<Self>,
	on_remove = ErasedBlock::on_remove
)]
pub struct LambdaBlock {
	/// Label used as a prefix for all terraform resources,
	/// variables, and outputs, and the name its code is prepared under.
	/// Defaults to `main-lambda`
	label: SmolStr,
	/// Tofu variables to be inserted as environment variables
	/// in the lambda function.
	#[serde(default)]
	env_vars: Vec<Variable>,
	/// The public hostnames this function serves, each an api gateway custom
	/// domain with a public record pointing at it (first is the certificate's
	/// primary domain, rest are SANs). Empty leaves only the gateway's default
	/// `execute-api` endpoint, which routes by `Host` header and so answers no
	/// other name.
	#[serde(default)]
	#[set_with(skip)]
	dns: Vec<DnsProvider>,
	/// Publish an http front end: a function url plus an api gateway routing
	/// every request to this function, and the [`dns`](Self::dns) domains in
	/// front of them. On by default, since a lambda usually IS the web runtime.
	///
	/// `false` for a function only its declared invoker calls, ie the target of a
	/// [`ScheduledJobBlock`]. The gateway authorizes nothing (`authorization_type`
	/// is `NONE`), so a nightly job that scans a table and rewrites every row
	/// would otherwise be a public endpoint anyone could hold open.
	http: bool,
	/// Seconds one invocation may run before the runtime kills it, the AWS
	/// default of 180 unless declared (the service maximum is 900).
	///
	/// A served function answers a request and wants the short one; a job sweeps
	/// a store and wants the long one. A sweep killed mid-run is not a
	/// correctness problem for a pipeline whose stages are ordered and
	/// idempotent, but it is a run that never finishes.
	timeout_secs: i64,
	/// The runtime the function runs, the entry's `linux-x64` one when
	/// absent.
	#[serde(default)]
	#[set_with(unwrap_option, into)]
	runtime: Option<RuntimeName>,
	/// The route the function's entry dispatches, the positional arg its
	/// zip's `bootstrap` script execs the runtime with, ie `serve`: an entry
	/// that is its own CLI names which of its verbs the function is.
	#[serde(default)]
	#[set_with(unwrap_option, into)]
	exec_route: Option<SmolStr>,
	/// What the runtime is launched with beyond the release it runs, ie the
	/// servers it boots: its argv half on the zip's `bootstrap` script, where
	/// a request rank knob (`--server`) reaches the route it starts, the rest
	/// in the function's environment.
	#[serde(default)]
	bootstrap: BootstrapConfig,
}

impl Default for LambdaBlock {
	fn default() -> Self {
		Self {
			label: "main-lambda".into(),
			dns: Vec::new(),
			http: true,
			timeout_secs: 180,
			env_vars: Vec::new(),
			runtime: None,
			exec_route: None,
			bootstrap: default(),
		}
	}
}

impl LambdaBlock {
	/// The label suffix a lambda's function resource takes.
	pub const FUNCTION: &'static str = "function";

	/// Build a prefixed label for terraform resources, variables, and outputs.
	pub fn build_label(&self, suffix: &str) -> String {
		format!("{}--{}", self.label, suffix)
	}

	/// The terraform ident of this lambda's function, ie what the block emits
	/// under and what an invoker's interpolation resolves against.
	pub fn ident(&self, stack: &ResolvedStack) -> terra::Ident {
		stack.resource_ident(self.build_label(Self::FUNCTION))
	}

	/// The function's code, a zip of the runtime `blob` in the deploy's work
	/// directory beside its [`bootstrap_script`](Self::bootstrap_script), ie
	/// `target/infra/beet-site/lambda/rollup/<cid>-<script digest>.zip`: named
	/// by both, so a release whose runtime and launch did not change uploads
	/// the same zip and the function is not updated ([`prepare`]).
	///
	/// ## Errors
	/// Errors as [`bootstrap_script`](Self::bootstrap_script) does.
	///
	/// [`prepare`]: Self::prepare
	pub fn code_path(
		&self,
		work_dir: &AbsPath,
		blob: &BlobRef,
	) -> Result<AbsPath> {
		let script =
			digest_ext::stable_u64(self.bootstrap_script()?.as_bytes());
		work_dir
			.join(format!(
				"lambda/{}/{}-{script:016x}.zip",
				self.label, blob.cid
			))
			.xok()
	}

	/// The zip's `bootstrap` script: the runtime exec'd with the argv half
	/// of the block's [`bootstrap`](Self::bootstrap), then its
	/// [`exec_route`](Self::exec_route), ie `exec /var/task/beet
	/// --server=http serve`. A request rank knob reaches the route it starts
	/// only on argv: from the environment it filters the entry's root, so a
	/// `CliServer` entry declines its own start.
	///
	/// ## Errors
	/// Errors when a knob cannot be rendered into an exec line.
	pub fn bootstrap_script(&self) -> Result<String> {
		let (argv, _) =
			deployed_servers(&self.bootstrap, false).split_channels();
		let args = argv
			.to_argv()?
			.into_iter()
			.chain(self.exec_route.iter().cloned())
			.map(|arg| format!(" {arg}"))
			.collect::<String>();
		format!("#!/bin/sh\nexec /var/task/beet{args}\n").xok()
	}

	/// An interpolated reference to the function's arn, ie what an invoker
	/// targets and scopes its permission to.
	pub fn arn(&self, stack: &ResolvedStack) -> String {
		format!("${{aws_lambda_function.{}.arn}}", self.ident(stack).label())
	}

	/// Add a hostname the function answers (the first added is the ACM cert's
	/// primary domain, the rest are subject alternative names). See
	/// [`dns`](Self::dns).
	pub fn with_dns(mut self, dns: DnsProvider) -> Self {
		self.dns.push(dns);
		self
	}

	/// This block as its stage publishes it: its own hostnames, then the
	/// [`DnsRecord`] children of `entity` the stage names.
	pub fn published(
		&self,
		records: &DnsRecords,
		entity: Entity,
	) -> Result<Self> {
		records
			.of(entity)?
			.into_iter()
			.fold(self.clone(), Self::with_dns)
			.xok()
	}

	/// Whether this declaration is coherent: a function with no http front end
	/// has nothing for a hostname to point at, so declaring both is a deploy-time
	/// failure rather than a record published at a gateway that does not exist.
	pub fn validate(&self) -> Result {
		if !self.http && !self.dns.is_empty() {
			bevybail!(
				"the lambda '{}' publishes {} hostname(s) but declares `http=false`: \
				 a function with no gateway has nothing for a record to address",
				self.label,
				self.dns.len()
			);
		}
		Ok(())
	}
}

impl Block for LambdaBlock {
	fn label(&self) -> &SmolStr { &self.label }

	/// Tofu variables the function's environment reads, ie the
	/// [`env_vars`](Self::env_vars).
	fn variables(&self, _stack: &ResolvedStack) -> Vec<Variable> {
		self.env_vars.clone()
	}

	fn runtime_label(&self) -> Option<&SmolStr> { Some(&self.label) }
}

/// The [`DeployRender`] render system, registered by [`InfraPlugin`] beside
/// the type registration.
impl LambdaBlock {
	/// Render the function and its secondaries into the config, its code the
	/// zip of the runtime its stack's served release ships.
	pub(crate) fn render(
		mut scopes: AncestorQuery<&mut RenderScope>,
		stacks: StackQuery,
		blocks: Query<(Entity, &LambdaBlock)>,
		records: DnsRecords,
		package_stores: PackageStoreQuery,
		reads: ReadsSecretsQuery,
		reaches: ReachesQuery,
	) {
		for (entity, block) in blocks.iter() {
			let Ok(mut scope) = scopes.get_mut(entity) else {
				continue;
			};
			let block = match block.published(&records, entity) {
				Ok(block) => block,
				Err(err) => {
					scope.error(bevyhow!(
						"LambdaBlock '{}': {err}",
						block.label()
					));
					continue;
				}
			};
			if let Err(err) = reads.refuse(entity) {
				scope.error(bevyhow!("LambdaBlock '{}': {err}", block.label()));
				continue;
			}
			let stack = stacks.resolve(entity);
			let (served, access) =
				match package_stores.get(entity).and_then(|decl| {
					reaches
						.access(&scope, entity, [decl.entity()])
						.map(|access| (decl.served().clone(), access))
				}) {
					Ok(lowered) => lowered,
					Err(err) => {
						scope.error(bevyhow!(
							"LambdaBlock '{}': {err}",
							block.label()
						));
						continue;
					}
				};
			let (deployment, config) = scope.cx();
			if let Err(err) = deployment
				.work_directory(&stack)
				.and_then(|dir| block.code(&dir.into_abs(), served.as_ref()))
				.and_then(|code| {
					block.emit(code, served.as_ref(), &stack, &access, config)
				}) {
				scope.error(bevyhow!("LambdaBlock '{}': {err}", block.label()));
			}
		}
	}

	/// The zip the function runs and its `filebase64sha256` where it is
	/// prepared, a placeholder no apply can create where the stack serves no
	/// release yet, so a `validate` before the first deploy renders.
	fn code(
		&self,
		work_dir: &AbsPath,
		served: Option<&ServedRelease>,
	) -> Result<(AbsPath, Option<String>)> {
		let Some(served) = served else {
			return (
				work_dir.join(format!("lambda/{}/unreleased.zip", self.label)),
				None,
			)
				.xok();
		};
		let (_, blob) =
			served.runtime(Platform::LinuxX64, self.runtime.as_ref())?;
		let path = self.code_path(work_dir, &blob)?;
		let hash = match fs_ext::exists(&path)? {
			#[cfg(feature = "deploy")]
			true => {
				use base64::Engine;
				use sha2::Digest;
				base64::engine::general_purpose::STANDARD
					.encode(sha2::Sha256::digest(fs_ext::read(&path)?))
					.xsome()
			}
			_ => None,
		};
		(path, hash).xok()
	}

	/// Prepare the zip of every function under `caller`'s stack, for the
	/// release its package store serves, where it is not prepared already:
	/// the runtime's blob fetched from the store, verified by its cid, and
	/// zipped beside a `bootstrap` script exec'ing it with the block's
	/// [`exec_route`](Self::exec_route). Run by an apply before it renders,
	/// since a render cannot fetch.
	///
	/// ## Errors
	/// Errors when the release ships no runtime for a function, its blob is
	/// missing, or `zip` fails.
	#[cfg(all(feature = "deploy", not(target_arch = "wasm32")))]
	pub async fn prepare(caller: &AsyncEntity) -> Result {
		let Some(served) = ServedRelease::ensure(caller).await? else {
			return Ok(());
		};
		let functions = caller
			.with_state::<(StackQuery, Query<&LambdaBlock>), _>(
				|entity, (stacks, blocks)| -> Result<_> {
					let (_, stack) = stacks.root(entity)?;
					let dir = stacks.deployment().work_directory(&stack)?;
					stacks
						.declared(entity)?
						.into_iter()
						.filter_map(|child| blocks.get(child).ok().cloned())
						.map(|block| (block, dir.clone().into_abs()))
						.collect::<Vec<_>>()
						.xok()
				},
			)
			.await??;
		for (block, dir) in functions {
			let (_, blob) =
				served.runtime(Platform::LinuxX64, block.runtime.as_ref())?;
			let zip = block.code_path(&dir, &blob)?;
			if fs_ext::exists(&zip)? {
				continue;
			}
			let (_, bytes) = served
				.runtime_bytes(Platform::LinuxX64, block.runtime.as_ref())
				.await?;
			let staging = dir.join(format!("lambda/{}/staging", block.label));
			fs_ext::remove(&staging).ok();
			fs_ext::write(staging.join("beet"), &bytes)?;
			fs_ext::write(
				staging.join("bootstrap"),
				block.bootstrap_script()?,
			)?;
			// the two zipped executable with their dates pinned, so the
			// bytes are the binary's and the script's alone
			ChildProcess::new("sh")
				.with_args([
					"-c".to_string(),
					format!(
						"cd {staging} && chmod 755 beet bootstrap && \
						 touch -d @315532800 beet bootstrap && \
						 zip -X -q {zip} bootstrap beet"
					),
				])
				.run_async()
				.await?;
			fs_ext::remove(&staging)?;
			info!("prepared {zip} for {}", served.describe());
		}
		Ok(())
	}

	/// Emit the function and its secondaries: its log group, role and lowered
	/// runtime policy, and (when [`http`](Self::http)) the public front end.
	fn emit(
		&self,
		(code, source_hash): (AbsPath, Option<String>),
		served: Option<&ServedRelease>,
		stack: &ResolvedStack,
		access: &AccessGrants,
		config: &mut terra::Config,
	) -> Result {
		self.validate()?;
		let region = stack.aws_region()?.clone();

		// CloudWatch log group for Lambda logs
		// Must be created before the Lambda function to ensure proper cleanup
		let function_ident = self.ident(stack);
		let log_group = ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("logs")),
			AwsCloudwatchLogGroupDetails {
				name: Some(
					format!(
						"/aws/lambda/{}",
						function_ident.primary_identifier()
					)
					.into(),
				),
				retention_in_days: Some(30),
				..default()
			},
		);

		// IAM Role for Lambda
		let boundary = RuntimeBoundary::arn(stack, config)?;
		let lambda_role = ResourceDef::new_primary(
			stack.resource_ident(self.build_label("lambda_role")),
			AwsIamRoleDetails {
				assume_role_policy: value!({
					"Version": "2012-10-17",
					"Statement": [{
						"Action": "sts:AssumeRole",
						"Effect": "Allow",
						"Principal": { "Service": "lambda.amazonaws.com" }
					}]
				})
				.to_json_string()
				.into(),
				// every principal a credentialed deploy creates is capped by
				// its stack name's boundary, which is what stops an `iam:*` on
				// names under this stack name from being a route to an
				// administrator
				permissions_boundary: boundary,
				..default()
			},
		);

		// IAM Role Policy Attachment
		let lambda_policy = ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("lambda_basic_policy")),
			AwsIamRolePolicyAttachmentDetails {
				policy_arn: "arn:aws:iam::aws:policy/service-role/AWSLambdaBasicExecutionRole"
					.into(),
				role: lambda_role.field_ref("name").into(),
				..default()
			},
		);

		// The runtime identity: ONE inline policy lowered from the grants the
		// stack's blocks declared, ie the buckets this function serves from and
		// the tables it records to. It used to carry `AmazonS3ReadOnlyAccess`,
		// ie every bucket in the account.
		//
		// Nothing is seeded: the Lambda service loads the function's code from
		// the package bucket under its own identity, and the basic execution
		// role above carries the log writes. A stack declaring nothing therefore
		// grants the function nothing, and no policy resource is emitted at all.
		let policy =
			IamPolicy::new(region.clone(), "lambda function").lower(access)?;
		let document = policy.render()?;
		let policy_ident =
			stack.resource_ident(self.build_label("runtime_policy"));
		let runtime_policy = (!policy.is_empty()).then(|| {
			ResourceDef::new_secondary(
				policy_ident.clone(),
				AwsIamRolePolicyDetails {
					name: Some(policy_ident.primary_identifier().clone()),
					role: lambda_role.field_ref("name").into(),
					policy: document.into(),
					..default()
				},
			)
		});

		// declare terraform variables for env_vars
		for variable in &self.env_vars {
			config.ensure_variable(
				variable.key().as_str(),
				variable.tf_declaration(),
			);
		}

		// Lambda Function
		let lambda_function = ResourceDef::new_primary(
			function_ident,
			AwsLambdaFunctionDetails {
				runtime: Some("provided.al2023".into()),
				handler: Some("bootstrap".into()),
				// uploaded by the apply itself, so no bucket holds a copy
				filename: Some(code.to_string().into()),
				region: Some(region.clone()),
				role: lambda_role.field_ref("arn").into(),
				timeout: Some(self.timeout_secs),
				memory_size: Some(1024),
				source_code_hash: source_hash.map(Into::into),
				environment: Some(vec![
					AwsLambdaFunctionResourceBlockTypeEnvironment {
						variables: Some({
							let mut vars = BTreeMap::new();
							// the release it runs and the cid it must hash
							// to, beside what the block launches it with, named
							// by the same table the runtime parses
							let release = served
								.map(ServedRelease::bootstrap)
								.unwrap_or_default();
							let runtime = BootstrapConfig {
								package: release.package,
								package_cid: release.package_cid,
								// the stage the function actually runs in, or it
								// reports the `dev` default from a prod stack
								stage: stack.stage().clone(),
								// a deployed function IS remote, and this is the
								// only channel that can say so. Without it a
								// declared `<DynamoTableBlock/>` resolves to a
								// workspace directory inside the container.
								service_access: ServiceAccess::Remote,
								// the argv half rides the zip's script
								..self.bootstrap.clone().split_channels().1
							};
							for (key, value) in runtime.to_env() {
								vars.insert(key, value.to_string().into());
							}
							// add env_vars as terraform variable references
							for variable in &self.env_vars {
								vars.insert(
									variable.key().clone(),
									variable.tf_var_ref().into(),
								);
							}
							vars
						}),
					},
				]),
				..default()
			},
		);

		// Core resources
		config
			.add_resource(&log_group)?
			.add_resource(&lambda_role)?
			.add_resource(&lambda_policy)?
			.add_resource(&lambda_function)?;

		// absent when the stack declared no resources for the function to reach
		if let Some(runtime_policy) = &runtime_policy {
			config.add_resource(runtime_policy)?;
		}

		// the public front end, which an invoke-only function does not have
		if self.http {
			self.emit_http(stack, config, &region, &lambda_function)?;
		}

		Ok(())
	}
}

impl LambdaBlock {
	/// Publish the function over http: a function url, an api gateway proxying
	/// every route to it, and the custom domains [`dns`](Self::dns) declares.
	fn emit_http(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		region: &SmolStr,
		lambda_function: &ResourceDef<AwsLambdaFunctionDetails>,
	) -> Result {
		// Lambda Function URL
		let lambda_url = ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("function_url")),
			AwsLambdaFunctionUrlDetails {
				authorization_type: "NONE".into(),
				function_name: lambda_function
					.field_ref("function_name")
					.into(),
				..default()
			},
		);

		// API Gateway v2
		let gateway = ResourceDef::new_primary(
			stack.resource_ident(self.build_label("gateway")),
			AwsApigatewayv2ApiDetails {
				protocol_type: "HTTP".into(),
				..default()
			},
		);

		let lambda_integration = ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("lambda_integration")),
			AwsApigatewayv2IntegrationDetails {
				api_id: gateway.field_ref("id").into(),
				integration_type: "AWS_PROXY".into(),
				integration_uri: Some(
					lambda_function.field_ref("invoke_arn").into(),
				),
				payload_format_version: Some("2.0".into()),
				..default()
			},
		);

		let default_route = ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("default_route")),
			AwsApigatewayv2RouteDetails {
				api_id: gateway.field_ref("id").into(),
				route_key: "$default".into(),
				target: Some(
					format!(
						"integrations/{}",
						lambda_integration.field_ref("id")
					)
					.into(),
				),
				..default()
			},
		);

		let default_stage = ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("default_stage")),
			AwsApigatewayv2StageDetails {
				api_id: gateway.field_ref("id").into(),
				name: "$default".into(),
				auto_deploy: Some(true),
				..default()
			},
		);

		// Lambda Permission for API Gateway
		let apigw_permission = ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("apigw_lambda")),
			AwsLambdaPermissionDetails {
				action: "lambda:InvokeFunction".into(),
				function_name: lambda_function
					.field_ref("function_name")
					.into(),
				principal: "apigateway.amazonaws.com".into(),
				source_arn: Some(
					format!("{}/*/*", gateway.field_ref("execution_arn"))
						.into(),
				),
				..default()
			},
		);

		config
			.add_resource(&lambda_url)?
			.add_resource(&gateway)?
			.add_resource(&lambda_integration)?
			.add_resource(&default_route)?
			.add_resource(&default_stage)?
			.add_resource(&apigw_permission)?;

		// DNS (conditional): a custom domain per authority, and the public record
		// pointing at it.
		self.emit_custom_domains(
			stack,
			config,
			region,
			&gateway,
			&default_stage,
		)?;

		// Outputs
		config
			.add_output(self.build_label("api_endpoint"), terra::Output {
				value: gateway.field_ref("api_endpoint").into(),
				description: Some("The API Gateway endpoint URL".into()),
				sensitive: None,
			})?
			.add_output(self.build_label("function_url"), terra::Output {
				value: lambda_url.field_ref("function_url").into(),
				description: Some("The Lambda function URL".into()),
				sensitive: None,
			})?;

		Ok(())
	}

	/// Publish every [`dns`](Self::dns) authority as an api gateway custom
	/// domain: one DNS-validated ACM certificate covering the whole set, a
	/// `domain_name` + `api_mapping` per authority, and a public record pointing
	/// each authority at its domain's `target_domain_name`.
	///
	/// The custom domain is what makes a proxying CDN work at all: the gateway's
	/// default endpoint routes by `Host` header, so a record pointing a site
	/// hostname at it is answered with a 403. Terminating that hostname here also
	/// gives the edge-to-origin leg a certificate covering the name it asked for,
	/// which a strict-TLS edge requires.
	fn emit_custom_domains(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		region: &SmolStr,
		gateway: &ResourceDef<AwsApigatewayv2ApiDetails>,
		stage: &ResourceDef<AwsApigatewayv2StageDetails>,
	) -> Result {
		let Some(primary) = self.dns.first() else {
			return Ok(());
		};
		let sans = self.dns[1..]
			.iter()
			.map(|dns| dns.authority().clone())
			.collect::<Vec<_>>();
		let cert = ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("cert")),
			AwsAcmCertificateDetails {
				domain_name: Some(primary.authority().clone()),
				validation_method: Some("DNS".into()),
				// Always declared, even when empty: the field is Optional +
				// Computed, so omitting it makes tofu keep the prior cert's SANs
				// rather than shrink the domain set.
				subject_alternative_names: Some(sans),
				region: Some(region.clone()),
				..default()
			},
		);

		// One validation record per authority. `domain_validation_options` is an
		// unordered set, so each record selects its option by `domain_name`,
		// trimming the trailing dot the dns providers reject; the raw fqdn is kept
		// for ACM matching.
		let dvo = cert.field("domain_validation_options");
		let mut validation_addresses = Vec::new();
		let mut validation_fqdns = Vec::new();
		for dns in &self.dns {
			let authority = dns.authority();
			let select = |attr: &str, trim: bool| {
				let value = format!("o.{attr}");
				let value = if trim {
					format!("trimsuffix({value}, \".\")")
				} else {
					value
				};
				format!(
					"${{[for o in {dvo} : {value} if o.domain_name == \"{authority}\"][0]}}"
				)
			};
			validation_addresses.push(SmolStr::from(dns.emit_cname(
				stack,
				config,
				&self.build_label(&format!(
					"cert-validation-{}",
					authority.replace('.', "-")
				)),
				&select("resource_record_name", true),
				&select("resource_record_value", true),
			)?));
			validation_fqdns
				.push(SmolStr::from(select("resource_record_name", false)));
		}

		let cert_validation = ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("cert-validation")),
			AwsAcmCertificateValidationDetails {
				certificate_arn: cert.field_ref("arn").into(),
				validation_record_fqdns: Some(validation_fqdns),
				depends_on: Some(validation_addresses),
				region: Some(region.clone()),
				..default()
			},
		);
		config.add_resource(&cert)?.add_resource(&cert_validation)?;
		// SANs are immutable, so changing the domain set replaces the cert; create
		// the replacement (and validate it) before destroying the old one, so no
		// custom domain ever references a torn-down certificate.
		config.set_lifecycle(
			"aws_acm_certificate",
			cert.ident().label(),
			value!({ "create_before_destroy": true }),
		)?;

		// The gateway stage is named, not referenced, by the mapping, so the
		// dependency is declared rather than inferred.
		let stage_address =
			format!("aws_apigatewayv2_stage.{}", stage.ident().label());
		for dns in &self.dns {
			let authority = dns.authority();
			let suffix = authority.replace('.', "-");
			let domain = ResourceDef::new_secondary(
				stack.resource_ident(
					self.build_label(&format!("domain-{suffix}")),
				),
				AwsApigatewayv2DomainNameDetails {
					domain_name: authority.clone(),
					region: Some(region.clone()),
					domain_name_configuration: Some(vec![
						AwsApigatewayv2DomainNameResourceBlockTypeDomainNameConfiguration {
							// the validated arn, so the domain waits for issuance
							certificate_arn: cert_validation
								.field_ref("certificate_arn")
								.into(),
							endpoint_type: "REGIONAL".into(),
							security_policy: "TLS_1_2".into(),
							..default()
						},
					]),
					..default()
				},
			);
			let mapping = ResourceDef::new_secondary(
				stack.resource_ident(
					self.build_label(&format!("domain-mapping-{suffix}")),
				),
				AwsApigatewayv2ApiMappingDetails {
					api_id: gateway.field_ref("id").into(),
					domain_name: domain.field_ref("id").into(),
					stage: "$default".into(),
					region: Some(region.clone()),
					depends_on: Some(vec![stage_address.clone().into()]),
					..default()
				},
			);
			config.add_resource(&domain)?.add_resource(&mapping)?;
			dns.emit(
				stack,
				config,
				&self.build_label(&format!("dns-{suffix}")),
				&domain.field_ref(
					"domain_name_configuration[0].target_domain_name",
				),
			)?;
		}
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The terraform json for `block` rendered alone, under a stack zoned for
	/// `example.org`.
	fn build_json(block: LambdaBlock) -> String {
		RenderScope::test_json_zoned("example.org", move |parent| {
			parent.spawn(PackageStoreBlock::test_store());
			parent.spawn(block);
		})
	}

	/// An invoke-only function publishes NO http front end: no function url, no
	/// gateway, no route, no anonymous invoke permission.
	///
	/// The gateway's `authorization_type` is `NONE`, so a nightly job that scans
	/// a table and rewrites every row in it would otherwise sit behind a public
	/// url anyone could hold open. It keeps everything a function needs to run:
	/// its role, its log group and the runtime policy its grants lower into.

	/// The zip's script carries the launch's argv half, so `--server` reaches
	/// the route the function starts, and the environment holds none of it.
	///
	/// REGRESSION: `BEET_SERVER=http` in the environment filtered the entry's
	/// root `CliServer`, which declined its own start, so every invocation
	/// of the lifecycle's function exited.
	#[beet_core::test]
	fn the_script_carries_the_argv_half() {
		let block = LambdaBlock::default()
			.with_exec_route("serve")
			.with_bootstrap(BootstrapConfig {
				server: Some(ServerFilter::new("http")),
				..default()
			});
		block
			.bootstrap_script()
			.unwrap()
			.xpect_eq("#!/bin/sh\nexec /var/task/beet --server=http serve\n");
		RenderScope::test_json(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			parent.spawn(block.clone());
		})
		.as_str()
		.xnot()
		.xpect_contains("BEET_SERVER");
	}

	/// A function names no servers of its own, so it boots http, and never a
	/// launch's every declared server.
	#[beet_core::test]
	fn boots_http_unless_named() {
		LambdaBlock::default()
			.with_exec_route("jobs")
			.bootstrap_script()
			.unwrap()
			.xpect_eq("#!/bin/sh\nexec /var/task/beet --server=http jobs\n");
	}

	/// The hostnames a function publishes are its `DnsRecord` children its
	/// stage names, so another stage answers at its gateway alone.
	#[cfg(feature = "cloudflare_dns")]
	#[beet_core::test]
	fn publishes_the_records_its_stage_names() {
		let json = |stage: &str| {
			RenderScope::test_json_staged("example.org", stage, |parent| {
				parent.spawn(PackageStoreBlock::test_store());
				parent.spawn((LambdaBlock::default(), children![DnsRecord {
					authority: "example.org".into(),
					proxied: true,
					stage: Some(StageName::PROD),
				}]));
			})
		};
		json("prod")
			.xpect_contains("aws_apigatewayv2_domain_name")
			.xpect_contains("\"example.org\"");
		json("dev")
			.xnot()
			.xpect_contains("aws_apigatewayv2_domain_name");
	}

	#[beet_core::test]
	fn an_invoke_only_lambda_publishes_no_endpoint() {
		let block = LambdaBlock::default().with_http(false);
		RenderScope::test_json(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			parent.spawn(block.clone());
			parent.spawn(S3BucketBlock::new("app").with_accept_data_loss(true));
		})
		.as_str()
		.xpect_contains("aws_lambda_function")
		.xpect_contains("aws_cloudwatch_log_group")
		.xpect_contains("aws_iam_role_policy")
		// a deployed function resolves its declared stores REMOTELY, which
		// only this channel can say: the zip's `bootstrap` script carries the
		// argv half of the config and the runtime reads this half off the
		// environment. Without it a `<DynamoTableBlock/>` the function
		// records to resolves to a directory inside the container.
		.xpect_contains(r#""BEET_SERVICE_ACCESS":"remote""#)
		.xnot()
		.xpect_contains("aws_lambda_function_url")
		.xnot()
		.xpect_contains("aws_apigatewayv2")
		.xnot()
		.xpect_contains("aws_lambda_permission");
		// ..and a hostname with no gateway to address fails the deploy rather
		// than publishing a record at nothing
		block
			.with_dns(DnsProvider::cloudflare("jobs.beet.org"))
			.validate()
			.unwrap_err()
			.to_string()
			.xpect_contains("has nothing for a record to address");
	}

	/// The runtime identity carries ONE inline policy naming exactly the
	/// resources the stack DECLARED, and none of the account-wide managed
	/// policies. It used to attach `AmazonS3ReadOnlyAccess`, ie every bucket in
	/// the account. `AWSLambdaBasicExecutionRole` is the log writes and stays.
	#[beet_core::test]
	fn grants_only_least_privilege_policies() {
		let (scope, _dir) = RenderScope::test_render(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			let app = parent
				.spawn(S3BucketBlock::new("app").with_accept_data_loss(true))
				.id();
			parent.spawn((LambdaBlock::default(), Reaches(vec![app])));
		});
		let stack = scope.stack().clone();
		scope
			.finish()
			.unwrap()
			.2
			.to_json_string()
			.as_str()
			.xpect_contains("\"aws_iam_role_policy\":")
			.xpect_contains(&format!(
				"arn:aws:s3:::{}/*",
				stack.resource_name("app")
			))
			.xpect_contains("AWSLambdaBasicExecutionRole")
			.xnot()
			.xpect_contains("AmazonS3ReadOnlyAccess");
	}

	/// A grant's [`AccessPermissions`] is REAL: a read-only declaration cannot
	/// be written through the function's identity, and a declared table is
	/// reachable at all (the block had no dynamo path whatsoever).
	#[cfg(feature = "bindings_aws_dynamo")]
	#[beet_core::test]
	fn lowers_permissions_per_grant() {
		RenderScope::test_json(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			let assets = parent
				.spawn(
					S3BucketBlock::new("assets")
						.with_runtime_write(true)
						.with_object_versioning(true),
				)
				.id();
			let analytics =
				parent.spawn(DynamoTableBlock::new("analytics")).id();
			parent.spawn((
				LambdaBlock::default(),
				Reaches(vec![assets, analytics]),
			));
		})
		.as_str()
		.xpect_contains("s3:PutObject")
		.xpect_contains("dynamodb:PutItem");
		RenderScope::test_json(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			let assets = parent.spawn(S3BucketBlock::new("assets")).id();
			parent.spawn((LambdaBlock::default(), Reaches(vec![assets])));
		})
		.as_str()
		.xpect_contains("s3:GetObject")
		.xnot()
		.xpect_contains("s3:PutObject");
	}

	/// Two functions of one stack each lower only what they reach: the
	/// bucket one names is in its policy and in no other's.
	#[beet_core::test]
	fn each_function_lowers_only_what_it_reaches() {
		let (scope, _dir) = RenderScope::test_render(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			let events = parent
				.spawn(S3BucketBlock::new("events").with_accept_data_loss(true))
				.id();
			parent.spawn((
				LambdaBlock::default().with_label("writer"),
				Reaches(vec![events]),
			));
			parent.spawn(LambdaBlock::default().with_label("reader"));
		});
		let stack = scope.stack().clone();
		let config = scope.finish().unwrap().2.to_json();
		let policies = config["resource"]["aws_iam_role_policy"]
			.as_map()
			.unwrap()
			.iter()
			.map(|(ident, policy)| {
				(
					ident.to_string(),
					policy["policy"].as_str().unwrap().to_string(),
				)
			})
			.collect::<Vec<_>>();
		let events = format!("arn:aws:s3:::{}", stack.resource_name("events"));
		policies
			.iter()
			.filter(|(_, policy)| policy.contains(&events))
			.map(|(ident, _)| ident.contains("writer"))
			.collect::<Vec<_>>()
			.xpect_eq(vec![true]);
	}

	/// A `Reaches` naming an entity that declares no grant in the stack is
	/// refused at render rather than lowered to nothing.
	#[beet_core::test]
	fn refuses_reaching_what_declares_no_grant() {
		let (scope, _dir) = RenderScope::test_render(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			let nothing = parent.spawn(Name::new("nothing")).id();
			parent.spawn((LambdaBlock::default(), Reaches(vec![nothing])));
		});
		scope
			.finish()
			.unwrap_err()
			.to_string()
			.xpect_contains("`Reaches` names entity")
			.xpect_contains("declares no grant in this stack");
	}

	/// A stack declaring nothing the function reaches emits no runtime policy at
	/// all, rather than an empty (invalid) document or a wildcard one.
	#[beet_core::test]
	fn nothing_declared_grants_nothing() {
		build_json(LambdaBlock::default())
			.as_str()
			.xnot()
			.xpect_contains("\"aws_iam_role_policy\":")
			.xnot()
			.xpect_contains("s3:GetObject");
	}

	/// A resource kind this compute cannot lower FAILS the deploy naming it and
	/// the compute, rather than silently shipping a function that cannot reach
	/// it.
	#[beet_core::test]
	fn unknown_grant_kind_fails_the_deploy() {
		// a foreign grant kind has no declaring block in this crate, so the
		// injection goes straight at `emit` rather than through the schedule
		let (stack, deployment, _dir) = ResolvedStack::default_local();
		let mut config = deployment.create_config(&stack);
		LambdaBlock::default()
			.emit(
				(AbsPath::new("/tmp/code.zip").unwrap(), None),
				None,
				&stack,
				&AccessGrants::new(vec![AccessGrant::read(
					"gcs_bucket",
					"some-bucket",
				)]),
				&mut config,
			)
			.unwrap_err()
			.to_string()
			.xpect_contains("`gcs_bucket`")
			.xpect_contains("no IAM lowering")
			.xpect_contains("lambda function");
	}

	/// The function must carry `BEET_STAGE` so the deployed runtime reports the
	/// stage it is actually running in. Asserted against a named stage, since the
	/// `dev` default renders to nothing.
	#[beet_core::test]
	fn injects_beet_stage_env() {
		let (stack, region) = Stack::test_local();
		let (scope, _dir) = RenderScope::test_render_stack(
			(stack.with_stage(StageName::PROD), region),
			|parent| {
				parent.spawn(PackageStoreBlock::test_store());
				parent.spawn(LambdaBlock::default());
			},
		);
		scope
			.finish()
			.unwrap()
			.2
			.to_json_string()
			.xpect_contains("\"BEET_STAGE\":\"prod\"");
	}

	/// The default block answers only on the gateway's `execute-api` endpoint, so
	/// it emits no certificate, no custom domain and no record at all.
	#[beet_core::test]
	fn no_dns_emits_no_custom_domain() {
		build_json(LambdaBlock::default())
			.as_str()
			.xpect_contains("aws_apigatewayv2_api")
			.xnot()
			.xpect_contains("aws_acm_certificate")
			.xnot()
			.xpect_contains("aws_apigatewayv2_domain_name")
			.xnot()
			.xpect_contains("cloudflare_dns_record");
	}

	/// An authority is a custom domain, not a record at the default endpoint: the
	/// gateway routes by `Host`, so a bare record would be answered with a 403.
	/// The public record therefore points at the domain's `target_domain_name`.
	#[beet_core::test]
	fn dns_emits_custom_domain_mapped_to_the_default_stage() {
		let json = build_json(LambdaBlock::default().with_dns(
			DnsProvider::cloudflare("example.org").with_proxied(true),
		));
		json.as_str()
			.xpect_contains("aws_acm_certificate")
			.xpect_contains("aws_acm_certificate_validation")
			.xpect_contains("\"validation_method\":\"DNS\"")
			// declared even when empty, so a later shrink is tracked rather than
			// leaving a stale multi-SAN cert
			.xpect_contains("\"subject_alternative_names\":[]")
			.xpect_contains("aws_apigatewayv2_domain_name")
			.xpect_contains("\"endpoint_type\":\"REGIONAL\"")
			.xpect_contains("aws_apigatewayv2_api_mapping")
			.xpect_contains("\"stage\":\"$default\"")
			.xpect_contains("target_domain_name")
			.xpect_contains("zone123")
			// the site record rides the edge
			.xpect_contains("\"proxied\":true");
		// the acm validation record must stay unproxied, or the CA cannot read it
		json.matches("\"proxied\":false").count().xpect_eq(1);
		// the record points at the custom domain, never at the gateway's default
		// endpoint, which answers no other host
		json.as_str()
			.xpect_contains("domain_name_configuration[0].target_domain_name}");
	}

	/// Several authorities share one certificate (the rest as SANs) but each gets
	/// its own custom domain, mapping and record.
	#[beet_core::test]
	fn multiple_dns_emits_a_domain_each_on_one_cert() {
		let json = build_json(
			LambdaBlock::default()
				.with_dns(DnsProvider::cloudflare("example.org"))
				.with_dns(DnsProvider::cloudflare("www.example.org")),
		);
		json.as_str()
			.xpect_contains(
				"\"subject_alternative_names\":[\"www.example.org\"]",
			)
			.xpect_contains("domain_example_org")
			.xpect_contains("domain_www_example_org")
			.xpect_contains("domain_mapping_example_org")
			.xpect_contains("domain_mapping_www_example_org");
		json.matches("\"aws_acm_certificate\"").count().xpect_eq(1);
		// one custom domain each, counted by the config block only a domain has
		json.matches("\"domain_name_configuration\"")
			.count()
			.xpect_eq(2);
	}

	// drives the native tofu Project, so it cannot compile for wasm
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn validate() {
		let (scope, _dir) = RenderScope::test_render(|parent| {
			parent.spawn(PackageStoreBlock::test_store());
			parent.spawn(LambdaBlock::default());
		});
		StateEncryption::ensure_test_passphrase();
		scope
			.resolve_project()
			.await
			.unwrap()
			.validate_offline()
			.await
			.unwrap();
	}
}
