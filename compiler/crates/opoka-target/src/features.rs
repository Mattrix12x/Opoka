//! What a processor can have beyond what every one of its kind has.

use crate::{Arch, Target};
use std::collections::BTreeSet;
use std::fmt;

/// Something that only some processors of a kind have.
#[derive(Debug)]
pub struct Feature {
    pub arch: Arch,
    /// Its name in programs, as in `@target_feature("avx2")`.
    pub name: &'static str,
    /// Its name for LLVM.
    pub llvm: &'static str,
    /// The setting of Cranelift that uses it, if there is one.
    pub cranelift: Option<&'static str>,
    /// What every processor with this one also has.
    pub implies: &'static [&'static str],
    /// What Clang defines if a processor has it. That is how one finds out what a processor with a name has.
    pub defines: &'static str,
}

/// What works with general registers alone, so that code for a kernel can use it.
const WITHOUT_VECTORS: [&str; 14] = ["popcnt", "cmpxchg16b", "movbe", "lzcnt", "bmi1", "bmi2", "rdrand", "rdseed", "adx", "lse", "crc", "rcpc", "paca", "bti"];

macro_rules! features {
    ($($arch:ident { $($name:literal $llvm:literal $cranelift:expr, [$($implies:literal)*], $defines:literal;)* })*) => {
        &[$($(Feature { arch: Arch::$arch, name: $name, llvm: $llvm, cranelift: $cranelift, implies: &[$($implies),*], defines: $defines }),*),*]
    };
}

/// Every feature that the compiler knows. The names are those that Rust uses.
pub const FEATURES: &[Feature] = features! {
    X86_64 {
        "sse3" "sse3" Some("has_sse3"), [], "__SSE3__";
        "ssse3" "ssse3" Some("has_ssse3"), ["sse3"], "__SSSE3__";
        "sse4.1" "sse4.1" Some("has_sse41"), ["ssse3"], "__SSE4_1__";
        "sse4.2" "sse4.2" Some("has_sse42"), ["sse4.1"], "__SSE4_2__";
        "popcnt" "popcnt" Some("has_popcnt"), [], "__POPCNT__";
        "cmpxchg16b" "cx16" Some("has_cmpxchg16b"), [], "__GCC_HAVE_SYNC_COMPARE_AND_SWAP_16";
        "movbe" "movbe" None, [], "__MOVBE__";
        "lzcnt" "lzcnt" Some("has_lzcnt"), [], "__LZCNT__";
        "bmi1" "bmi" Some("has_bmi1"), [], "__BMI__";
        "bmi2" "bmi2" Some("has_bmi2"), [], "__BMI2__";
        "aes" "aes" None, [], "__AES__";
        "pclmulqdq" "pclmul" None, [], "__PCLMUL__";
        "sha" "sha" None, [], "__SHA__";
        "rdrand" "rdrnd" None, [], "__RDRND__";
        "rdseed" "rdseed" None, [], "__RDSEED__";
        "adx" "adx" None, [], "__ADX__";
        "avx" "avx" Some("has_avx"), ["sse4.2"], "__AVX__";
        "f16c" "f16c" None, ["avx"], "__F16C__";
        "fma" "fma" Some("has_fma"), ["avx"], "__FMA__";
        "avx2" "avx2" Some("has_avx2"), ["avx"], "__AVX2__";
        "avx512f" "avx512f" Some("has_avx512f"), ["avx2" "fma" "f16c"], "__AVX512F__";
        "avx512cd" "avx512cd" None, ["avx512f"], "__AVX512CD__";
        "avx512bw" "avx512bw" None, ["avx512f"], "__AVX512BW__";
        "avx512dq" "avx512dq" Some("has_avx512dq"), ["avx512f"], "__AVX512DQ__";
        "avx512vl" "avx512vl" Some("has_avx512vl"), ["avx512f"], "__AVX512VL__";
        "avx512vbmi" "avx512vbmi" Some("has_avx512vbmi"), ["avx512bw"], "__AVX512VBMI__";
        "avx512bitalg" "avx512bitalg" Some("has_avx512bitalg"), ["avx512bw"], "__AVX512BITALG__";
        "avx512vpopcntdq" "avx512vpopcntdq" None, ["avx512f"], "__AVX512VPOPCNTDQ__";
    }
    Aarch64 {
        "lse" "lse" Some("has_lse"), [], "__ARM_FEATURE_ATOMICS";
        "crc" "crc" None, [], "__ARM_FEATURE_CRC32";
        "aes" "aes" None, [], "__ARM_FEATURE_AES";
        "sha2" "sha2" None, [], "__ARM_FEATURE_SHA2";
        "sha3" "sha3" None, ["sha2"], "__ARM_FEATURE_SHA3";
        "rdm" "rdm" None, [], "__ARM_FEATURE_QRDMX";
        "dotprod" "dotprod" None, [], "__ARM_FEATURE_DOTPROD";
        "fp16" "fullfp16" Some("has_fp16"), [], "__ARM_FEATURE_FP16_SCALAR_ARITHMETIC";
        "i8mm" "i8mm" None, [], "__ARM_FEATURE_MATMUL_INT8";
        "bf16" "bf16" None, [], "__ARM_FEATURE_BF16";
        "rcpc" "rcpc" None, [], "__ARM_FEATURE_RCPC";
        "paca" "pauth" Some("has_pauth"), [], "__ARM_FEATURE_PAUTH";
        "bti" "bti" None, [], "__ARM_FEATURE_BTI";
        "sve" "sve" None, ["fp16"], "__ARM_FEATURE_SVE";
        "sve2" "sve2" None, ["sve"], "__ARM_FEATURE_SVE2";
    }
};

impl Feature {
    pub fn named(arch: Arch, name: &str) -> Option<&'static Feature> {
        FEATURES.iter().find(|f| f.arch == arch && f.name == name)
    }
    /// Its number among those of its kind of processor.
    pub fn number(&self) -> usize {
        FEATURES.iter().filter(|f| f.arch == self.arch).position(|f| f.name == self.name).expect("it is one of them")
    }
    /// Whether its instructions use the registers for vectors.
    pub fn has_vectors(&self) -> bool {
        !WITHOUT_VECTORS.contains(&self.name)
    }
}

/// Features of one kind of processor, with everything that they imply.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Debug)]
pub struct Features(BTreeSet<&'static str>);

impl Features {
    /// Adds a feature and what it implies.
    pub fn add(&mut self, target: &Target, name: &str) -> Result<(), String> {
        let arch = target.arch;
        let Some(f) = Feature::named(arch, name) else {
            let known: Vec<&str> = FEATURES.iter().filter(|f| f.arch == arch).map(|f| f.name).collect();
            return Err(format!("{arch} has no feature `{name}`; it can have {}", known.join(", ")));
        };
        if target.kernel && f.has_vectors() {
            return Err(format!("`{name}` uses registers for vectors, and code for {target} leaves those alone"));
        }
        if !target.hosted() && f.name.starts_with("sve") {
            return Err(format!("`{name}` has registers that this compiler does not save for interrupts yet, so code for {target} cannot use it"));
        }
        if self.0.insert(f.name) {
            for i in f.implies {
                self.add(target, i)?;
            }
        }
        Ok(())
    }
    /// Adds everything in the other list.
    pub fn extend(&mut self, other: &Features) {
        self.0.extend(&other.0);
    }
    pub fn has(&self, name: &str) -> bool {
        self.0.contains(name)
    }
    /// Whether everything in the other list is here too.
    pub fn include(&self, other: &Features) -> bool {
        self.0.is_superset(&other.0)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = &'static str> {
        self.0.iter().copied()
    }
}

impl fmt::Display for Features {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.iter().collect::<Vec<_>>().join(","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_feature_brings_what_it_implies() {
        let named = |name| Target::named(name).unwrap();
        for f in FEATURES {
            let mut all = Features::default();
            all.add(named(if f.arch == Arch::X86_64 { "x86_64-linux" } else { "aarch64-linux" }), f.name).unwrap();
            assert!(f.implies.iter().all(|i| all.has(i)) && all.has(f.name));
        }
        let mut all = Features::default();
        all.add(named("x86_64-linux"), "avx2").unwrap();
        assert_eq!(all.to_string(), "avx,avx2,sse3,sse4.1,sse4.2,ssse3");
        assert!(all.add(named("aarch64-linux"), "avx2").unwrap_err().starts_with("aarch64 has no feature `avx2`; it can have lse, crc,"));
        // A kernel leaves the registers for vectors to the programs that it runs.
        let mut few = Features::default();
        few.add(named("x86_64-kernel"), "popcnt").unwrap();
        assert_eq!(few.add(named("x86_64-kernel"), "avx2").unwrap_err(), "`avx2` uses registers for vectors, and code for x86_64-kernel leaves those alone");
        assert!(WITHOUT_VECTORS.iter().all(|n| FEATURES.iter().any(|f| f.name == *n)));
    }
}
