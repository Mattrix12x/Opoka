//! From the graphs that the interpreter runs to LIR. What a type means ends here: its values become
//! scalars and bytes in memory, its functions get a calling convention, and what it guarantees becomes
//! facts about pointers and numbers.

mod c;
mod function;
mod names;
mod numbers;
mod unit;

pub use unit::{lower, Failed, Job, Start};
