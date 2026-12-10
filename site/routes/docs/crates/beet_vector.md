+++
title = "beet_vector"

[RouteMeta]
visibility = "unlisted"
+++

# beet_vector

`beet_vector` describes values changing over time. A timeline is a list of timestamps, each holding the edits that begin then, ie a scale easing from nothing to full size over 600ms. It is data, so it can be stored, sent and read without running anything, and the value of everything it changes can be computed at any instant, forward or back.

It holds two things:

- **Timelines**: edits by timestamp, and a sampler reading each as the type it changes, a component's field or an attribute of markup.
- **Eases**: any bevy `EaseFunction` written as the fewest bezier pieces within a tolerance, which is how [beet_ui](/docs/crates/beet_ui) writes one as css.

Its reference is the [crate README](https://docs.rs/beet_vector).
