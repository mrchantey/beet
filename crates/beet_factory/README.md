# beet_factory

The software factory's own model: a phase's review and its turns, each plan's state and Next, its parent and child goals, and the runners an agent works in, served by the factory's inbox and its pages.

```html
<OpenReviews/>
<PlanNexts/>
<Runners/>
<PlanGoals/>
```

A plan, with its phases and their dotted numbers, is the factory's interim shape of a goal and is being phased out. The factory moves to a tree of goals, each holding child goals to any depth, and everything here that reads a plan (`PlanIndex`, `PlanState`, `PlanNexts` and `PlanGoals`) is scheduled for deletion with it.
