//! On its own, as what Typst remembers belongs to the whole process.

use std::sync::atomic::{AtomicUsize, Ordering};

use parley_typst::math::{FormulaStyle, MathRenderer, Typesetter};

static COMPUTED: AtomicUsize = AtomicUsize::new(0);

#[comemo::memoize]
fn remembered(number: usize) -> usize {
    COMPUTED.fetch_add(1, Ordering::Relaxed);
    number
}

#[test]
fn many_formulas_in_a_row_are_forgotten() {
    remembered(1);
    remembered(1);
    assert_eq!(COMPUTED.load(Ordering::Relaxed), 1);
    let mut typesetter = Typesetter::new();
    let style = FormulaStyle {
        size: 15,
        color: [0; 3],
        display: true,
    };
    for index in 0..100 {
        typesetter.render(&format!("x_{{{index}}}"), style).unwrap();
    }
    remembered(1);
    assert_eq!(COMPUTED.load(Ordering::Relaxed), 2);
}
