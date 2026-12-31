# beet_factory

The software factory's own model: a phase's review and its turns, each goal's state, a `[Goal]` table of its document's frontmatter (`Goal`), what is ready (`Goals`), the session at work on a document, its `[AgentSession]` table (`AgentSession`), the runners an agent works in, and the sessions held there with the window they are talked to in, served by the factory's inbox and its pages.

```html
<GoalBoard/>
<OpenReviews/>
<PlanNexts/>
<Runners/>
<PlanGoals/>
<SessionWindow/>
```

`<GoalBoard/>` is drawn with `beet_project`'s columns and cards, so a goal and an issue look alike. A goal whose document has a mistake in it is Broken, its card naming each.

A plan, with its phases and their dotted numbers, is the factory's interim shape of a goal and is being phased out. The factory moves to a tree of goals, each holding child goals to any depth, and everything here that reads a plan (`PlanIndex`, `PlanState`, `PlanNexts` and `PlanGoals`) is scheduled for deletion with it.
