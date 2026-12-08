+++
title = "Architecture of a person-centered OS"
description = "Exploring the requirements for a tech stack oriented around people, not machines, and certainly not platforms."
tags = ["malleable-software", "atproto"]
created = "2026-11-24"
authors = ["Pete Hayman"]

[RouteMeta]
slug = "architecture-of-a-person-centered-os"
visibility = "draft"
+++

About ten years ago I was working in aged care exploring applications for NAO humanoid robots, and my facility was undergoing a paradigm shift called *person-centered care*. Rigid schedules were being replaced with personalized care. The priorities of the facility, and sometimes even the doctor, were demoted in favor of the wants and needs of the individuals they serve.


The first operating systems were **machine-centered**. They didn't have users, just anonymous tasks ran as pure functions, with all inputs supplied and no outputs retained. The role was simply one of coreagraphing the machine. The advent of the internet led to tasks distributed across multiple machines, and companies built **platform-centered** technologies to span them with iCloud, Google Workspace and Microsoft 365 shifting the center of the system from the needs of the machine to the needs of the platform.

The canonical example for person-centered care is in eating, residents at risk of choking may have their food pureed first for safety. Now some residents would rather accept the risk and ask for their food as-is but a **health-centered** or **reputation-centered** facility may deny the request.

We now have almost two decades of this model and it isn't working. Nobody likes the tech they use every day and they like the mega companies that make it even less.

## Person-centered principles

For tech to truely serve the user it must meet certain criterea, to degrees we haven't yet seen in existing solutions.

### Portable

Available wherever the user happens to be, runtimes that are well supported in a browser, terminal, IoT device or embedded in another application.
- React native spans web and mobile, but not an ESP32

### Malleable 

This means evolving with the needs of the user at every level of abstraction, across every domain, without breaking. 
- Excel spans skill levels but not domains
- Omarchy spans domains but is built on brittle config files

The three big ideas that make this a practical and powerful reality are hardware abstractions, documents as scenes and a unified package system.

### Decentralized
Data that lives just as happy on a hard drive as in the cloud, Decoupled from any one organization, both the tech itself and the data it operates on.

## The specifics

### Everything is a document

In beet all files that aren't opaque blobs are document, compiled into an ECS scene for use by a beet runtime. This is a shift from the UNIX philosophy of files as opaque blobs for piping text into and out of, instead they are composable and typed.

```mermaid
flowchart TD
    H[foo.html] --> C[Scene Compiler]
    B[foo.bsx] --> C
    M[foo.md] --> C
    J[foo.json] --> C
  C --> S[foo.cbor]
  S --> R[Runtime]
```


### Everything is a package

Beet blurs the line between user and developer, and in doing so blurs the line between a software package and a user's workspace. Both are represented as a beet package existing in its own AtProto Space. Uncompiled source documments are stored in branches, with releases published to the public repo. In beet there is no strong distinction between publishing a blog, releasing an app and sharing a software library. These are all represented by the package system.


Beet is now a person-centered Operating System, a single place for us to create and modify the tools we use to work with our data. While it doesn't yet have an ISO or android fork, the plan is very much to abstract over *any* environment the user happens to be using at the time, providing all the data and software they need to accomplish their task.

## References

- [A Discourse Discussion](https://discourse.atmosphere.community/t/web-tiles-as-the-base-for-lexicon-embeds) of the use of [Web Tiles](https://webtil.es/) as the foundation for lexicon embeds
- [ATStore](https://atstore.fyi/), an ATProto app store
- [Operating Systems, Unbound](/assets/blog/operating-systems-unbound.html), a site I vibe coded for OS research
