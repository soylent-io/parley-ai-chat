// One formula, on a page of its size.
#import "/mitex/formula.typ": formula
#let data = json("/formula.json")
#set page(width: auto, height: auto, margin: 2pt)
#formula(data.src, data.display)
