// `src` passed `parley_typst::math::check`.
#import "standard.typ": scope

/// mitex aligns all columns like the first and has no rules.
#let array-env(arg0: none, ..args) = {
  let marks = if arg0.has("children") { arg0.children } else { (arg0,) }
  let columns = ()
  let rules = ()
  for mark in marks.filter(it => it.has("text")) {
    if mark.text == "|" { rules.push(columns.len()) }
    if mark.text in "lcr" { columns.push((l: left, c: center, r: right).at(mark.text)) }
  }
  let rows = args.pos().map(row => row + (columns.len() - row.len()) * (none,))
  pad(y: 0.2em, grid(
    columns: columns.len(),
    align: columns,
    inset: (x: 0.4em, y: 0.25em),
    ..rules.map(x => grid.vline(x: x, stroke: 0.5pt)),
    ..rows.flatten().map(it => $it$),
  ))
}

#let formula(src, display) = math.equation(
  block: display,
  eval(src, mode: "math", scope: scope + (
    mitexarray: array-env,
    // A matrix has its middle on the line, a block its last row. The equation inside
    // is higher than Typst says, by 70% of the leading.
    aligned: (..rows) => if rows.pos().len() == 0 { math.zws } else {
      math.mat(delim: none, pad(y: 0.45em, block(math.op(math.display(rows.pos().first())))))
    },
    // Both strokes.
    xcancel: math.cancel.with(cross: true),
  )).body,
)
