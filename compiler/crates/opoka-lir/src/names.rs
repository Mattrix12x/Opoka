//! What debuggers show: which variables a function has, where they are, and what their types look like in memory.

use crate::Slot;

/// A variable that is in the stack frame while its function runs.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Variable {
    pub name: String,
    /// Its type in the module's list.
    pub ty: u32,
    /// The line that declares it.
    pub line: u32,
    pub slot: Slot,
    /// The slot has the address of the variable, and not the variable itself.
    pub through: bool,
    pub parameter: bool,
}

/// A type as a debugger sees it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Shown {
    pub name: String,
    pub size: u64,
    pub form: Form,
}

/// A part of a value: its name, where it starts, and its type.
pub type Part = (String, u64, u32);

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Form {
    /// Only its size is known.
    Bytes,
    Signed,
    Unsigned,
    Bool,
    Char,
    Float,
    Pointer(u32),
    Parts(Vec<Part>),
    Array(u32, u64),
    /// One of several. There is a tag of so many bytes at the start, and each has its number in it; or there is none,
    /// if something else tells them apart.
    Choice(u64, Vec<(String, u128, Vec<Part>)>),
}
