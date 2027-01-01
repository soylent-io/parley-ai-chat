//! Formulas in the styles of several models.

use std::time::Instant;

use parley_typst::math::{FormulaStyle, MathRenderer, Typesetter};
use parley_typst::run;

const STYLE: FormulaStyle = FormulaStyle {
    size: 16,
    color: [0, 0, 0],
    display: true,
};

fn formulas() -> Vec<&'static str> {
    let blocks = include_str!("formulas.txt").split("\n\n").skip(1);
    blocks.map(str::trim).collect()
}

#[test]
fn most_formulas_are_typeset() {
    let formulas = formulas();
    assert!(formulas.len() >= 60);
    let failed = run(|| {
        let mut typesetter = Typesetter::new();
        let mut render = |latex| typesetter.render(latex, STYLE).err();
        let failed = formulas.iter().filter_map(|f| Some((*f, render(f)?)));
        failed.collect::<Vec<_>>()
    });
    let failed = failed.unwrap();
    for (latex, error) in &failed {
        println!("{error}: {latex}");
    }
    assert!(failed.len() * 10 <= formulas.len(), "{}", failed.len());
}

/// Run with `--release --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn speed() {
    run(|| {
        let start = Instant::now();
        let mut typesetter = Typesetter::new();
        let mut times = Vec::new();
        for latex in formulas() {
            let start = Instant::now();
            let _ = typesetter.render(latex, STYLE);
            times.push(start.elapsed());
        }
        println!("first: {:?}, all: {:?}", times[0], start.elapsed());
        times.remove(0);
        times.sort();
        println!(
            "others: median {:?}, slowest {:?}",
            times[times.len() / 2],
            times.last()
        );
    });
}
