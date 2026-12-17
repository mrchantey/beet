+++
title = "Routing"

[RouteMeta]
order = 1
+++

# Routing

`<RoutesFolder src="routes"/>` serves one route per page under its folder, mirroring the file tree:

| file | route |
| --- | --- |
| `routes/index.mdx` | `/` |
| `routes/recipes/index.md` | `/recipes` |
| `routes/recipes/borscht.md` | `/recipes/borscht` |
| `routes/counter.bsx` | `/counter` |

Markdown, HTML and BSX files all compile to scenes the same way, so a page can be prose, markup, or a mix. The compiler copies every page's frontmatter onto the package record, which is how the sidebar knows every page's title and order without visiting it:

```toml
+++
title = "Routing"

[RouteMeta]
order = 1
+++
```
