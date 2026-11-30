+++
title = "Routing"

[RouteMeta]
order = 1
+++

# Routing

`<RoutesDir src="routes"/>` serves one route per page under its directory, mirroring the file tree:

| file | route |
| --- | --- |
| `routes/index.md` | `/` |
| `routes/recipes/index.md` | `/recipes` |
| `routes/recipes/borscht.md` | `/recipes/borscht` |
| `routes/counter.bsx` | `/counter` |

Markdown, HTML and BSX files all compile to scenes the same way, so a page can be prose, markup, or a mix. The pages are listed when the package compiles, each row carrying its page's frontmatter, which is how the sidebar knows every page's title and order without visiting it:

```toml
+++
title = "Routing"

[RouteMeta]
order = 1
+++
```
