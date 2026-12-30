//! Machine code by way of Cranelift: a module of LIR as an object file. What LIR can say and Cranelift
//! cannot do in one instruction becomes several here, or a call of the C compiler's support library.

mod debug;
mod function;
mod numbers;
mod object;

pub use cranelift_codegen::incremental_cache::CacheKvStore as Store;
pub use object::{object, Assembly, Code};
