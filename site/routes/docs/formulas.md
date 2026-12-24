+++
title = "Formulas"
description = "How a table's cells compute: naming cells, totals, other tables, functions and errors."

[RouteMeta]
visibility = "unlisted"
+++

# Formulas

A table cell led by `=` is a formula, and the page shows its answer. This table is written in this page's markdown:

| Item     | Price | Qty |                            Cost |
|----------|------:|----:|--------------------------------:|
| Beets    |  2.50 |   4 |                    =Price * Qty |
| Vinegar  |  3.00 |   1 |                    =Price * Qty |
| Subtotal |       |     |                      =sum(Cost) |
| Tax      |       |     |         =Cost["Subtotal"] * 10% |
| Total    |       |     | =Cost["Subtotal"] + Cost["Tax"] |

And this is what was written:

```txt
| Item     | Price | Qty |                            Cost |
|----------|------:|----:|--------------------------------:|
| Beets    |  2.50 |   4 |                    =Price * Qty |
| Vinegar  |  3.00 |   1 |                    =Price * Qty |
| Subtotal |       |     |                      =sum(Cost) |
| Tax      |       |     |         =Cost["Subtotal"] * 10% |
| Total    |       |     | =Cost["Subtotal"] + Cost["Tax"] |
```

In HTML and BSX a formula is the cell's `data-formula`, `<td data-formula="Price * Qty"></td>`, and one on a `<col>` computes in every body cell of its column. An `=` alone, `==` and `=>` stay text, and `\=` writes one that would otherwise begin a formula.

## Naming cells

| Written | Reads |
|---|---|
| `Price` | this row's cell in the column called Price, in any case |
| `[Unit price]` | the same, for a name of several words or one shaped as a slot, ie `[Q1]` |
| `sum(Price)` | every row of the column |
| `sum(Price * Qty)` | `Price * Qty` worked out in every row, then added |
| `sum(Price, Tax)` | this row's two cells |
| `Price["Beets"]` | the row whose first cell is Beets |
| `above(Balance)` | the row above's, blank in the first row |
| `B3`, `$B$3`, `B2:B4`, `B:B` | cells by slot, as a spreadsheet names them, the header being row 1 |
| `Rates!Rate["EUR"]` | another table on the page, called by its `caption` or its `id` |

Columns are named by the table's header. A name that no column has, or that two have, is an error and never a guess.

## Totals

A total is never counted twice. A table's footer is its `tfoot`, or else every row from the first in which a formula adds up its own column, and `sum(Cost)` reads the rows between the header and the footer. In the table above that is Beets and Vinegar, whichever cell asks.

## Values

A cell is read as a person reads it: `1,200` and `50%` are numbers, `true` and `false` are booleans, and an empty cell is nothing, `0` in arithmetic. Answers hold 15 significant digits, so `=0.1 + 0.2` is `0.3`.

## Operators and functions

In order of what binds tightest: `%`, a leading `-`, `^`, `*` and `/`, `+` and `-`, `&` which joins text, then `=`, `<>`, `<`, `<=`, `>` and `>=`. Text compares equal in any case. Write brackets where readers would differ: `-2^2` and `1 < x < 3` are refused.

| Functions | |
|---|---|
| `sum`, `average`, `min`, `max`, `median`, `product` | fold numbers |
| `count`, `counta` | count numbers, or cells holding anything |
| `if(condition, then, else)`, `iferror(value, otherwise)`, `isblank`, `and`, `or`, `not` | choose |
| `round`, `roundup`, `rounddown`, each `(number, places)`, `int`, `abs`, `mod`, `sqrt`, `power` | work on numbers |
| `len`, `upper`, `lower`, `trim`, `left`, `right`, `mid`, `concat`, `fixed(number, places)` | work on text |

A sum of some rows is a sum of an `if`: `sum(if(Region = "North", Price))`.

## Errors

A formula with no answer shows a code, and the cell's tooltip says why, ie `Qty of "Beets" is the text "two", not a number`. A cell reading that one shows its error too, and says where it arose.

| Code | |
|---|---|
| `#NAME?` | no column, table or function is called that |
| `#N/A` | no row is called that, or two are |
| `#REF!` | a slot outside the table |
| `#VALUE!` | text where a number is needed, or a value of another wrong kind |
| `#DIV/0!` | a division by zero |
| `#NUM!` | arithmetic with no answer, ie `sqrt(-1)` |
| `#CYCLE!` | a formula that reads itself, by way of the cells it names |
| `#ERROR!` | a formula that does not read, and where it stopped |

## Typing into a table

`<table {EditableCells}>` lets a person type into its cells, in a browser and in a terminal, and on anything around a table it reaches every table inside:

```html
<table {EditableCells}>
	<thead><tr><th>Item</th><th>Price</th><th contenteditable="false">Cost</th></tr></thead>
	<tbody><tr><td>Beets</td><td>2.50</td><td data-formula="Price * 4"></td></tr></tbody>
</table>
```

Write the `<tbody>`, as a markdown table has one already: without it a browser adds its own, and loses what was typed while the page was still loading.

A cell shows its formula while it is typed in and its answer after, and what is typed counts once the cell is left: text led by `=` becomes the cell's formula, any other its text. `Enter` goes down a row, `Tab` to the next cell and `Escape` puts back what was there. While a cell in error is typed in, the reason is written beneath the table.

A cell its author marked `contenteditable="false"` is read only, as is every cell of a row marked so, and one holding anything but plain text, ie a link or a bold word. In a cell a `<col>` computes, typing overrides its column and emptying it returns to the column's formula. A cell bound to a record writes the record, a number staying a number: text typed over one is put back. Any other edit is the page's until it is loaded again.

## Workbooks

A page with tables answers a request for a workbook, each table a sheet and each formula written by slot: `=Price * Qty` opens in a spreadsheet as `=B2*C2`. One with no spreadsheet spelling is written as its answer. A workbook reads back the same way, and a function beet does not have keeps the value the spreadsheet last gave it.
