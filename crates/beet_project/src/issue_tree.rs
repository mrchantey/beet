//! [`IssueTree`]: every issue of a project, which answers each one's
//! [`IssueState`], how far along it is and what blocks it.
use crate::prelude::*;
use std::collections::VecDeque;

/// Every issue beneath one folder, linked by the folders they sit in and the
/// paths they name, and what is wrong with each.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_project::prelude::*;
/// let tree = IssueTree::new(&fwd_path!("contest"), [
/// 	IssueDocument::new(fwd_path!("contest/index.md"), default()),
/// 	IssueDocument::new(fwd_path!("contest/entries.md"), Issue {
/// 		assignee: DocPath::parse("actors/ada.md").ok(),
/// 		..default()
/// 	}),
/// 	IssueDocument::new(fwd_path!("contest/judging.md"), Issue {
/// 		awaits_issues: vec![DocPath::parse("./entries.md").unwrap()],
/// 		..default()
/// 	}),
/// ]);
/// let judging = tree.get(&fwd_path!("contest/judging.md")).unwrap();
/// judging.state().xpect_eq(IssueState::Blocked);
/// judging.blockers()[0].to_string().xpect_eq(
/// 	"waits on contest/entries.md, which is assigned"
/// );
/// ```
#[derive(Debug, Default, Clone)]
pub struct IssueTree {
	/// In path order.
	nodes: Vec<Node>,
}

/// One document beneath a project's issues, as it was read, what an
/// [`IssueTree`] is built from.
#[derive(Debug, Clone, PartialEq, Eq, SetWith)]
pub struct IssueDocument {
	/// Its path in the package.
	pub path: FwdPath,
	/// Its title, where it declares one that reads.
	#[set_with(unwrap_option, into)]
	pub title: Option<SmolStr>,
	/// Its description, where it declares one that reads.
	#[set_with(unwrap_option, into)]
	pub description: Option<SmolStr>,
	/// Whether it is a draft, ie its author is still writing it.
	pub draft: bool,
	/// The issue it declares, `None` where it declares none that reads.
	#[set_with(unwrap_option)]
	pub issue: Option<Issue>,
	/// What reading it found wrong.
	pub faults: Vec<IssueFault>,
}

impl IssueDocument {
	/// The document at `path` declaring `issue`.
	pub fn new(path: FwdPath, issue: Issue) -> Self {
		Self {
			issue: Some(issue),
			..Self::empty(path)
		}
	}

	/// The document at `path` declaring no issue.
	pub fn empty(path: FwdPath) -> Self {
		Self {
			path,
			title: None,
			description: None,
			draft: false,
			issue: None,
			faults: Vec::new(),
		}
	}

	/// The document at `path`, which does not read for `reason`.
	pub fn unread(path: FwdPath, reason: impl Into<SmolStr>) -> Self {
		Self::empty(path).with_faults(vec![IssueFault::Unread {
			reason: reason.into(),
		}])
	}
}

/// Where an issue stands, worked out from the tree and never written. An
/// issue is in the first of these that fits, in this order, the crate's
/// README saying when each does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
pub enum IssueState {
	/// Its file has a mistake in it.
	Broken,
	/// It has an outcome.
	Done,
	/// It, or an issue above it, is a draft.
	Draft,
	/// It awaits an actor's review.
	ToReview,
	/// Something it, or an issue above it, waits on is not completed, or an
	/// issue above it awaits a review.
	Blocked,
	/// It has children and every one is done.
	ToVerify,
	/// It has children still open.
	InProgress,
	/// It has an assignee.
	Assigned,
	/// Anybody able may take it.
	Ready,
}

impl IssueState {
	/// Every state, in the order they are tried.
	pub const ALL: [Self; 9] = [
		Self::Broken,
		Self::Done,
		Self::Draft,
		Self::ToReview,
		Self::Blocked,
		Self::ToVerify,
		Self::InProgress,
		Self::Assigned,
		Self::Ready,
	];
}

impl core::fmt::Display for IssueState {
	fn fmt(&self, fmt: &mut core::fmt::Formatter) -> core::fmt::Result {
		fmt.write_str(match self {
			Self::Broken => "Broken",
			Self::Done => "Done",
			Self::Draft => "Draft",
			Self::ToReview => "To review",
			Self::Blocked => "Blocked",
			Self::ToVerify => "To verify",
			Self::InProgress => "In progress",
			Self::Assigned => "Assigned",
			Self::Ready => "Ready",
		})
	}
}

/// How far along an issue is, by the leaves beneath it, ie the issues with no
/// children of their own.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct IssueProgress {
	/// The leaves that are done.
	pub done: usize,
	/// All of them but the drafts.
	pub total: usize,
	/// The leaves that are drafts.
	pub drafts: usize,
}

/// Written as `3 of 5 done, 2 drafts`, either part left out where it counts
/// nothing.
impl core::fmt::Display for IssueProgress {
	fn fmt(&self, fmt: &mut core::fmt::Formatter) -> core::fmt::Result {
		let Self {
			done,
			total,
			drafts,
		} = self;
		if *total > 0 {
			write!(fmt, "{done} of {total} done")?;
		}
		if *total > 0 && *drafts > 0 {
			fmt.write_str(", ")?;
		}
		match drafts {
			0 => Ok(()),
			1 => fmt.write_str("1 draft"),
			drafts => write!(fmt, "{drafts} drafts"),
		}
	}
}

/// One reason an issue cannot go ahead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueBlocker<'a> {
	/// An issue waited on is not completed.
	Wait {
		/// The issue waited on.
		wait: IssueNode<'a>,
		/// The issue whose wait it is: the one blocked, or one above it.
		holder: IssueNode<'a>,
		/// Whether the wait is an issue's above.
		inherited: bool,
	},
	/// An issue above it awaits a review.
	Review(IssueNode<'a>),
	/// An issue above it is broken.
	Broken(IssueNode<'a>),
}

impl core::fmt::Display for IssueBlocker<'_> {
	fn fmt(&self, fmt: &mut core::fmt::Formatter) -> core::fmt::Result {
		let (wait, holder, inherited) = match self {
			Self::Broken(above) => {
				return write!(
					fmt,
					"is beneath {}, which is broken",
					above.path()
				);
			}
			Self::Review(above) => {
				return write!(
					fmt,
					"is beneath {}, which awaits a review",
					above.path()
				);
			}
			Self::Wait {
				wait,
				holder,
				inherited,
			} => (wait, holder, inherited),
		};
		write!(fmt, "waits on {}", wait.path())?;
		if *inherited {
			write!(fmt, ", as {} does", holder.path())?;
		}
		// one dropped or taken over never clears by itself, so says which
		match (wait.state(), wait.outcome(), wait.successor()) {
			(IssueState::Done, Some(outcome), Some(successor)) => {
				write!(fmt, ", which is {outcome} by {}", successor.path())
			}
			(IssueState::Done, Some(outcome), None) => {
				write!(fmt, ", which is {outcome}")
			}
			(state, ..) => write!(
				fmt,
				", which is {}",
				state.to_string().to_ascii_lowercase()
			),
		}
	}
}

/// One issue of an [`IssueTree`], which it asks about those around it.
#[derive(Clone, Copy)]
pub struct IssueNode<'a> {
	tree: &'a IssueTree,
	index: usize,
}

/// Two are equal where they are the same issue of the same tree.
impl PartialEq for IssueNode<'_> {
	fn eq(&self, other: &Self) -> bool {
		core::ptr::eq(self.tree, other.tree) && self.index == other.index
	}
}

impl Eq for IssueNode<'_> {}

impl core::fmt::Debug for IssueNode<'_> {
	fn fmt(&self, fmt: &mut core::fmt::Formatter) -> core::fmt::Result {
		write!(fmt, "IssueNode({})", self.path())
	}
}

impl<'a> IssueNode<'a> {
	fn node(&self) -> &'a Node { &self.tree.nodes[self.index] }

	/// The issues at `indices`.
	fn nodes(
		&self,
		indices: &'a [usize],
	) -> impl 'a + DoubleEndedIterator<Item = IssueNode<'a>> + use<'a> {
		let tree = self.tree;
		indices.iter().map(move |&index| IssueNode { tree, index })
	}

	/// Its document's path.
	pub fn path(&self) -> &'a FwdPath { &self.node().document.path }

	/// Its place in the tree: its path less its extension and a trailing
	/// `index`, so an issue keeps it as it gains its first child.
	pub fn route(&self) -> &'a FwdPath { &self.node().route }

	/// Its document's title, its [`route`](Self::route) where none reads.
	pub fn title(&self) -> &'a str {
		match &self.node().document.title {
			Some(title) => title,
			None => self.route().as_str(),
		}
	}

	/// Its document's description.
	pub fn description(&self) -> Option<&'a str> {
		self.node().document.description.as_deref()
	}

	/// Whether its own document is a draft, whatever is above it.
	pub fn is_draft(&self) -> bool { self.node().document.draft }

	/// The document of the actor holding it, package absolute.
	pub fn assignee(&self) -> Option<&'a FwdPath> {
		self.node().assignee.as_ref()
	}

	/// The documents of the actors whose review it awaits, package absolute.
	pub fn awaits_review(&self) -> &'a [FwdPath] { &self.node().awaits_review }

	/// The documents of the actors who reviewed it and said yes.
	pub fn reviewed_by(&self) -> &'a [FwdPath] { &self.node().reviewed_by }

	/// Whether it is waiting on the actor at `actor`, as the one holding it or
	/// one [to review](IssueState::ToReview) it.
	pub fn is_for(&self, actor: &FwdPath) -> bool {
		self.assignee() == Some(actor)
			|| (self.awaits_review().contains(actor)
				&& self.state() == IssueState::ToReview)
	}

	/// How it ended, `None` while it is open.
	pub fn outcome(&self) -> Option<&'a IssueOutcome> {
		self.node().document.issue.as_ref()?.outcome.as_ref()
	}

	/// The issue that took over from it.
	pub fn successor(&self) -> Option<IssueNode<'a>> {
		self.node().successor.map(|index| Self { index, ..*self })
	}

	/// What is wrong with it.
	pub fn faults(&self) -> &'a [IssueFault] { &self.node().document.faults }

	/// The issues it waits on itself, completed or not.
	pub fn waits(&self) -> impl 'a + Iterator<Item = IssueNode<'a>> + use<'a> {
		self.nodes(&self.node().waits)
	}

	/// The issues waiting on it themselves, whether or not it is completed, in
	/// path order.
	pub fn waiters(
		&self,
	) -> impl 'a + Iterator<Item = IssueNode<'a>> + use<'a> {
		let index = self.index;
		self.tree
			.iter()
			.filter(move |waiter| waiter.node().waits.contains(&index))
	}

	/// The issue of its folder.
	pub fn parent(&self) -> Option<IssueNode<'a>> {
		self.node().parent.map(|index| Self { index, ..*self })
	}

	/// The issues it is directly above, in path order.
	pub fn children(
		&self,
	) -> impl 'a + Iterator<Item = IssueNode<'a>> + use<'a> {
		self.nodes(&self.node().children)
	}

	/// The issues it is beneath, nearest first.
	pub fn above(&self) -> impl 'a + Iterator<Item = IssueNode<'a>> + use<'a> {
		core::iter::successors(self.parent(), IssueNode::parent)
	}

	/// Every issue beneath it, each followed by those beneath that.
	pub fn beneath(
		&self,
	) -> impl 'a + Iterator<Item = IssueNode<'a>> + use<'a> {
		let mut stack: Vec<_> =
			self.nodes(&self.node().children).rev().collect();
		core::iter::from_fn(move || {
			let next = stack.pop()?;
			stack.extend(next.nodes(&next.node().children).rev());
			Some(next)
		})
	}

	/// Whether it has no children.
	pub fn is_leaf(&self) -> bool { self.node().children.is_empty() }

	/// Whether it has a fault.
	pub fn is_broken(&self) -> bool { !self.faults().is_empty() }

	/// Whether it ended, however it did.
	pub fn is_done(&self) -> bool {
		!self.is_broken() && self.outcome().is_some()
	}

	/// Whether what it asked for was done, which alone ends a wait on it.
	pub fn is_completed(&self) -> bool {
		self.is_done()
			&& matches!(self.outcome(), Some(IssueOutcome::Completed))
	}

	/// Where it stands.
	pub fn state(&self) -> IssueState {
		if self.is_broken() {
			IssueState::Broken
		} else if self.is_done() {
			IssueState::Done
		} else if self.is_draft() || self.above().any(|above| above.is_draft())
		{
			IssueState::Draft
		} else if !self.awaits_review().is_empty() {
			IssueState::ToReview
		} else if !self.blockers().is_empty() {
			IssueState::Blocked
		} else if !self.is_leaf() {
			match self.children().all(|child| child.is_done()) {
				true => IssueState::ToVerify,
				false => IssueState::InProgress,
			}
		} else if self.assignee().is_some() {
			IssueState::Assigned
		} else {
			IssueState::Ready
		}
	}

	/// Each reason it cannot go ahead but a review of its own, its own waits
	/// first, then what holds up each issue above it. Empty where nothing
	/// does.
	pub fn blockers(&self) -> Vec<IssueBlocker<'a>> {
		core::iter::once(*self)
			.chain(self.above())
			.flat_map(|holder| {
				let inherited = holder != *self;
				(inherited && holder.is_broken())
					.then_some(IssueBlocker::Broken(holder))
					.into_iter()
					.chain(
						(inherited && !holder.awaits_review().is_empty())
							.then_some(IssueBlocker::Review(holder)),
					)
					.chain(
						holder.waits().filter(|wait| !wait.is_completed()).map(
							move |wait| IssueBlocker::Wait {
								wait,
								holder,
								inherited,
							},
						),
					)
			})
			.collect()
	}

	/// How far along the work beneath it is.
	pub fn progress(&self) -> IssueProgress {
		self.beneath().filter(IssueNode::is_leaf).fold(
			default(),
			|mut progress: IssueProgress, leaf| {
				match leaf.state() {
					IssueState::Draft => progress.drafts += 1,
					IssueState::Done => {
						progress.done += 1;
						progress.total += 1;
					}
					_ => progress.total += 1,
				}
				progress
			},
		)
	}
}

impl IssueTree {
	/// The tree of `documents` beneath the folder `root`, whose own issue is
	/// its top. A document elsewhere is left out.
	pub fn new(
		root: &FwdPath,
		documents: impl IntoIterator<Item = IssueDocument>,
	) -> Self {
		let mut nodes = documents
			.into_iter()
			.filter(|document| document.path.strip_prefix(root).is_some())
			.map(Node::new)
			.collect::<Vec<_>>();
		nodes.sort_by(|left, right| {
			left.document.path.cmp(&right.document.path)
		});
		let mut tree = Self { nodes };
		tree.link_folders(root);
		tree.link_references();
		tree.check_waits();
		tree.check_reviews();
		tree.check_outcomes();
		tree
	}

	/// The issue whose document is at `path`.
	pub fn get(&self, path: &FwdPath) -> Option<IssueNode<'_>> {
		self.nodes
			.binary_search_by(|node| node.document.path.cmp(path))
			.ok()
			.map(|index| self.at(index))
	}

	/// Every issue, each followed by those beneath it.
	pub fn iter(&self) -> impl Iterator<Item = IssueNode<'_>> {
		self.all()
			.filter(|issue| issue.parent().is_none())
			.flat_map(|top| core::iter::once(top).chain(top.beneath()))
	}

	/// Every issue in path order.
	fn all(&self) -> impl Iterator<Item = IssueNode<'_>> {
		(0..self.nodes.len()).map(|index| self.at(index))
	}

	fn at(&self, index: usize) -> IssueNode<'_> {
		IssueNode { tree: self, index }
	}

	/// Give each issue its parent, refusing a route two files claim and a
	/// folder with no issue.
	fn link_folders(&mut self, root: &FwdPath) {
		let mut claims = HashMap::<FwdPath, Vec<usize>>::default();
		for (index, node) in self.nodes.iter().enumerate() {
			claims.entry(node.route.clone()).or_default().push(index);
		}
		for index in 0..self.nodes.len() {
			let route = self.nodes[index].route.clone();
			let others = claims[&route]
				.iter()
				.filter(|&&other| other != index)
				.map(|&other| self.nodes[other].document.path.clone())
				.collect::<Vec<_>>();
			if !others.is_empty() {
				self.fault(index, IssueFault::SharedRoute {
					route: route.clone(),
					others,
				});
			}
			if route == *root {
				continue;
			}
			// one whose folder has no issue is still shown, beneath the
			// nearest above it that has
			let mut folder = route.parent();
			if let Some(folder) = &folder
				&& !claims.contains_key(folder)
			{
				self.fault(index, IssueFault::NoParent {
					folder: folder.clone(),
				});
			}
			while let Some(above) = folder {
				if let Some(parents) = claims.get(&above) {
					self.nodes[index].parent = Some(parents[0]);
					self.nodes[parents[0]].children.push(index);
					break;
				}
				folder = (above != *root).then(|| above.parent()).flatten();
			}
		}
	}

	/// Resolve every path the issues hold.
	fn link_references(&mut self) {
		for index in 0..self.nodes.len() {
			let Some(issue) = self.nodes[index].document.issue.clone() else {
				if self.nodes[index].document.faults.is_empty() {
					self.fault(index, IssueFault::NoIssue);
				}
				continue;
			};
			// each is read whatever is wrong with another, so one mistake
			// hides none
			if let Some(IssueOutcome::Superseded(successor)) = &issue.outcome {
				self.nodes[index].successor =
					self.link(index, "outcome", successor);
			}
			if let Some(assignee) = &issue.assignee {
				self.nodes[index].assignee =
					self.resolve(index, "assignee", assignee);
			}
			for wait in &issue.awaits_issues {
				let wait = self.link(index, "awaits_issues", wait);
				self.nodes[index].waits.extend(wait);
			}
			for reviewer in &issue.awaits_review {
				let reviewer = self.resolve(index, "awaits_review", reviewer);
				self.nodes[index].awaits_review.extend(reviewer);
			}
			for reviewer in &issue.reviewed_by {
				let reviewer = self.resolve(index, "reviewed_by", reviewer);
				self.nodes[index].reviewed_by.extend(reviewer);
			}
		}
	}

	/// The path `reference` names in the issue at `index`, `None` for a
	/// mistake, which is its fault.
	fn resolve(
		&mut self,
		index: usize,
		field: &'static str,
		reference: &DocPath,
	) -> Option<FwdPath> {
		match reference.resolve(&self.nodes[index].document.path) {
			Ok(named) => Some(named),
			Err(_) => {
				self.fault(index, IssueFault::OutsidePackage {
					field,
					reference: reference.clone(),
				});
				None
			}
		}
	}

	/// The one issue `reference` names in the issue at `index`, its extension
	/// written or not, `None` for a mistake, which is its fault.
	fn link(
		&mut self,
		index: usize,
		field: &'static str,
		reference: &DocPath,
	) -> Option<usize> {
		let named = self.resolve(index, field, reference)?;
		let find = |matches: &dyn Fn(&Node) -> bool| {
			(0..self.nodes.len())
				.filter(|&other| matches(&self.nodes[other]))
				.collect::<Vec<_>>()
		};
		let mut found = find(&|node| node.document.path == named);
		if found.is_empty() {
			found = find(&|node| {
				node.document.path.clone().with_extension("") == named
			});
		}
		let path = |&other: &usize| self.nodes[other].document.path.clone();
		let fault = match found.as_slice() {
			[found] => return Some(*found),
			[] => {
				let route = Node::route_of(&named);
				IssueFault::NoSuchIssue {
					field,
					reference: reference.clone(),
					moved: find(&|node| node.route == route).first().map(path),
					named,
				}
			}
			found => IssueFault::AmbiguousPath {
				field,
				reference: reference.clone(),
				found: found.iter().map(path).collect(),
			},
		};
		self.fault(index, fault);
		None
	}

	/// Refuse a wait nothing could ever meet, ie one on what cannot be done
	/// before this starts.
	fn check_waits(&mut self) {
		let faults = self
			.all()
			.flat_map(|issue| issue.waits().map(move |wait| (issue, wait)))
			.filter_map(|(issue, wait)| {
				let path = wait.path().clone();
				let fault = if wait == issue {
					IssueFault::WaitsOnItself
				} else if issue.above().any(|above| above == wait) {
					IssueFault::WaitsAbove { wait: path }
				} else if wait.above().any(|above| above == issue) {
					IssueFault::WaitsBeneath { wait: path }
				} else {
					let through = self.waits_back(issue, wait)?;
					IssueFault::WaitsInCircle {
						wait: path,
						through: through
							.into_iter()
							.map(|index| self.at(index).path().clone())
							.collect(),
					}
				};
				Some((issue.index, fault))
			})
			.collect::<Vec<_>>();
		self.add_faults(faults);
	}

	/// The issues whose waits keep `wait` from being done before `issue`
	/// starts, `None` where none do.
	///
	/// An issue starts once what is above it has and what it waits on is
	/// done, and is done once it has started and everything beneath it is
	/// done.
	fn waits_back(
		&self,
		issue: IssueNode,
		wait: IssueNode,
	) -> Option<Vec<usize>> {
		#[derive(Clone, Copy, PartialEq, Eq, Hash)]
		enum Step {
			Start(usize),
			Finish(usize),
		}
		let mut steps =
			VecDeque::from([(Step::Finish(wait.index), Vec::new())]);
		let mut seen = HashSet::<Step>::default();
		while let Some((step, through)) = steps.pop_front() {
			if step == Step::Start(issue.index) {
				return Some(through);
			}
			if !seen.insert(step) {
				continue;
			}
			match step {
				Step::Finish(index) => {
					steps.push_back((Step::Start(index), through.clone()));
					steps.extend(
						self.nodes[index].children.iter().map(|&child| {
							(Step::Finish(child), through.clone())
						}),
					);
				}
				Step::Start(index) => {
					let node = &self.nodes[index];
					steps.extend(
						node.parent.map(|parent| {
							(Step::Start(parent), through.clone())
						}),
					);
					let mut through = through;
					through.push(index);
					steps.extend(
						node.waits.iter().map(|&other| {
							(Step::Finish(other), through.clone())
						}),
					);
				}
			}
		}
		None
	}

	/// Refuse a review awaited of an actor who gave it, and an issue completed
	/// without one it asked for.
	fn check_reviews(&mut self) {
		let faults = self
			.all()
			.flat_map(|issue| {
				issue
					.awaits_review()
					.iter()
					.map(move |reviewer| (issue, reviewer))
			})
			.filter_map(|(issue, reviewer)| {
				let reviewer = reviewer.clone();
				let fault = if issue.reviewed_by().contains(&reviewer) {
					IssueFault::ReviewedAndAwaited { reviewer }
				} else if issue.outcome() == Some(&IssueOutcome::Completed) {
					IssueFault::CompletedUnreviewed { reviewer }
				} else {
					return None;
				};
				Some((issue.index, fault))
			})
			.collect();
		self.add_faults(faults);
	}

	/// Refuse an ended issue holding an open one, and one whose successors
	/// lead back to it.
	fn check_outcomes(&mut self) {
		let mut faults = Vec::new();
		for issue in self.all() {
			let Some(outcome) = issue.outcome() else {
				continue;
			};
			faults.extend(
				issue
					.children()
					.filter(|child| {
						!child.is_broken() && child.outcome().is_none()
					})
					.map(|child| {
						(issue.index, IssueFault::EndedOverOpen {
							outcome: outcome.clone(),
							child: child.path().clone(),
						})
					}),
			);
			let mut through = Vec::new();
			let mut after = issue.successor();
			while let Some(successor) = after
				&& successor != issue
				&& !through.contains(successor.path())
			{
				through.push(successor.path().clone());
				after = successor.successor();
			}
			if after == Some(issue) {
				faults.push((issue.index, IssueFault::SupersededByItself {
					through,
				}));
			}
		}
		self.add_faults(faults);
	}

	fn add_faults(&mut self, faults: Vec<(usize, IssueFault)>) {
		for (index, fault) in faults {
			self.fault(index, fault);
		}
	}

	fn fault(&mut self, index: usize, fault: IssueFault) {
		self.nodes[index].document.faults.push(fault);
	}
}

/// One issue as the tree holds it, those it is linked to by index.
#[derive(Debug, Clone)]
struct Node {
	/// Its document, what the tree found wrong added to its faults.
	document: IssueDocument,
	route: FwdPath,
	parent: Option<usize>,
	children: Vec<usize>,
	waits: Vec<usize>,
	successor: Option<usize>,
	assignee: Option<FwdPath>,
	awaits_review: Vec<FwdPath>,
	reviewed_by: Vec<FwdPath>,
}

impl Node {
	fn new(document: IssueDocument) -> Self {
		Self {
			route: Self::route_of(&document.path),
			document,
			parent: None,
			children: Vec::new(),
			waits: Vec::new(),
			successor: None,
			assignee: None,
			awaits_review: Vec::new(),
			reviewed_by: Vec::new(),
		}
	}

	/// The place of the document at `path`, see [`IssueNode::route`].
	fn route_of(path: &FwdPath) -> FwdPath {
		match path.file_stem() {
			Some("index") => path.parent().unwrap_or_default(),
			_ => path.clone().with_extension(""),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn path(text: &str) -> DocPath { DocPath::parse(text).unwrap() }

	/// An issue nobody has, waiting on nothing.
	fn open() -> Issue { default() }

	fn held() -> Issue {
		Issue {
			assignee: Some(path("actors/ada.md")),
			..default()
		}
	}

	fn waiting(waits: &[&str]) -> Issue {
		Issue {
			awaits_issues: waits.iter().map(|wait| path(wait)).collect(),
			..default()
		}
	}

	/// An issue Ada has, awaiting the review of each of `awaits`, and given
	/// that of each of `reviewed`.
	fn reviewing(awaits: &[&str], reviewed: &[&str]) -> Issue {
		Issue {
			awaits_review: awaits.iter().map(|actor| path(actor)).collect(),
			reviewed_by: reviewed.iter().map(|actor| path(actor)).collect(),
			..held()
		}
	}

	fn ended(outcome: IssueOutcome) -> Issue {
		Issue {
			outcome: Some(outcome),
			..default()
		}
	}

	fn completed() -> Issue { ended(IssueOutcome::Completed) }

	fn canceled() -> Issue { ended(IssueOutcome::Canceled) }

	fn rejected() -> Issue { ended(IssueOutcome::Rejected) }

	fn superseded(by: &str) -> Issue {
		ended(IssueOutcome::Superseded(path(by)))
	}

	/// The document at `name` beneath `issues/`, its extension left off.
	fn document(name: &str, issue: Issue) -> IssueDocument {
		IssueDocument::new(file(name), issue)
	}

	fn draft(name: &str, issue: Issue) -> IssueDocument {
		document(name, issue).with_draft(true)
	}

	fn file(name: &str) -> FwdPath {
		FwdPath::new(format!("issues/{name}.md")).unwrap()
	}

	/// A project holding a root and `documents`.
	fn tree(documents: impl IntoIterator<Item = IssueDocument>) -> IssueTree {
		IssueTree::new(
			&fwd_path!("issues"),
			core::iter::once(document("index", open())).chain(documents),
		)
	}

	/// [`tree`], each issue by its name.
	fn issues<const N: usize>(issues: [(&str, Issue); N]) -> IssueTree {
		tree(issues.map(|(name, issue)| document(name, issue)))
	}

	impl IssueTree {
		fn named(&self, name: &str) -> IssueNode<'_> {
			self.get(&file(name)).unwrap()
		}

		fn state(&self, name: &str) -> IssueState { self.named(name).state() }

		fn blockers(&self, name: &str) -> Vec<String> {
			self.named(name)
				.blockers()
				.iter()
				.map(ToString::to_string)
				.collect()
		}

		/// What is wrong with the issue `name`, a line for each.
		fn faults(&self, name: &str) -> String {
			self.named(name)
				.faults()
				.iter()
				.map(ToString::to_string)
				.collect::<Vec<_>>()
				.join("\n")
		}

		fn is_sound(&self) -> bool {
			!self.iter().any(|issue| issue.is_broken())
		}
	}

	// -- states --

	#[beet_core::test]
	fn tells_each_state() {
		let tree = tree([
			document("ready", open()),
			document("assigned", held()),
			draft("draft", reviewing(&["actors/bo.md"], &[])),
			document("review", reviewing(&["actors/bo.md"], &[])),
			document("reviewed", reviewing(&[], &["actors/bo.md"])),
			document("blocked", waiting(&["./ready.md"])),
			document("done", completed()),
			document("unblocked", waiting(&["./done.md"])),
			document("verify/index", held()),
			document("verify/only", canceled()),
		]);
		tree.is_sound().xpect_true();
		tree.iter()
			.map(|issue| (issue.route().as_str(), issue.state()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("issues", IssueState::InProgress),
				("issues/assigned", IssueState::Assigned),
				("issues/blocked", IssueState::Blocked),
				("issues/done", IssueState::Done),
				("issues/draft", IssueState::Draft),
				("issues/ready", IssueState::Ready),
				("issues/review", IssueState::ToReview),
				("issues/reviewed", IssueState::Assigned),
				("issues/unblocked", IssueState::Ready),
				("issues/verify", IssueState::ToVerify),
				("issues/verify/only", IssueState::Done),
			]);
	}

	/// It is asked for before the waits are over, and holds up what is beneath
	/// without asking for a review of each.
	#[beet_core::test]
	fn a_review_comes_before_the_work() {
		let waiting = Issue {
			awaits_issues: vec![path("../ready.md")],
			..reviewing(&["actors/bo.md", "actors/cy.md"], &["actors/di.md"])
		};
		let tree = tree([
			document("review/index", waiting),
			document("review/leaf", held()),
			document("review/done", completed()),
			document("ready", open()),
			document("after", self::waiting(&["./rejected.md"])),
			document("rejected", rejected()),
			document("kept", Issue {
				outcome: Some(IssueOutcome::Rejected),
				..reviewing(&["actors/bo.md"], &[])
			}),
		]);
		tree.is_sound().xpect_true();
		tree.state("review/index").xpect_eq(IssueState::ToReview);
		tree.state("review/leaf").xpect_eq(IssueState::Blocked);
		tree.blockers("review/leaf").xpect_eq(vec![
			"is beneath issues/review/index.md, which awaits a review"
				.to_string(),
			"waits on issues/ready.md, as issues/review/index.md does, which is ready".into(),
		]);
		tree.state("review/done").xpect_eq(IssueState::Done);
		let review = tree.named("review/index");
		["ada", "bo", "cy", "di"]
			.map(|name| {
				review
					.is_for(&FwdPath::new(format!("actors/{name}.md")).unwrap())
			})
			.xpect_eq([true, true, true, false]);
		// one ended is for nobody to review, and rejecting it ends no wait
		tree.state("kept").xpect_eq(IssueState::Done);
		tree.named("kept")
			.is_for(&fwd_path!("actors/bo.md"))
			.xpect_false();
		tree.blockers("after").xpect_eq(vec![
			"waits on issues/rejected.md, which is rejected".to_string(),
		]);
	}

	#[beet_core::test]
	fn a_review_is_given_once_and_before_the_end() {
		let tree = issues([
			("twice", reviewing(&["actors/bo.md"], &["../actors/bo.md"])),
			("early", Issue {
				outcome: Some(IssueOutcome::Completed),
				..reviewing(&["actors/bo.md"], &["actors/cy.md"])
			}),
			("outside", reviewing(&["../../bo.md"], &["../../cy.md"])),
		]);
		tree.faults("twice").xpect_eq(
			"names actors/bo.md in both `awaits_review` and `reviewed_by`, and a review given is in `reviewed_by` alone",
		);
		tree.faults("early").xpect_eq(
			"is completed while it awaits the review of actors/bo.md",
		);
		tree.faults("outside").xpect_eq(
			"`awaits_review` names `../../bo.md`, which climbs out of the project\n\
			 `reviewed_by` names `../../cy.md`, which climbs out of the project",
		);
	}

	#[beet_core::test]
	fn a_draft_or_a_wait_reaches_what_is_beneath() {
		let tree = tree([
			draft("draft/index", open()),
			document("draft/leaf", open()),
			document("draft/done", completed()),
			document("held/index", waiting(&["../ready"])),
			document("held/leaf", held()),
			document("ready", open()),
		]);
		tree.state("draft/leaf").xpect_eq(IssueState::Draft);
		tree.state("draft/done").xpect_eq(IssueState::Done);
		tree.state("held/leaf").xpect_eq(IssueState::Blocked);
		tree.blockers("held/leaf").xpect_eq(vec![
			"waits on issues/ready.md, as issues/held/index.md does, which is ready".to_string(),
		]);
	}

	/// What was dropped or taken over never clears by itself, so whoever
	/// waits on it has to be told.
	#[beet_core::test]
	fn a_wait_on_what_was_dropped_stays_blocked() {
		let tree = issues([
			("canceled", canceled()),
			("old", superseded("./new.md")),
			("new", completed()),
			(
				"waiting",
				waiting(&["./canceled.md", "./old.md", "./new.md"]),
			),
		]);
		tree.state("waiting").xpect_eq(IssueState::Blocked);
		tree.blockers("waiting").xpect_eq(vec![
			"waits on issues/canceled.md, which is canceled".to_string(),
			"waits on issues/old.md, which is superseded by issues/new.md"
				.to_string(),
		]);
	}

	#[beet_core::test]
	fn nothing_near_a_broken_issue_is_ready() {
		let tree = tree([
			IssueDocument::unread(
				file("a/index"),
				"`Issue` has no field `nope`",
			),
			document("a/b", open()),
			document("c", waiting(&["./a/index.md"])),
		]);
		tree.state("a/index").xpect_eq(IssueState::Broken);
		tree.state("a/b").xpect_eq(IssueState::Blocked);
		tree.state("c").xpect_eq(IssueState::Blocked);
		tree.blockers("a/b").xpect_eq(vec![
			"is beneath issues/a/index.md, which is broken".to_string(),
		]);
		tree.blockers("c").xpect_eq(vec![
			"waits on issues/a/index.md, which is broken".to_string(),
		]);
	}

	// -- progress --

	#[beet_core::test]
	fn progress_counts_leaves_and_leaves_drafts_out() {
		let tree = tree([
			document("one", completed()),
			document("two", open()),
			draft("three", open()),
			document("four/index", open()),
			document("four/a", completed()),
			document("four/b", open()),
		]);
		tree.named("index").progress().xpect_eq(IssueProgress {
			done: 2,
			total: 4,
			drafts: 1,
		});
	}

	#[beet_core::test]
	fn progress_reads_as_a_phrase() {
		for (done, total, drafts, expected) in [
			(0, 0, 1, "1 draft"),
			(1, 2, 0, "1 of 2 done"),
			(0, 1, 2, "0 of 1 done, 2 drafts"),
		] {
			IssueProgress {
				done,
				total,
				drafts,
			}
			.to_string()
			.xpect_eq(expected);
		}
	}

	// -- faults --

	#[beet_core::test]
	fn refuses_a_path_that_names_nothing() {
		issues([("a", waiting(&["./gone.md"]))])
			.faults("a")
			.xpect_eq(
				"`awaits_issues` names `./gone.md`, and there is no issue issues/gone.md",
			);
		issues([("a", waiting(&["../../b.md"]))])
			.faults("a")
			.xpect_contains("climbs out of the project");
		// an actor is no issue
		issues([("a", waiting(&["actors/ada.md"]))])
			.faults("a")
			.xpect_contains("there is no issue actors/ada.md");
		issues([("a", superseded("./gone.md"))])
			.faults("a")
			.xpect_contains("`outcome` names `./gone.md`");
		issues([("a", Issue {
			assignee: Some(path("../../ada.md")),
			..default()
		})])
		.faults("a")
		.xpect_contains("`assignee` names `../../ada.md`, which climbs out");
	}

	#[beet_core::test]
	fn says_where_a_promoted_issue_went() {
		issues([("a", waiting(&["./b.md"])), ("b/index", open())])
			.faults("a")
			.xpect_contains("though issues/b/index.md is there");
	}

	#[beet_core::test]
	fn refuses_an_ambiguous_path() {
		tree([
			document("a", waiting(&["./b"])),
			document("b", open()),
			IssueDocument::new(fwd_path!("issues/b.mdx"), open()),
		])
		.faults("a")
		.xpect_contains("ambiguous between issues/b.md and issues/b.mdx");
	}

	#[beet_core::test]
	fn refuses_two_files_at_one_route() {
		let tree = issues([("b", open()), ("b/index", open())]);
		tree.faults("b")
			.xpect_eq("claims the route `issues/b`, as issues/b/index.md does");
		tree.faults("b/index").xpect_contains("as issues/b.md does");
	}

	/// One in a folder with no issue is shown all the same, beneath the
	/// nearest above it.
	#[beet_core::test]
	fn refuses_a_folder_with_no_issue() {
		let tree = issues([("b/c", open())]);
		tree.faults("b/c").xpect_eq(
			"has no parent, its folder holding no `issues/b/index.md`",
		);
		tree.iter().count().xpect_eq(2);
		tree.named("b/c")
			.parent()
			.xpect_eq(Some(tree.named("index")));
		// a root with no issue has none to be beneath
		let rootless = IssueTree::new(&fwd_path!("issues"), [
			document("a", open()),
			IssueDocument::new(fwd_path!("actors/ada.md"), open()),
		]);
		rootless.faults("a").xpect_contains("`issues/index.md`");
		rootless.iter().count().xpect_eq(1);
	}

	#[beet_core::test]
	fn refuses_a_file_declaring_no_issue() {
		tree([IssueDocument::empty(file("a"))])
			.faults("a")
			.xpect_eq("declares no `[Issue]`");
	}

	#[beet_core::test]
	fn refuses_a_wait_that_could_never_be_met() {
		issues([("a", waiting(&["./a.md"]))])
			.faults("a")
			.xpect_eq("waits on itself");
		issues([("b/index", open()), ("b/c", waiting(&["./index.md"]))])
			.faults("b/c")
			.xpect_contains("which it is beneath");
		issues([("b/index", waiting(&["./c.md"])), ("b/c", open())])
			.faults("b/index")
			.xpect_contains("which is beneath it");
		issues([
			("a", waiting(&["./b.md"])),
			("b", waiting(&["./c.md"])),
			("c", waiting(&["./a.md"])),
		])
		.faults("a")
		.xpect_contains("waits back on it through issues/b.md and issues/c.md");
	}

	#[beet_core::test]
	fn refuses_a_circle_through_a_parent() {
		let tree = issues([
			("a/index", open()),
			("a/x", waiting(&["../b/index.md"])),
			("b/index", open()),
			("b/y", waiting(&["../a/index.md"])),
		]);
		tree.faults("a/x")
			.xpect_contains("waits back on it through issues/b/y.md");
		tree.state("a/x").xpect_eq(IssueState::Broken);
	}

	/// Two parents each waiting on a child of the other are broken, and their
	/// children, which hold no mistake, are blocked and never asked of
	/// forever.
	#[beet_core::test]
	fn a_circle_held_by_parents_alone_ends() {
		let tree = issues([
			("a/index", waiting(&["../b/y.md"])),
			("a/x", open()),
			("b/index", waiting(&["../a/x.md"])),
			("b/y", open()),
		]);
		tree.state("a/index").xpect_eq(IssueState::Broken);
		tree.state("b/index").xpect_eq(IssueState::Broken);
		tree.state("a/x").xpect_eq(IssueState::Blocked);
		tree.blockers("a/x").xpect_eq(vec![
			"is beneath issues/a/index.md, which is broken".to_string(),
			"waits on issues/b/y.md, as issues/a/index.md does, which is blocked"
				.to_string(),
		]);
	}

	#[beet_core::test]
	fn names_both_circles_of_a_tangle() {
		let tree = issues([
			("a", waiting(&["./b.md", "./c.md"])),
			("b", waiting(&["./a.md"])),
			("c", waiting(&["./b.md"])),
		]);
		for name in ["a", "b", "c"] {
			tree.state(name).xpect_eq(IssueState::Broken);
		}
	}

	#[beet_core::test]
	fn a_shared_wait_is_no_circle() {
		issues([
			("a", waiting(&["./c.md"])),
			("b", waiting(&["./a.md", "./c.md"])),
			("c", open()),
		])
		.is_sound()
		.xpect_true();
	}

	#[beet_core::test]
	fn refuses_what_is_superseded_by_itself() {
		issues([("a", superseded("./b.md")), ("b", superseded("./a.md"))])
			.faults("a")
			.xpect_eq("is superseded by itself, through issues/b.md");
		issues([("a", superseded("./a.md"))])
			.faults("a")
			.xpect_eq("is superseded by itself");
	}

	#[beet_core::test]
	fn an_ended_issue_holds_no_open_one() {
		issues([("a/index", canceled()), ("a/b", open())])
			.faults("a/index")
			.xpect_eq("is canceled while issues/a/b.md beneath it is open");
	}

	#[beet_core::test]
	fn names_every_mistake_of_a_file() {
		issues([("a", Issue {
			assignee: Some(path("../../ada.md")),
			..waiting(&["./x.md", "./y.md"])
		})])
		.named("a")
		.faults()
		.len()
		.xpect_eq(3);
	}
}
