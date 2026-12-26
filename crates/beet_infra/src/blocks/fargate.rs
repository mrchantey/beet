use crate::bindings::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Container image base to use for the Fargate task.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Reflect)]
pub enum ContainerImage {
	/// Scratch image - most lightweight, requires static binary.
	Scratch,
	/// Alpine Linux - lightweight with shell and basic utilities, uses musl libc.
	Alpine,
	/// Debian slim - small Debian-based image with glibc.
	#[default]
	DebianSlim,
}

impl ContainerImage {
	/// Get the base image name for Dockerfile FROM instruction.
	pub fn base_image(&self) -> &str {
		match self {
			Self::Scratch => "scratch",
			Self::Alpine => "alpine:latest",
			Self::DebianSlim => "debian:bookworm-slim",
		}
	}

	/// Whether this image needs a shell entrypoint.
	pub fn needs_entrypoint(&self) -> bool { matches!(self, Self::Scratch) }
}

/// Opinionated terraform configuration for an AWS Fargate service fronted by a
/// single Network Load Balancer:
/// - ECS cluster, task definition, and service (autoscaled on CPU)
/// - ECR repository for container images
/// - VPC with public subnets across two availability zones
/// - One NLB serving HTTP on 80, raw-TCP ssh on 22, and HTTPS on 443 (TLS
///   terminated with an ACM certificate)
/// - IAM roles for task execution and runtime, a CloudWatch log group
/// - ACM certificate (DNS-validated) and the public DNS record, when [`dns`] is
///   set
///
/// One NLB carries every transport: it operates at layer 4 and uses no security
/// group, so the task security group accepts the container ports directly. SSH
/// is raw TCP (the NLB cannot terminate it), while 80 and 443 forward to the
/// same HTTP target group (443 after terminating TLS).
///
/// Authored directly, ie `<FargateBlock exec_route="serve" allow_ssh=true/>`,
/// its hostnames as [`DnsRecord`] children. The task boots http, and the ssh
/// terminal under [`allow_ssh`](Self::allow_ssh), unless its bootstrap names
/// its servers, and binds every declaration remotely.
///
/// [`dns`]: Self::dns
#[derive(
	Debug, Clone, Get, SetWith, Serialize, Deserialize, Component, Reflect,
)]
#[reflect(Component, Default)]
#[component(immutable, on_insert = ErasedBlock::on_insert::<Self>,
	on_remove = ErasedBlock::on_remove
)]
pub struct FargateBlock {
	/// Label used as a prefix for all terraform resources.
	/// Also used as the artifact name and ECR repository.
	label: SmolStr,
	/// Tofu variables to be inserted as environment variables
	/// in the Fargate task.
	#[serde(default)]
	env_vars: Vec<Variable>,
	/// The deployed binary's [`BootstrapConfig`], split at render time by
	/// [`BootstrapConfig::split_channels`]: boot selection (the `--server`
	/// set) rides the container `CMD` that [`BuildDockerImage`] writes,
	/// ambient service config (the stage, the service access, the analytics
	/// table) rides the task-definition env. The platform bindings the block
	/// itself owns (the bind host, the container ports, the release the stage
	/// serves) are merged in at render time, so a caller never sets them.
	#[serde(default)]
	bootstrap: BootstrapConfig,
	/// The route the container boots, trailing the `CMD`'s flags, for an entry
	/// whose root is a `CliServer` dispatcher (`serve`): a deployed site says
	/// which of its routes IS the site. Empty for an entry whose root is its
	/// server.
	#[serde(default)]
	#[set_with(into)]
	exec_route: SmolStr,
	/// The runtime the container runs, the entry's `linux-x64` one when
	/// absent.
	#[serde(default)]
	#[set_with(unwrap_option, into)]
	runtime: Option<RuntimeName>,
	/// DNS + HTTPS configuration, one entry per hostname the NLB answers. When
	/// non-empty, a single ACM certificate is provisioned covering every
	/// authority (the first is the cert's primary domain, the rest are subject
	/// alternative names), DNS-validated through these providers; a 443 TLS
	/// listener is added; and a record per authority points at the NLB. Add one
	/// with [`with_dns`](Self::with_dns).
	#[serde(default)]
	#[set_with(skip)]
	dns: Vec<DnsProvider>,
	/// Port the runtime listens on inside the container.
	container_port: u16,
	/// Port the SSH server listens on inside the container, forwarded by the
	/// NLB's port-22 listener. Defaults to 22 so `ssh <host>` needs no `-p`; the
	/// container runs as root and so can bind the privileged port.
	ssh_container_port: u16,
	/// Whether to provision ssh (the NLB ssh listener + target group, task
	/// security-group ssh ingress, and the `BEET_SSH_PORT` env var). When
	/// `false` the deployment is http(s)-only.
	allow_ssh: bool,
	/// Task CPU units (256, 512, 1024, 2048, 4096).
	cpu: u16,
	/// Task memory in MB (512, 1024, 2048, 4096, 8192, etc).
	memory: u16,
	/// Desired number of tasks to run, kept within `[min_count, max_count]`.
	desired_count: u32,
	/// Minimum number of tasks the autoscaling target may scale down to.
	min_count: u32,
	/// Maximum number of tasks the autoscaling target may scale up to.
	max_count: u32,
	/// Target average CPU utilization (percent) for target tracking autoscaling.
	cpu_target_percent: f64,
	/// Health check path for the HTTP target group.
	health_check_path: SmolStr,
	/// Container image base.
	container_image: ContainerImage,
	/// The deploy layer for the image registry
	/// ([`Config::STORAGE_LAYER`](terra::Config::STORAGE_LAYER) by default): the
	/// deploy pushes the image into the registry before the task definition
	/// names that image, so it converges ahead of the push.
	registry_layer: SmolStr,
}

impl Default for FargateBlock {
	fn default() -> Self {
		Self {
			label: "main-fargate".into(),
			registry_layer: terra::Config::STORAGE_LAYER.into(),
			dns: Vec::new(),
			container_port: beet_net::prelude::DEFAULT_HTTP_PORT,
			ssh_container_port: 22,
			allow_ssh: false,
			cpu: 256,
			memory: 512,
			desired_count: 1,
			min_count: 1,
			max_count: 4,
			cpu_target_percent: 50.0,
			health_check_path: "/status".into(),
			container_image: ContainerImage::default(),
			env_vars: Vec::new(),
			bootstrap: default(),
			exec_route: default(),
			runtime: None,
		}
	}
}

impl FargateBlock {
	/// Build a prefixed label for terraform resources.
	pub fn build_label(&self, suffix: &str) -> String {
		format!("{}--{}", self.label, suffix)
	}

	/// Add a hostname the NLB answers (the first added is the ACM cert's primary
	/// domain, the rest are subject alternative names). See [`dns`](Self::dns).
	pub fn with_dns(mut self, dns: DnsProvider) -> Self {
		self.dns.push(dns);
		self
	}

	/// The deployed binary's argv config: the block's own [`bootstrap`](Self::bootstrap)
	/// reduced to its argv channel, which [`BuildDockerImage`] renders into the
	/// image `CMD`.
	pub fn cmd_bootstrap(&self) -> BootstrapConfig {
		deployed_servers(&self.bootstrap, self.allow_ssh)
			.split_channels()
			.0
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

	/// Generate a shortened name for AWS resources with length limits (eg LB +
	/// target-group names, which are account-region-global and max 32 chars).
	/// Includes the stack prefix in the length calculation and falls back to a
	/// hash when over 32 characters.
	fn short_name(&self, stack: &ResolvedStack, suffix: &str) -> SmolStr {
		let full = format!(
			"{}--{}--{}--{}",
			stack.name(),
			stack.stage(),
			self.label,
			suffix
		);
		if full.len() <= 32 {
			full.into()
		} else {
			// a deployed name, so a digest every toolchain agrees on
			let hash = digest_ext::hex::<sha2::Sha256>(full.as_bytes());
			if suffix.len() + 9 <= 32 {
				format!("{}-{}", &hash[..8], suffix).into()
			} else {
				hash[..31].to_string().into()
			}
		}
	}

	/// The tag of the image running the runtime `blob`, its cid, so an
	/// unchanged runtime is one image whatever release it serves.
	pub fn image_tag(blob: &BlobRef) -> SmolStr { blob.cid.to_string().into() }

	/// The container image uri for the task definition: the image of the
	/// served release's runtime, `unreleased` where the stage serves none.
	fn container_image_uri(
		&self,
		served: Option<&ServedRelease>,
		ecr_repo_url_ref: &str,
	) -> Result<SmolStr> {
		let tag = match served {
			Some(served) => Self::image_tag(
				&served.runtime(Platform::LinuxX64, self.runtime.as_ref())?.1,
			),
			None => "unreleased".into(),
		};
		SmolStr::from(format!("{ecr_repo_url_ref}:{tag}")).xok()
	}
}

impl Block for FargateBlock {
	fn label(&self) -> &SmolStr { &self.label }

	/// Tofu variables the task's env references, ie the
	/// [`env_vars`](Self::env_vars).
	fn variables(&self, _stack: &ResolvedStack) -> Vec<Variable> {
		self.env_vars.clone()
	}

	fn runtime_label(&self) -> Option<&SmolStr> { Some(&self.label) }
}

/// The [`DeployRender`] render system, registered by [`InfraPlugin`] beside
/// the type registration.
impl FargateBlock {
	/// Render the service into the config, lowering the declared grants into
	/// the task role's inline policy.
	pub(crate) fn render(
		mut scopes: AncestorQuery<&mut RenderScope>,
		stacks: StackQuery,
		blocks: Query<(Entity, &FargateBlock)>,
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
						"FargateBlock '{}': {err}",
						block.label()
					));
					continue;
				}
			};
			let stack = stacks.resolve(entity);
			let package = package_stores.find(entity).ok().flatten();
			let served =
				package.as_ref().and_then(|decl| decl.served().clone());
			let access = match reaches.access(
				&scope,
				entity,
				package.map(|decl| decl.entity()),
			) {
				Ok(access) => access,
				Err(err) => {
					scope.error(bevyhow!(
						"FargateBlock '{}': {err}",
						block.label()
					));
					continue;
				}
			};
			let (_, config) = scope.cx();
			if let Err(err) = reads.refuse(entity).and_then(|()| {
				block.emit(&stack, served.as_ref(), &access, config)
			}) {
				scope
					.error(bevyhow!("FargateBlock '{}': {err}", block.label()));
			}
		}
	}

	/// Emit the whole service: networking, the NLB, the roles (with the grants
	/// lowered into the task role's inline policy), the task definition and its
	/// autoscaling.
	fn emit(
		&self,
		stack: &ResolvedStack,
		served: Option<&ServedRelease>,
		access: &AccessGrants,
		config: &mut terra::Config,
	) -> Result {
		let region = stack.aws_region()?;
		let name = stack.name();
		let stage = stack.stage();

		// declare terraform variables for env_vars
		for variable in &self.env_vars {
			config.ensure_variable(
				variable.key().as_str(),
				variable.tf_declaration(),
			);
		}

		// CloudWatch log group for container logs
		let log_group = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("logs")),
			AwsCloudwatchLogGroupDetails {
				name: Some(format!("/ecs/{}/{}", name, stage).into()),
				retention_in_days: Some(30),
				..default()
			},
		);

		// ECR repository for container images
		let ecr_repo = terra::ResourceDef::new_primary(
			stack.resource_ident(self.build_label("ecr")),
			AwsEcrRepositoryDetails {
				force_delete: Some(true),
				..default()
			},
		);
		let ecr_url_ref = ecr_repo.field_ref("repository_url");

		// VPC for Fargate tasks
		let vpc = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("vpc")),
			AwsVpcDetails {
				cidr_block: Some("10.0.0.0/16".into()),
				enable_dns_hostnames: Some(true),
				enable_dns_support: Some(true),
				tags: Some(self.name_tags(stack, "vpc")),
				..default()
			},
		);

		// Internet Gateway
		let igw = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("igw")),
			AwsInternetGatewayDetails {
				vpc_id: Some(vpc.field_ref("id").into()),
				tags: Some(self.name_tags(stack, "igw")),
				..default()
			},
		);

		// Public subnets in two AZs
		let subnet_a = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("subnet-a")),
			AwsSubnetDetails {
				vpc_id: vpc.field_ref("id").into(),
				cidr_block: Some("10.0.1.0/24".into()),
				availability_zone: Some(format!("{}a", region).into()),
				map_public_ip_on_launch: Some(true),
				tags: Some(self.name_tags(stack, "subnet-a")),
				..default()
			},
		);
		let subnet_b = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("subnet-b")),
			AwsSubnetDetails {
				vpc_id: vpc.field_ref("id").into(),
				cidr_block: Some("10.0.2.0/24".into()),
				availability_zone: Some(format!("{}b", region).into()),
				map_public_ip_on_launch: Some(true),
				tags: Some(self.name_tags(stack, "subnet-b")),
				..default()
			},
		);

		// Route table with a default route to the internet gateway
		let route_table = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("route-table")),
			AwsRouteTableDetails {
				vpc_id: vpc.field_ref("id").into(),
				tags: Some(self.name_tags(stack, "route-table")),
				..default()
			},
		);
		let igw_route = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("igw-route")),
			AwsRouteDetails {
				route_table_id: route_table.field_ref("id").into(),
				destination_cidr_block: Some("0.0.0.0/0".into()),
				gateway_id: Some(igw.field_ref("id").into()),
				..default()
			},
		);
		let rt_assoc_a = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("rt-assoc-a")),
			AwsRouteTableAssociationDetails {
				subnet_id: Some(subnet_a.field_ref("id").into()),
				route_table_id: route_table.field_ref("id").into(),
				..default()
			},
		);
		let rt_assoc_b = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("rt-assoc-b")),
			AwsRouteTableAssociationDetails {
				subnet_id: Some(subnet_b.field_ref("id").into()),
				route_table_id: route_table.field_ref("id").into(),
				..default()
			},
		);

		// Task security group. The NLB is layer 4 with no security group and
		// preserves client IPs, so the container ports accept traffic directly
		// from anywhere rather than from a load-balancer security group.
		let task_sg = terra::ResourceDef::new_primary(
			stack.resource_ident(self.build_label("task-sg")),
			AwsSecurityGroupDetails {
				description: Some("Security group for ECS tasks".into()),
				vpc_id: Some(vpc.field_ref("id").into()),
				tags: Some(self.name_tags(stack, "task-sg")),
				..default()
			},
		);
		let task_sg_http_ingress = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("task-sg-http-in")),
			AwsSecurityGroupRuleDetails {
				security_group_id: task_sg.field_ref("id").into(),
				r#type: "ingress".into(),
				from_port: self.container_port.into(),
				to_port: self.container_port.into(),
				protocol: "tcp".into(),
				cidr_blocks: Some(vec!["0.0.0.0/0".into()]),
				..default()
			},
		);
		let task_sg_ssh_ingress = self.allow_ssh.then(|| {
			terra::ResourceDef::new_secondary(
				stack.resource_ident(self.build_label("task-sg-ssh-in")),
				AwsSecurityGroupRuleDetails {
					security_group_id: task_sg.field_ref("id").into(),
					r#type: "ingress".into(),
					from_port: self.ssh_container_port.into(),
					to_port: self.ssh_container_port.into(),
					protocol: "tcp".into(),
					cidr_blocks: Some(vec!["0.0.0.0/0".into()]),
					..default()
				},
			)
		});
		let task_sg_egress = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("task-sg-out")),
			AwsSecurityGroupRuleDetails {
				security_group_id: task_sg.field_ref("id").into(),
				r#type: "egress".into(),
				from_port: 0,
				to_port: 0,
				protocol: "-1".into(),
				cidr_blocks: Some(vec!["0.0.0.0/0".into()]),
				..default()
			},
		);

		// The one Network Load Balancer. Cross-zone balancing lets either AZ's
		// node reach a single task in the other AZ.
		let nlb = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("lb")),
			AwsLbDetails {
				name: Some(self.short_name(stack, "lb")),
				load_balancer_type: Some("network".into()),
				enable_cross_zone_load_balancing: Some(true),
				subnets: Some(vec![
					subnet_a.field_ref("id").into(),
					subnet_b.field_ref("id").into(),
				]),
				tags: Some(self.name_tags(stack, "lb")),
				..default()
			},
		);

		// HTTP target group (TCP at layer 4, HTTP `/status` check). 80 and 443
		// both forward here. `preserve_client_ip` is off by default for ip
		// targets, which would make every peer addr the NLB's private ip; the
		// real client ip is needed for the analytics geoip country.
		let http_tg = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("tg")),
			AwsLbTargetGroupDetails {
				name: Some(self.short_name(stack, "tg")),
				port: Some(self.container_port.into()),
				protocol: Some("TCP".into()),
				target_type: Some("ip".into()),
				preserve_client_ip: Some("true".into()),
				vpc_id: Some(vpc.field_ref("id").into()),
				health_check: Some(vec![
					AwsLbTargetGroupResourceBlockTypeHealthCheck {
						enabled: Some(true),
						protocol: Some("HTTP".into()),
						path: Some(self.health_check_path.clone()),
						matcher: Some("200".into()),
						interval: Some(30),
						// NLB HTTP checks require equal healthy/unhealthy counts.
						healthy_threshold: Some(3),
						unhealthy_threshold: Some(3),
						..default()
					},
				]),
				..default()
			},
		);

		// HTTP listener on 80 -> http target group.
		let http_listener = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("listener-http")),
			AwsLbListenerDetails {
				load_balancer_arn: nlb.field_ref("arn").into(),
				port: Some(80),
				protocol: Some("TCP".into()),
				default_action: Some(vec![forward_to(&http_tg)]),
				..default()
			},
		);

		// SSH target group + listener on 22 (raw TCP), only when `allow_ssh`.
		let ssh_infra = self.allow_ssh.then(|| {
			let ssh_tg = terra::ResourceDef::new_secondary(
				stack.resource_ident(self.build_label("ssh-tg")),
				AwsLbTargetGroupDetails {
					name: Some(self.short_name(stack, "ssh-tg")),
					port: Some(self.ssh_container_port.into()),
					protocol: Some("TCP".into()),
					target_type: Some("ip".into()),
					preserve_client_ip: Some("true".into()),
					vpc_id: Some(vpc.field_ref("id").into()),
					health_check: Some(vec![
						AwsLbTargetGroupResourceBlockTypeHealthCheck {
							enabled: Some(true),
							protocol: Some("TCP".into()),
							interval: Some(30),
							healthy_threshold: Some(3),
							unhealthy_threshold: Some(3),
							..default()
						},
					]),
					..default()
				},
			);
			let ssh_listener = terra::ResourceDef::new_secondary(
				stack.resource_ident(self.build_label("listener-ssh")),
				AwsLbListenerDetails {
					load_balancer_arn: nlb.field_ref("arn").into(),
					port: Some(self.ssh_container_port.into()),
					protocol: Some("TCP".into()),
					default_action: Some(vec![forward_to(&ssh_tg)]),
					..default()
				},
			);
			(ssh_tg, ssh_listener)
		});

		// HTTPS: a SAN ACM cert (DNS-validated) + a 443 TLS listener, only when a
		// dns authority is configured.
		let https_infra = (!self.dns.is_empty())
			.then(|| self.emit_https(stack, config, &nlb, &http_tg))
			.transpose()?;

		// IAM execution role (ECS pulls images + writes logs). `new_primary`
		// stack-prefixes the role name (IAM role names are account-global).
		let boundary = RuntimeBoundary::arn(stack, config)?;
		let exec_role = terra::ResourceDef::new_primary(
			stack.resource_ident(self.build_label("exec-role")),
			AwsIamRoleDetails {
				assume_role_policy: ecs_assume_role_policy(),
				// every principal a credentialed deploy creates is capped by
				// its stack name's boundary, which is what stops an `iam:*` on
				// names under this stack name from being a route to an
				// administrator
				permissions_boundary: boundary.clone(),
				..default()
			},
		);
		let exec_policy = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("exec-policy")),
			AwsIamRolePolicyAttachmentDetails {
				policy_arn: "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
					.into(),
				role: exec_role.field_ref("name").into(),
				..default()
			},
		);

		// IAM task role: the identity the CONTAINER runs as, carrying one inline
		// policy lowered from the grants the stack's blocks declared. It used to
		// carry `AmazonS3FullAccess` + `AmazonDynamoDBFullAccess`, ie every
		// bucket and every table in the account. Stack-prefixed for the same
		// reason as the exec role.
		//
		// Nothing is seeded: pulling the image and shipping the container's logs
		// are the EXEC role's job, and the task reads its artifact from the image
		// rather than the package bucket. A stack declaring nothing therefore
		// grants the task nothing, and no policy resource is emitted at all.
		let task_role = terra::ResourceDef::new_primary(
			stack.resource_ident(self.build_label("task-role")),
			AwsIamRoleDetails {
				assume_role_policy: ecs_assume_role_policy(),
				// every principal a credentialed deploy creates is capped by
				// its stack name's boundary, which is what stops an `iam:*` on
				// names under this stack name from being a route to an
				// administrator
				permissions_boundary: boundary,
				..default()
			},
		);
		let policy =
			IamPolicy::new(region.clone(), "fargate task").lower(access)?;
		let document = policy.render()?;
		let policy_ident =
			stack.resource_ident(self.build_label("task-policy"));
		let task_policy = (!policy.is_empty()).then(|| {
			terra::ResourceDef::new_secondary(
				policy_ident.clone(),
				AwsIamRolePolicyDetails {
					name: Some(policy_ident.primary_identifier().clone()),
					role: task_role.field_ref("name").into(),
					policy: document.into(),
					..default()
				},
			)
		});

		// ECS cluster
		let cluster = terra::ResourceDef::new_primary(
			stack.resource_ident(self.build_label("cluster")),
			AwsEcsClusterDetails {
				name: self.build_label("cluster").into(),
				..default()
			},
		);

		// Container environment variables. The `BEET_*` set is rendered from the
		// block's `BootstrapConfig` with the platform bindings merged in, so the
		// names the deploy writes are by construction the names the runtime reads.
		let runtime = BootstrapConfig {
			host: Some(core::net::Ipv4Addr::UNSPECIFIED.into()),
			port: Some(self.container_port),
			ssh_port: self.allow_ssh.then_some(self.ssh_container_port),
			// the deployed stage, so the running process reports (and names cloud
			// resources for) the stage it is actually deployed to.
			stage: stage.clone(),
			// a deployed task IS remote: without it a declared
			// `<DynamoTableBlock/>` resolves to a directory in the container
			service_access: ServiceAccess::Remote,
			..deployed_servers(&self.bootstrap, self.allow_ssh)
		};
		let mut env_vars = BTreeMap::new();
		// the release the stage serves and the cid it must hash to, so the
		// image stays the runtime's alone
		let release = served.map(ServedRelease::bootstrap).unwrap_or_default();
		for (key, value) in runtime
			.split_channels()
			.1
			.to_env()
			.into_iter()
			.chain(release.to_env())
		{
			env_vars.insert(key, value.to_string());
		}
		// third-party conventions the block emits directly; not beet config.
		env_vars.insert("RUST_LOG".into(), "info".into());
		env_vars.insert("AWS_REGION".into(), region.to_string());
		// env_vars as terraform variable references
		for variable in &self.env_vars {
			env_vars
				.insert(variable.key().clone(), variable.tf_var_ref().into());
		}

		// Task definition. The http port is always mapped; the ssh port only
		// when `allow_ssh`.
		let mut port_mappings = vec![value!({
			"containerPort": self.container_port,
			"protocol": "tcp"
		})];
		if self.allow_ssh {
			port_mappings.push(value!({
				"containerPort": self.ssh_container_port,
				"protocol": "tcp"
			}));
		}
		let container_defs = value!([{
			"name": self.label.to_string(),
			"image": self.container_image_uri(served, &ecr_url_ref)?,
			"essential": true,
			"portMappings": port_mappings,
			"environment": env_vars.iter().map(|(k, v)| {
				value!({ "name": k, "value": v })
			}).collect::<Vec<_>>(),
			"logConfiguration": {
				"logDriver": "awslogs",
				"options": {
					"awslogs-group": log_group.field_ref("name"),
					"awslogs-region": region.to_string(),
					"awslogs-stream-prefix": "ecs"
				}
			}
		}])
		.to_json_string();
		let task_def = terra::ResourceDef::new_primary(
			stack.resource_ident(self.build_label("task-def")),
			AwsEcsTaskDefinitionDetails {
				family: self.build_label("task").into(),
				network_mode: Some("awsvpc".into()),
				requires_compatibilities: Some(vec!["FARGATE".into()]),
				cpu: Some(self.cpu.to_string().into()),
				memory: Some(self.memory.to_string().into()),
				execution_role_arn: Some(exec_role.field_ref("arn").into()),
				task_role_arn: Some(task_role.field_ref("arn").into()),
				container_definitions: container_defs.into(),
				..default()
			},
		);

		// ECS service. The http target group is always registered; the ssh
		// target group only when `allow_ssh` provisioned it.
		let desired_count =
			self.desired_count.clamp(self.min_count, self.max_count);
		let mut load_balancer =
			vec![AwsEcsServiceResourceBlockTypeLoadBalancer {
				target_group_arn: Some(http_tg.field_ref("arn").into()),
				container_name: self.label.clone(),
				container_port: self.container_port.into(),
				..default()
			}];
		if let Some((ssh_tg, _)) = &ssh_infra {
			load_balancer.push(AwsEcsServiceResourceBlockTypeLoadBalancer {
				target_group_arn: Some(ssh_tg.field_ref("arn").into()),
				container_name: self.label.clone(),
				container_port: self.ssh_container_port.into(),
				..default()
			});
		}
		let service = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("service")),
			AwsEcsServiceDetails {
				name: self.build_label("service").into(),
				cluster: Some(cluster.field_ref("id").into()),
				task_definition: Some(task_def.field_ref("arn").into()),
				desired_count: Some(desired_count.into()),
				launch_type: Some("FARGATE".into()),
				// a task that cannot boot (a bad binary, a missing image) fails
				// the deployment and restores the last good task definition,
				// rather than crash-looping the new one forever. Safe only
				// because the deploy fills the stores before rolling the
				// service, see `TofuApply`: under the old ordering the first
				// tasks always failed, so this would have rolled back every
				// deploy.
				deployment_circuit_breaker: Some(vec![
					AwsEcsServiceResourceBlockTypeDeploymentCircuitBreaker {
						enable: true,
						rollback: true,
					},
				]),
				network_configuration: Some(vec![
					AwsEcsServiceResourceBlockTypeNetworkConfiguration {
						subnets: vec![
							subnet_a.field_ref("id").into(),
							subnet_b.field_ref("id").into(),
						],
						security_groups: Some(vec![
							task_sg.field_ref("id").into(),
						]),
						assign_public_ip: Some(true),
						..default()
					},
				]),
				load_balancer: Some(load_balancer),
				..default()
			},
		);

		// Application Auto Scaling target + CPU target-tracking policy.
		let scaling_resource_id = format!(
			"service/{}/{}",
			cluster.field_ref("name"),
			service.field_ref("name")
		);
		let scaling_target = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("scaling-target")),
			AwsAppautoscalingTargetDetails {
				service_namespace: "ecs".into(),
				scalable_dimension: "ecs:service:DesiredCount".into(),
				resource_id: scaling_resource_id.into(),
				min_capacity: self.min_count.into(),
				max_capacity: self.max_count.into(),
				..default()
			},
		);
		let scaling_policy = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("scaling-policy")),
			AwsAppautoscalingPolicyDetails {
				name: self.build_label("cpu-scaling").into(),
				policy_type: Some("TargetTrackingScaling".into()),
				service_namespace: scaling_target.field_ref("service_namespace").into(),
				scalable_dimension: scaling_target
					.field_ref("scalable_dimension")
					.into(),
				resource_id: scaling_target.field_ref("resource_id").into(),
				target_tracking_scaling_policy_configuration: Some(vec![
					AwsAppautoscalingPolicyResourceBlockTypeTargetTrackingScalingPolicyConfiguration {
						target_value: self.cpu_target_percent as i64,
						predefined_metric_specification: Some(vec![
							TargetTrackingScalingPolicyConfigurationResourceBlockTypePredefinedMetricSpecification {
								predefined_metric_type:
									"ECSServiceAverageCPUUtilization".into(),
								..default()
							},
						]),
						..default()
					},
				]),
				..default()
			},
		);

		// Add all resources. The registry converges in its layer like a bucket:
		// the deploy pushes the image into it before the task definition names
		// that image.
		config
			.add_resource(&log_group)?
			.add_layer_resource(self.registry_layer.clone(), &ecr_repo)?
			.add_resource(&vpc)?
			.add_resource(&igw)?
			.add_resource(&subnet_a)?
			.add_resource(&subnet_b)?
			.add_resource(&route_table)?
			.add_resource(&igw_route)?
			.add_resource(&rt_assoc_a)?
			.add_resource(&rt_assoc_b)?
			.add_resource(&task_sg)?
			.add_resource(&task_sg_http_ingress)?
			.add_resource(&task_sg_egress)?
			.add_resource(&nlb)?
			.add_resource(&http_tg)?
			.add_resource(&http_listener)?
			.add_resource(&exec_role)?
			.add_resource(&exec_policy)?
			.add_resource(&task_role)?
			.add_resource(&cluster)?
			.add_resource(&task_def)?
			.add_resource(&service)?
			.add_resource(&scaling_target)?
			.add_resource(&scaling_policy)?;

		// absent when the stack declared no resources for the task to reach
		if let Some(task_policy) = &task_policy {
			config.add_resource(task_policy)?;
		}
		if let Some(ssh_ingress) = &task_sg_ssh_ingress {
			config.add_resource(ssh_ingress)?;
		}
		if let Some((ssh_tg, ssh_listener)) = &ssh_infra {
			config.add_resource(ssh_tg)?.add_resource(ssh_listener)?;
		}
		if let Some(https_listener) = &https_infra {
			config.add_resource(https_listener)?;
		}

		// Outputs
		config
			.add_output("load_balancer_dns", terra::Output {
				value: nlb.field_ref("dns_name").into(),
				description: Some("The DNS name of the load balancer".into()),
				sensitive: None,
			})?
			.add_output("cluster_name", terra::Output {
				value: cluster.field_ref("name").into(),
				description: Some("The name of the ECS cluster".into()),
				sensitive: None,
			})?
			.add_output("service_name", terra::Output {
				value: service.field_ref("name").into(),
				description: Some("The name of the ECS service".into()),
				sensitive: None,
			})?
			.add_output("ecr_repository_url", terra::Output {
				value: ecr_repo.field_ref("repository_url").into(),
				description: Some("The URL of the ECR repository".into()),
				sensitive: None,
			})?;

		Ok(())
	}
}

impl FargateBlock {
	/// `Name`/`Project`/`Stage` tags for a resource, keyed by `suffix`.
	fn name_tags(
		&self,
		stack: &ResolvedStack,
		suffix: &str,
	) -> BTreeMap<SmolStr, SmolStr> {
		let mut tags = stack.tags();
		tags.insert("Name".into(), self.build_label(suffix).into());
		tags
	}

	/// Provision a single DNS-validated ACM certificate covering every
	/// [`dns`](Self::dns) authority (first is the primary domain, rest are SANs),
	/// publish a record per authority pointing at the NLB, and return the 443 TLS
	/// listener (forwarding to `http_tg` after terminating TLS).
	fn emit_https(
		&self,
		stack: &ResolvedStack,
		config: &mut terra::Config,
		nlb: &terra::ResourceDef<AwsLbDetails>,
		http_tg: &terra::ResourceDef<AwsLbTargetGroupDetails>,
	) -> Result<terra::ResourceDef<AwsLbListenerDetails>> {
		let sans = self.dns[1..]
			.iter()
			.map(|dns| dns.authority().clone())
			.collect::<Vec<_>>();
		let cert = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("cert")),
			AwsAcmCertificateDetails {
				domain_name: Some(self.dns[0].authority().clone()),
				validation_method: Some("DNS".into()),
				// Always declare the SAN set explicitly, even when empty (a
				// single-domain stack). `subject_alternative_names` is Optional +
				// Computed, so OMITTING it makes tofu keep the prior cert's SANs
				// rather than shrink the domain set, silently stranding a stale
				// multi-SAN cert when a stack drops a hostname. The provider reports
				// SANs as the extras only (excluding `domain_name`), so the declared
				// list matches the live cert and a changed set replaces it (SANs are
				// immutable; `create_before_destroy` below covers the swap).
				subject_alternative_names: Some(sans),
				..default()
			},
		);

		// One validation record per authority. `domain_validation_options` is an
		// unordered set, so each record selects its option by `domain_name` (a
		// filtered for-comprehension), trimming trailing dots the dns provider
		// rejects; the raw fqdn is kept for ACM matching.
		let dvo = cert.field("domain_validation_options");
		let mut validation_addresses = Vec::new();
		let mut validation_fqdns = Vec::new();
		for dns in &self.dns {
			let authority = dns.authority();
			let suffix = authority.replace('.', "-");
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
			let address = dns.emit_cname(
				stack,
				config,
				&self.build_label(&format!("cert-validation-{suffix}")),
				&select("resource_record_name", true),
				&select("resource_record_value", true),
			)?;
			validation_addresses.push(SmolStr::from(address));
			validation_fqdns
				.push(SmolStr::from(select("resource_record_name", false)));
			// Public record: authority -> NLB.
			dns.emit(
				stack,
				config,
				&self.build_label(&format!("dns-{suffix}")),
				&nlb.field_ref("dns_name"),
			)?;
		}

		let cert_validation = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("cert-validation")),
			AwsAcmCertificateValidationDetails {
				certificate_arn: cert.field_ref("arn").into(),
				validation_record_fqdns: Some(validation_fqdns),
				depends_on: Some(validation_addresses),
				..default()
			},
		);

		// 443 TLS listener using the validated cert.
		let https_listener = terra::ResourceDef::new_secondary(
			stack.resource_ident(self.build_label("listener-https")),
			AwsLbListenerDetails {
				load_balancer_arn: nlb.field_ref("arn").into(),
				port: Some(443),
				protocol: Some("TLS".into()),
				certificate_arn: Some(
					cert_validation.field_ref("certificate_arn").into(),
				),
				ssl_policy: Some("ELBSecurityPolicy-TLS13-1-2-2021-06".into()),
				default_action: Some(vec![forward_to(http_tg)]),
				..default()
			},
		);

		config.add_resource(&cert)?.add_resource(&cert_validation)?;
		// SANs are immutable, so changing the domain set replaces the cert; create
		// the replacement (and validate it) before destroying the old one, so the
		// 443 listener never references a torn-down certificate.
		config.set_lifecycle(
			"aws_acm_certificate",
			cert.ident().label(),
			value!({ "create_before_destroy": true }),
		)?;
		Ok(https_listener)
	}
}

/// A `forward` default-action targeting `tg`.
fn forward_to(
	tg: &terra::ResourceDef<AwsLbTargetGroupDetails>,
) -> AwsLbListenerResourceBlockTypeDefaultAction {
	AwsLbListenerResourceBlockTypeDefaultAction {
		r#type: "forward".into(),
		target_group_arn: Some(tg.field_ref("arn").into()),
		..default()
	}
}

/// The ECS-tasks `sts:AssumeRole` trust policy, shared by the exec + task roles.
fn ecs_assume_role_policy() -> SmolStr {
	value!({
		"Version": "2012-10-17",
		"Statement": [{
			"Action": "sts:AssumeRole",
			"Effect": "Allow",
			"Principal": { "Service": "ecs-tasks.amazonaws.com" }
		}]
	})
	.to_json_string()
	.into()
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A name past AWS's 32 characters shortens to a digest prefix every
	/// toolchain agrees on, a suffix too long to keep included.
	#[beet_core::test]
	fn shortens_long_names_stably() {
		let stack = Stack::new(stack_name!("a-long-application-name"))
			.with_stage(StageName::PROD)
			.resolve(&RuntimeConfig::default());
		let block = FargateBlock::default();
		let digest = digest_ext::hex::<sha2::Sha256>(
			b"a-long-application-name--prod--main-fargate--lb",
		);
		block
			.short_name(&stack, "lb")
			.xpect_eq(format!("{}-lb", &digest[..8]));
		block.short_name(&stack, &"x".repeat(30)).len().xpect_eq(31);
	}

	/// Build a config from the given block, returning the config, stack, and the
	/// work dir guard that keeps the local stack alive.
	fn build_config(
		block: &FargateBlock,
	) -> (terra::Config, ResolvedStack, TempDir) {
		build_config_at(block, "dev")
	}

	/// [`build_config`] against a stack deployed to `stage`.
	fn build_config_at(
		block: &FargateBlock,
		stage: &str,
	) -> (terra::Config, ResolvedStack, TempDir) {
		let block = block.clone();
		let (stack, region, zone) = Stack::test_zoned("example.org");
		let (scope, dir) = RenderScope::test_render_stack(
			(
				stack.with_stage(StageName::parse(stage).unwrap()),
				region,
				zone,
			),
			move |parent| {
				parent.spawn(block);
			},
		);
		let (stack, _deployment, config) = scope.finish().unwrap();
		(config, stack, dir)
	}

	/// Build the terraform json for the given block.
	fn build_json(block: &FargateBlock) -> String {
		build_config(block).0.to_json_string()
	}

	/// Assert the autoscaling target + policy are emitted regardless of ssh.
	fn xpect_autoscaling(json: &str) {
		json.xpect_contains("aws_appautoscaling_target")
			.xpect_contains("aws_appautoscaling_policy")
			.xpect_contains("ecs:service:DesiredCount")
			.xpect_contains("TargetTrackingScaling")
			.xpect_contains("ECSServiceAverageCPUUtilization")
			.xpect_contains("\"max_capacity\":7")
			.xpect_contains("\"min_capacity\":2")
			.xpect_contains("\"target_value\":65");
	}

	/// The autoscaling-tuned block shared by the tests.
	fn autoscaling_block() -> FargateBlock {
		FargateBlock::default()
			.with_min_count(2)
			.with_max_count(7)
			.with_cpu_target_percent(65.0)
	}

	/// The task role carries ONE inline policy naming exactly the resources the
	/// stack DECLARED, and none of the account-wide managed policies. It used to
	/// attach `AmazonS3FullAccess` + `AmazonDynamoDBFullAccess`, ie every bucket
	/// and every table in the account, to a task reachable from the internet.
	///
	/// The execution role's `AmazonECSTaskExecutionRolePolicy` is a different
	/// identity (the one ECS itself uses to pull the image and ship logs) and
	/// stays.
	#[beet_core::test]
	fn grants_only_least_privilege_policies() {
		let (scope, _dir) = RenderScope::test_render(|parent| {
			let app = parent
				.spawn(S3BucketBlock::new("app").with_accept_data_loss(true))
				.id();
			let analytics =
				parent.spawn(DynamoTableBlock::new("analytics")).id();
			parent.spawn((
				FargateBlock::default(),
				Reaches(vec![app, analytics]),
			));
		});
		let stack = scope.stack().clone();
		let json = scope.finish().unwrap().2.to_json_string();
		json.as_str()
			.xpect_contains("\"aws_iam_role_policy\":")
			.xpect_contains(&format!(
				"arn:aws:s3:::{}/*",
				stack.resource_name("app")
			))
			.xpect_contains(&format!(
				"table/{}",
				stack.resource_name("analytics")
			))
			.xpect_contains("AmazonECSTaskExecutionRolePolicy")
			.xnot()
			.xpect_contains("AmazonS3FullAccess")
			.xnot()
			.xpect_contains("AmazonDynamoDBFullAccess");
	}

	/// A grant's [`AccessPermissions`] is REAL: a read-only declaration cannot be
	/// written through the task's identity.
	#[beet_core::test]
	fn lowers_permissions_per_grant() {
		RenderScope::test_json(|parent| {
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
				FargateBlock::default(),
				Reaches(vec![assets, analytics]),
			));
		})
		.as_str()
		.xpect_contains("s3:PutObject")
		.xpect_contains("dynamodb:PutItem");
		RenderScope::test_json(|parent| {
			let assets = parent.spawn(S3BucketBlock::new("assets")).id();
			parent.spawn((FargateBlock::default(), Reaches(vec![assets])));
		})
		.as_str()
		.xpect_contains("s3:GetObject")
		.xnot()
		.xpect_contains("s3:PutObject");
	}

	/// A stack declaring nothing the task reaches emits no task policy at all,
	/// rather than an empty (invalid) document or a wildcard one.
	#[beet_core::test]
	fn nothing_declared_grants_nothing() {
		build_json(&FargateBlock::default())
			.as_str()
			.xnot()
			.xpect_contains("\"aws_iam_role_policy\":")
			.xnot()
			.xpect_contains("dynamodb:");
	}

	/// A resource kind this compute cannot lower FAILS the deploy naming it and
	/// the compute, rather than silently shipping a task that cannot reach it.
	#[beet_core::test]
	fn unknown_grant_kind_fails_the_deploy() {
		let (stack, deployment, _dir) = ResolvedStack::default_local();
		let mut config = deployment.create_config(&stack);
		FargateBlock::default()
			.emit(
				&stack,
				None,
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
			.xpect_contains("fargate task");
	}

	/// The registry the deploy pushes its image into is the block's one storage
	/// layer entry; the service that pulls the image is not, since rolling the
	/// service onto already-published content is what the full apply *after* the
	/// push is for. The circuit breaker rides on that ordering: a task that still
	/// fails to boot now fails the deployment rather than crash-looping.
	#[beet_core::test]
	fn ecr_is_the_only_storage_target() {
		let block = FargateBlock::default();
		let (config, stack, _dir) = build_config(&block);
		config
			.layer_targets("storage")
			.unwrap()
			.to_vec()
			.xpect_eq(vec![format!(
				"aws_ecr_repository.{}",
				stack.resource_ident(block.build_label("ecr")).label()
			)]);
		config.to_json_string().as_str().xpect_contains(
			"\"deployment_circuit_breaker\":[{\"enable\":true,\"rollback\":true}]",
		);
	}

	#[beet_core::test]
	fn always_a_single_network_load_balancer() {
		// the lone load balancer is always an NLB, http-only or with ssh
		let json = build_json(&autoscaling_block());
		let json = json.as_str();
		json.xpect_contains("\"load_balancer_type\":\"network\"")
			.xpect_contains("\"port\":80")
			.xpect_contains("load_balancer_dns");
		// exactly one load balancer resource (no separate ssh lb anymore)
		json.matches("\"load_balancer_type\"").count().xpect_eq(1);
	}

	#[beet_core::test]
	fn allow_ssh_emits_ssh_listener_and_autoscaling() {
		let json = build_json(&autoscaling_block().with_allow_ssh(true));
		let json = json.as_str();
		xpect_autoscaling(json);
		json
			// ssh listens on 22 (no -p), forwarded to a TCP ssh target group
			.xpect_contains("\"port\":22")
			.xpect_contains("ssh-tg")
			.xpect_contains("BEET_SSH_PORT")
			// still one network load balancer, carrying ssh too
			.xpect_contains("\"load_balancer_type\":\"network\"");
		json.matches("\"load_balancer_type\"").count().xpect_eq(1);
	}

	#[beet_core::test]
	fn http_only_omits_ssh() {
		// the default is http-only: the NLB holds but no ssh infra
		let json = build_json(&autoscaling_block());
		let json = json.as_str();
		xpect_autoscaling(json);
		json.xnot()
			.xpect_contains("ssh-tg")
			.xnot()
			.xpect_contains("BEET_SSH_PORT")
			.xnot()
			.xpect_contains("\"port\":22");
	}

	#[beet_core::test]
	fn dns_emits_cert_validation_and_https_listener() {
		let json = build_json(
			&autoscaling_block()
				.with_dns(DnsProvider::cloudflare("dev.example.org")),
		);
		json.as_str()
			// ACM cert, DNS validated, and the 443 TLS listener
			.xpect_contains("aws_acm_certificate")
			.xpect_contains("aws_acm_certificate_validation")
			.xpect_contains("\"validation_method\":\"DNS\"")
			// a single-domain stack still emits the SAN set explicitly (empty), so a
			// later shrink to one domain is tracked instead of keeping a stale cert.
			.xpect_contains("\"subject_alternative_names\":[]")
			.xpect_contains("\"port\":443")
			.xpect_contains("\"protocol\":\"TLS\"")
			// the public record + validation record in the cloudflare zone
			.xpect_contains("cloudflare_dns_record")
			.xpect_contains("dev.example.org")
			.xpect_contains("zone123");
	}

	#[beet_core::test]
	fn proxied_dns_emits_proxied_record() {
		let json = build_json(&autoscaling_block().with_dns(
			DnsProvider::cloudflare("example.org").with_proxied(true),
		));
		// the record rides the edge
		json.as_str().xpect_contains("\"proxied\":true");
		// ACM validation records stay unproxied even on a proxied deploy
		json.matches("\"proxied\":false").count().xpect_eq(1);
	}

	#[beet_core::test]
	fn multiple_dns_emits_san_cert_and_record_each() {
		let json = build_json(
			&autoscaling_block()
				.with_dns(DnsProvider::cloudflare("example.org"))
				.with_dns(DnsProvider::cloudflare("www.example.org")),
		);
		json.as_str()
			// the second authority is a subject alternative name on one cert
			.xpect_contains("subject_alternative_names")
			.xpect_contains("www.example.org")
			.xpect_contains("example.org")
			// one cert, but a record + validation record per authority
			.xpect_contains("dns_example_org")
			.xpect_contains("dns_www_example_org");
		// exactly one ACM certificate resource for all authorities
		json.matches("\"aws_acm_certificate\"").count().xpect_eq(1);
	}

	#[beet_core::test]
	fn injects_beet_stage_env() {
		// the container must carry BEET_STAGE (set to the stack's stage) so the
		// deployed runtime reports the stage it is actually running in. Asserted
		// against a named stage, since the `dev` default renders to nothing.
		let (config, stack, _dir) =
			build_config_at(&autoscaling_block(), "prod");
		// container_definitions is a JSON string nested in the config, so the env
		// entry renders with escaped quotes (matching the BEET_SSH_PORT tests).
		config.to_json_string().xpect_contains(&format!(
			r#"{{\"name\":\"BEET_STAGE\",\"value\":\"{}\"}}"#,
			stack.stage()
		));
	}

	/// The task-definition env is rendered from the block's `BootstrapConfig`, so
	/// the names the deploy writes are the names the runtime parses: the platform
	/// bindings the block owns plus whatever the deploy declared.
	#[beet_core::test]
	fn renders_bootstrap_env() {
		let json = build_json(
			&FargateBlock::default()
				.with_allow_ssh(true)
				.with_container_port(9001)
				.with_bootstrap(BootstrapConfig {
					service_access: ServiceAccess::Remote,
					package: Some(
						StoreUri::parse("s3://beet--dev--app").unwrap(),
					),
					..default()
				}),
		);
		let json = json.as_str();
		json
			// the platform bindings the block merges in
			.xpect_contains(r#"\"name\":\"BEET_HOST\",\"value\":\"0.0.0.0\""#)
			.xpect_contains(r#"\"name\":\"BEET_PORT\",\"value\":\"9001\""#)
			.xpect_contains(r#"\"name\":\"BEET_SSH_PORT\",\"value\":\"22\""#)
			// the deploy-declared service config
			.xpect_contains(
				r#"\"name\":\"BEET_SERVICE_ACCESS\",\"value\":\"remote\""#,
			)
			// entry-store selection rides argv (the image CMD), never env, and the
			// one package bucket is the only store there is: no second bucket name
			// reaches the container.
			.xnot()
			.xpect_contains("BEET_PACKAGE")
			.xnot()
			.xpect_contains("BEET_ASSETS_BUCKET");
	}

	/// Boot selection rides the container `CMD` as a real JSON array, never
	/// the task definition's env.
	#[beet_core::test]
	fn splits_cmd_and_env_channels() {
		let block = FargateBlock::default().with_bootstrap(BootstrapConfig {
			package: Some(StoreUri::parse("s3://beet--dev--app").unwrap()),
			server: Some(ServerFilter::new("http,ssh")),
			stage: StageName::parse("staging").unwrap(),
			..default()
		});
		block
			.cmd_bootstrap()
			.to_cmd_json("/app", "")
			.unwrap()
			.xpect_eq(
				r#"["/app", "--package=s3://beet--dev--app", "--server=http,ssh"]"#,
			);
		build_json(&block)
			.as_str()
			.xnot()
			.xpect_contains("--server=http,ssh");
	}
}
