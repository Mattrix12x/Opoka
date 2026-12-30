//! What the compiler has to know about the packages of a program (chapter 09): which others they use, what they
//! promise, and what their manifests turn on. Whoever reads manifests fills this in.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

/// One package, as far as its code is concerned.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Package {
    /// The features that its manifest declares, and those of them that are on (CMP-7).
    pub declared: BTreeSet<String>,
    pub features: BTreeSet<String>,
    /// The packages that it may use, without those that come with the compiler (MOD-5).
    pub uses: BTreeSet<String>,
    /// It promises to have no unsafe code (MOD-3).
    pub safe: bool,
    /// The effects that its functions may have, if it promises that (MOD-20).
    pub effects: Option<BTreeSet<String>>,
    /// The files that it may embed, by their paths in the package (CMP-5).
    pub inputs: BTreeMap<String, File>,
    /// Whether this is the package that is worked on. The tests of others are not part of the program.
    pub root: bool,
    /// How many steps the compiler may take to calculate one of its constants (CMP-4).
    pub fuel: Option<u64>,
}

/// The content of a file, and its hash, which stands for it wherever results are looked up.
#[derive(Clone, PartialEq, Eq)]
pub struct File {
    pub hash: String,
    pub bytes: Arc<[u8]>,
}

impl fmt::Debug for File {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.hash)
    }
}

/// The packages of a program that have manifests, by name.
pub type Packages = Arc<BTreeMap<String, Package>>;

/// The package of a module: the first part of its path.
pub fn package_of(module: &str) -> &str {
    module.split('.').next().unwrap_or(module)
}
