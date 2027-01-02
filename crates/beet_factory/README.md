# beet_factory

The inbox of the software factory Beet is built in, where agents work through plans and a person reviews what they did. It reads that factory's own folders, so it is of little use outside one: for a project's work as documents see [`beet_project`](https://docs.rs/beet_project).

Its model: a phase's review and its turns, each goal's state, a `[Goal]` table of its document's frontmatter (`Goal`), what is ready (`Goals`), the session at work on a document, its `[AgentSession]` table (`AgentSession`), the runners an agent works in, and the sessions held there with the window they are talked to in, served by the factory's inbox and its pages.

```html
<GoalBoard/>
<OpenReviews/>
<PlanNexts/>
<Runners/>
<PlanGoals/>
<SessionWindow/>
```

`<GoalBoard/>` is drawn with `beet_project`'s columns and cards, so a goal and an issue look alike. A goal whose document has a mistake in it is Broken, its card naming each.

A plan is a goal divided into numbered phases, read by `PlanIndex`, `PlanState`, `PlanNexts` and `PlanGoals`.
