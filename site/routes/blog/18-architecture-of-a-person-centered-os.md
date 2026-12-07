+++
title = "Architecture of a person-centered OS"
description = "A malleable system must bend as far as possible but never ever break."
tags = ["malleable-software", "atproto"]
created = "2026-11-24"
authors = ["Pete Hayman"]

[RouteMeta]
slug = "architecture-of-a-person-centered-os"
visibility = "draft"
+++


About ten years ago I was exploring the usage of humanoid robots in aged care, and my facility at the time was undergoing a paradigm shift called *person-centered care*. Rigid schedules were being replaced with personalized care. The priorities of the facility, and sometimes even the doctor, were being demoted in favor of the wants and needs of the individuals they serve.

An operating system is a bridge between task and machine, we provide 'what' needs doing and the OS manages exactly 'how' to do it. Operating systems based on a principles that determine who the main character in the story is.

## Machine-centered

The first operating systems didn't have users, just anonymous tasks ran as pure functions, with all inputs supplied and no outputs retained after printing. The role was simply one of coreagraphing the machine.

## Platform-centered

In 2008 Apple saw an opportunity to shift the center from the needs of the machine to the needs of the company.


Things look very different these days, an everyday task like checking your calendar spans many services.



Traditionally the machine has been a single device with a single layer of abstraction: the Commodore 64 terminal, the iOS app launcher, the Windows GUI. The cloud made the browser feel like an OS in its own right,

The browser changed things a bit, with our data now living in 'the cloud'.

These days we frequently find ourselves switching between devices.

Docker, Urbit, NixOS


Originally there was one device shared by many users, but these days the inverse is more common with each user frequently switching between desktop, mobile and web contexts, each with its own siloed OS driven opinions on how data and software works.

```mermaid
flowchart LR
  subgraph OS1[Windows]
    A[Desktop] --- D[Native Apps]
  end
  subgraph OS2[Android]
    B[Mobile] --- E[Mobile Apps]
  end
  subgraph OS3[Chrome]
    C[Web] --- F[Web Apps]
  end
  D --- User
  E --- User
  F --- User
```

Beet abstracts the hardware away, providing a unified interface to the user's data and software wherever they happen to be.

```mermaid
flowchart LR
  subgraph OS1[Beet]
    A[Desktop] --- D[Beet]
    B[Mobile] --- D
    C[Web] --- D
  end
  D --- User
```

## Everything is a document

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


## Everything is a package

Beet blurs the line between user and developer, and in doing so blurs the line between a software package and a user's workspace. Both are represented as a beet package existing in its own AtProto Space. Uncompiled source documments are stored in branches, with releases published to the public repo. In beet there is no strong distinction between publishing a blog, releasing an app and sharing a software library. These are all represented by the package system.

## Vibes aren't malleable

Malleable Software™ does not mean software we interact with through agents. 

If it breaks its brittle. It breaks and then gets taped together real quick afterwards, its still brittle, in fact a little more brittle because now sticky tape is partly bearing the structural load. 

Arch linux is probably about as close as you can get in the current paradigm. The everything-is-a-file system of UNIX combined with a standardized location for config files of all components including the compositor and shell gives agents everything they need to make sweeping adjustments and fix any issues before even detected by the user. But this is a malleable system wrapping a very brittle system

This is why, despite being my daily driver I don't consider Omarchy malleable in the sense of [Malleable Software™](https://www.inkandswitch.com/essay/malleable-software/). 




Beet is now a person-centered Operating System, a single place for us to work with our data. While it doesn't yet have an ISO or android fork, the plan is very much to abstract over any hardware the user happens to be using at the time, providing all the data and software they need to accomplish their task. The three big ideas that make this a practical and powerful reality are hardware abstractions, documents as scenes and a unified package system.


## References

- [A Discourse Discussion](https://discourse.atmosphere.community/t/web-tiles-as-the-base-for-lexicon-embeds) of the use of [Web Tiles](https://webtil.es/) as the foundation for lexicon embeds
- [ATStore](https://atstore.fyi/), an ATProto app store
- [Operating Systems, Unbound](/assets/blog/operating-systems-unbound.html), a site I vibe coded for OS research
