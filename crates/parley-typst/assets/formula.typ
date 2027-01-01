// One formula, on a page of its size.
#import "/mitex/formula.typ": formula
#let data = json("/formula.json")
#set page(width: auto, height: auto, margin: 2pt, fill: none)
#set text(size: data.size * 1pt, fill: rgb(data.color))
#formula(data.src, data.display)
