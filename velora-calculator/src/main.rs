//! Velora Calculator: standard, scientific, programmer, graphs, dates and conversions.

#![windows_subsystem = "windows"]

mod calculator;
mod engine;
mod graph;
mod keys;
mod money;
mod number;
mod units;

thread_local! {
    /// How the user writes numbers.
    static STYLE: number::Style = calculator::style();
}

/// `[standard|scientific|programmer|graph|dates|money|length|…]`
fn main() {
    velora_core::log::init("calculator");
    velora_core::shortcuts::serve("calculator");
    calculator::run();
    velora_core::win::end();
}
