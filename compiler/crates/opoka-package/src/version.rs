//! Versions, and which of them can stand for another (MOD-19).

use std::fmt;
use std::str::FromStr;

/// `major.minor.patch`. There is nothing behind it, such as `-beta`: what is not ready has version `0`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    /// Whether code written for `self` works with `other`: it is the same or later, and nothing was allowed to change
    /// between them that breaks others. Before `1.0.0`, that can happen with each `minor`, and before `0.1.0` always.
    pub fn accepts(self, other: Version) -> bool {
        other >= self && self.line() == other.line()
    }
    /// What stays the same as long as nothing breaks.
    pub fn line(self) -> (u32, u32, u32) {
        match (self.major, self.minor) {
            (0, 0) => (0, 0, self.patch),
            (0, minor) => (0, minor, 0),
            (major, _) => (major, 0, 0),
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl FromStr for Version {
    type Err = String;

    fn from_str(s: &str) -> Result<Version, String> {
        let part = |p: &str| {
            let plain = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && (p == "0" || !p.starts_with('0'));
            p.parse().ok().filter(|_| plain)
        };
        let parts: Vec<Option<u32>> = s.split('.').map(part).collect();
        match parts[..] {
            [Some(major), Some(minor), Some(patch)] => Ok(Version { major, minor, patch }),
            _ => Err(format!("`{s}` is no version; versions have three numbers, such as `1.4.0`")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_stand_for_later_ones_of_their_line() {
        let v = |s: &str| s.parse::<Version>().unwrap();
        for (a, b, yes) in [
            ("1.2.3", "1.2.3", true), ("1.2.3", "1.10.0", true), ("1.2.3", "1.2.2", false), ("1.2.3", "2.0.0", false),
            ("0.3.1", "0.3.9", true), ("0.3.1", "0.4.0", false), ("0.0.4", "0.0.4", true), ("0.0.4", "0.0.5", false), ("0.9.0", "1.0.0", false),
        ] {
            assert_eq!(v(a).accepts(v(b)), yes, "{a} {b}");
        }
        for bad in ["", "1", "1.2", "1.2.3.4", "1.2.x", "v1.2.3", "01.2.3", "1.2.3-beta", "1.-2.3", "1.2.99999999999", " 1.2.3", "+1.2.3"] {
            assert!(bad.parse::<Version>().is_err(), "{bad}");
        }
        assert_eq!(v("10.0.7").to_string(), "10.0.7");
    }
}
