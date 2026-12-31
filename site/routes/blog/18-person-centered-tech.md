+++
title = "Person-centered Tech"
description = "Exploring the requirements for a tech stack oriented around people, not machines, and certainly not platforms."
tags = ["malleable-software", "atproto"]
created = "2026-11-24"
authors = ["actors/pete.md"]

[RouteMeta]
slug = "person-centered-tech"
+++

Ten years ago I was working in aged care exploring applications for NAO humanoid robots, and my facility was undergoing a paradigm shift called *person-centered care*. Rigid schedules were being replaced with personalized care. The priorities of the facility, and sometimes even the doctor, were demoted in favor of the wants and needs of the individuals they serve.

The canonical example for person-centered care is food puree policy. Residents at risk of choking previously denied solid foods now make that decision themselves and accept the risk, shifting the policy from **health-centered** to **person-centered**. This analogy reminds me of some bold security decisions made on behalf of users by a certain fruity tech company.

The first operating systems were **machine-centered**. They didn't have users, just anonymous tasks ran as pure functions, with all inputs supplied and no outputs retained. The role was simply one of coreagraphing the machine. The advent of the internet led to tasks distributed across multiple machines, and companies built **platform-centered** technologies to span them with iCloud, Google Workspace and Microsoft 365, shifting the center of the system from the needs of the machine to the needs of the platform.

We now have almost two decades of this model and it isn't working. Nobody likes the tech they use every day and they like the mega companies that make it even less. For tech to truely serve the user it must meet certain criterea, to degrees we haven't yet seen in existing solutions:

| Concept | Description | Status quo |
| --- | --- | --- |
| Portable | Available wherever the user happens to be, with runtimes well supported in a browser, terminal, IoT device or embedded in another application. | React Native spans web and mobile, but not a terminal or ESP32. |
| Malleable | Evolves with the needs of the user at every level of abstraction, across every domain, without breaking. | Excel spans skill levels but not domains. Omarchy spans domains but is built on brittle config files. |
| Decentralized | Data lives just as happily on a hard drive as in the cloud, decoupled from any one organization or project. | Google Workspace solves distributed systems at the cost of vendor lock-in. |

Beet is now a person-centered OS, a single place for us to create and modify the tools we use to work with our data. It doesn't yet have an ISO or android fork but the plan is very much to abstract over *any* surface the user happens to be interacting with, providing all the data and software they need to accomplish their task.