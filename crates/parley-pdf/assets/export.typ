// Lays out `/data.json` (`parley_core::export::PdfDocument`). All of it is data:
// strings are shown as they are. Only formulas are evaluated, after
// `parley_typst::math::check`.
#import "/mitex/formula.typ": formula as typeset

#let data = json("/data.json")
#let muted = luma(100)
#let line-color = luma(200)
#let code-fill = luma(245)

#set document(title: data.title)
#set page(
  paper: data.paper,
  margin: (x: 2cm, top: 2cm, bottom: 2.2cm),
  footer: align(center, text(9pt, fill: muted, context counter(page).display("1 / 1", both: true))),
)
// What macOS, Windows and Linux have; Typst looks for others by itself.
#let chinese = ("PingFang SC", "Hiragino Sans GB", "Microsoft YaHei", "Noto Sans CJK SC", "Noto Sans SC")
#let japanese = ("Hiragino Sans", "Yu Gothic", "Noto Sans CJK JP", "Noto Sans JP")
#let korean = ("Apple SD Gothic Neo", "Malgun Gothic", "Noto Sans CJK KR", "Noto Sans KR")
#let emoji = ("Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji")
// They share characters, but not how these look.
#let has-kana = read("/data.json").contains(regex("[\u{3041}-\u{30FF}]"))
#set text(
  size: 11pt,
  font: (
    "Libertinus Serif",
    // Embedded, too.
    (name: "DejaVu Sans Mono", covers: regex("[☐☑]")),
    ..if has-kana { japanese + chinese } else { chinese + japanese },
    ..korean,
    ..emoji,
  ),
)
#set par(leading: 0.65em, spacing: 1em)
#set raw(tab-size: 4)
#set table(stroke: 0.5pt + line-color, inset: 6pt)
#show link: set text(fill: rgb("#1a5fb4"))
#show heading: set block(above: 1.2em, below: 0.7em)
#show heading.where(level: 1): set text(16pt)
#show heading.where(level: 2): set text(14pt)
#show heading.where(level: 3): set text(12.5pt)
#show raw.where(block: true): it => block(
  fill: code-fill,
  inset: 8pt,
  radius: 3pt,
  width: 100%,
  text(9pt, it),
)

/// Smaller if it is wider or higher than the page.
#let fit(body) = layout(size => {
  let (width, height) = measure(body)
  let factor = calc.min(
    size.width / calc.max(width, 1pt),
    (page.height - 4.5cm) / calc.max(height, 1pt),
  )
  if factor >= 1 { body } else { scale(100% * factor, reflow: true, body) }
})

/// `columns` of the table around it.
#let formula(it, columns) = {
  let longest = if columns == 1 { 20 } else { calc.max(4, calc.quo(70, columns) - 2) }
  let delimiter = if it.display { "$$" } else { "$" }
  // With places to break.
  let latex = it.latex.replace(regex("[!-~]{" + str(longest + 1) + ",}"), it => {
    it.text.clusters().chunks(longest).map(it => it.join()).join("\u{200B}")
  })
  // In a cell also after a word before it.
  let source = raw(if columns > 1 { "\u{200B}" } + delimiter + latex + delimiter)
  if it.typst == none { return source }
  let body = typeset(it.typst, it.display)
  if it.display { return block(width: 100%, align(center, fit(body))) }
  context {
    // Inside the margins, and inside the cell.
    let available = (page.width - 4.5cm) / columns - 12pt
    // Typst breaks lines at operators. One that is still too wide measures as
    // `available`, or a rounding error less.
    let is-fitting = measure(body, width: available).width < available - 0.01pt
    if is-fitting { body } else { source }
  }
}

#let inline(content, columns: 1) = for it in content {
  let inline = inline.with(columns: columns)
  if it.kind == "text" { it.text }
  if it.kind == "strong" { strong(inline(it.content)) }
  if it.kind == "emphasis" { emph(inline(it.content)) }
  if it.kind == "strikethrough" { strike(inline(it.content)) }
  if it.kind == "code" { highlight(fill: code-fill, raw(it.text)) }
  if it.kind == "link" { link(it.url, inline(it.content)) }
  if it.kind == "math" { formula(it, columns) }
  if it.kind == "break" { linebreak() }
}

#let picture(it) = layout(size => {
  let path = "/att/" + str(it.index)
  let natural = measure(image(path))
  // Of the page inside the margins.
  let highest = (page.height - 4.2cm) * 40%
  let factor = calc.min(1, size.width / natural.width, highest / natural.height)
  image(path, width: natural.width * factor, alt: it.name)
})

/// `blocks` is the function below: Typst functions only know earlier ones.
#let one-block(blocks, it) = {
  if it.kind == "plain" { it.lines.join(linebreak()) }
  if it.kind == "paragraph" { inline(it.content) }
  if it.kind == "heading" { heading(level: it.level, inline(it.content)) }
  if it.kind == "quote" {
    block(
      inset: (left: 10pt, y: 2pt),
      stroke: (left: 2pt + line-color),
      text(fill: muted, blocks(it.blocks)),
    )
  }
  if it.kind == "list" {
    let items = it.items.map(blocks)
    if it.start == none {
      list(tight: it.tight, ..items)
    } else {
      enum(tight: it.tight, start: it.start, ..items)
    }
  }
  if it.kind == "code" { raw(it.text, lang: it.language, block: true) }
  if it.kind == "table" {
    let cells(row) = row.map(inline.with(columns: it.align.len()))
    table(
      columns: it.align.len(),
      align: it.align.map(name => (left: left, center: center, right: right).at(name)),
      table.header(..cells(it.header).map(strong)),
      ..it.rows.map(cells).flatten(),
    )
  }
  if it.kind == "rule" { line(length: 100%, stroke: 0.5pt + line-color) }
  if it.kind == "image" {
    block(breakable: false, {
      picture(it)
      v(3pt, weak: true)
      text(9pt, fill: muted, it.name)
    })
  }
  if it.kind == "file" {
    block(text(10pt, fill: muted, "Attachment: " + it.name + " (" + it.size + ")"))
  }
}

#let blocks(content) = content.map(it => one-block(blocks, it)).join(parbreak())

#let entry(it) = {
  let about = (it.model, it.time).filter(part => part != none).join(" · ")
  block(above: 1.8em, below: 0.8em, sticky: true, {
    strong(it.role)
    text(9pt, fill: muted, " · " + about)
  })
  blocks(it.blocks)
  if it.note != none {
    parbreak()
    text(fill: muted, emph(it.note))
  }
}

#block(below: 0.6em, text(20pt, weight: "bold", data.title))
#text(9pt, fill: muted, "Exported from Parley on " + data.exported_at)

#for it in data.entries {
  if it.is_prompt {
    block(
      width: 100%,
      above: 1.8em,
      inset: (left: 10pt, bottom: 4pt),
      stroke: (left: 2pt + line-color),
      text(fill: muted, entry(it)),
    )
  } else {
    entry(it)
  }
}
