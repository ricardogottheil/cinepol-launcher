//! What a mod asks of its loader's version, and how loader versions order.

use std::cmp::Ordering;
use std::fmt;

use super::LoaderVersion;

/// Orders loader versions: numeric parts compare as numbers
/// (`beta.10 > beta.9`), missing release parts count as zero (`0.19` is
/// `0.19.0`, as Fabric reads it), a final release sorts above its own
/// pre-releases (`0.20.0 > 0.20.0-beta.10`), and build metadata after `+`
/// is ignored, like semantic versioning.
pub fn compare_loader_versions(a: &str, b: &str) -> Ordering {
    let (base_a, pre_a) = split_version(a);
    let (base_b, pre_b) = split_version(b);
    compare_release(base_a, base_b).then_with(|| match (pre_a, pre_b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => compare_parts(x, y),
    })
}

/// The release part and the pre-release part, build metadata dropped.
fn split_version(raw: &str) -> (&str, Option<&str>) {
    let raw = raw.split_once('+').map_or(raw, |(version, _)| version);
    match raw.split_once('-') {
        Some((base, pre)) => (base, Some(pre)),
        None => (raw, None),
    }
}

/// Release parts, the shorter padded with zeros.
fn compare_release(a: &str, b: &str) -> Ordering {
    let left: Vec<&str> = a.split('.').collect();
    let right: Vec<&str> = b.split('.').collect();
    let width = left.len().max(right.len());
    let padded = |parts: &[&str]| {
        let mut parts = parts.join(".");
        for _ in parts.split('.').count()..width {
            parts.push_str(".0");
        }
        parts
    };
    compare_parts(&padded(&left), &padded(&right))
}

/// Dot- or dash-separated parts: numbers by value, anything else as text,
/// and a number below a word (`1 < beta`), as semantic versioning does.
fn compare_parts(a: &str, b: &str) -> Ordering {
    let left: Vec<&str> = a.split(['.', '-']).collect();
    let right: Vec<&str> = b.split(['.', '-']).collect();
    for (x, y) in left.iter().zip(&right) {
        let order = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => x.cmp(y),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    left.len().cmp(&right.len())
}

/// A mod's requirement on its loader's version, written the way
/// `fabric.mod.json` and `quilt.mod.json` write it: any one of the
/// alternatives holds, and an alternative holds when all of its
/// space-separated predicates (`>=0.19.5`, `<0.20`, `^0.19`, `~0.19.2`,
/// `0.19.x`, `*`) do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoaderRequirement {
    alternatives: Vec<Vec<Predicate>>,
    text: String,
}

/// The separator between alternatives in [`LoaderRequirement::as_str`].
const OR: &str = " || ";

impl LoaderRequirement {
    /// The requirement the alternatives describe, or `None` when one of them
    /// cannot be read: an unreadable requirement is never enforced, the
    /// loader itself has the last word.
    pub fn parse<S: AsRef<str>>(alternatives: &[S]) -> Option<Self> {
        let alternatives: Vec<&str> = match alternatives {
            [] => vec!["*"],
            some => some.iter().map(|raw| raw.as_ref().trim()).collect(),
        };
        let parsed = alternatives
            .iter()
            .map(|raw| parse_alternative(raw))
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            alternatives: parsed,
            text: alternatives.join(OR),
        })
    }

    /// Reads back the text [`Self::as_str`] wrote.
    pub fn from_text(text: &str) -> Option<Self> {
        let alternatives: Vec<&str> = text.split("||").collect();
        Self::parse(&alternatives)
    }

    pub fn is_met_by(&self, version: &LoaderVersion) -> bool {
        self.alternatives.iter().any(|predicates| {
            predicates
                .iter()
                .all(|predicate| predicate.holds(version.as_str()))
        })
    }

    /// The alternatives as written, joined with `||`.
    pub fn as_str(&self) -> &str {
        &self.text
    }
}

impl fmt::Display for LoaderRequirement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Predicate {
    Any,
    /// The version compares to the bound this way, e.g. `>=` is
    /// `[Greater, Equal]`.
    Compare(Vec<Ordering>, String),
    /// The release parts start with these, e.g. `0.19.x` is `["0", "19"]`.
    Prefix(Vec<String>),
    /// At least `floor`, and starting with `prefix` (`^` and `~`).
    Within {
        floor: String,
        prefix: Vec<String>,
    },
}

impl Predicate {
    fn holds(&self, version: &str) -> bool {
        match self {
            Self::Any => true,
            Self::Compare(accepted, bound) => {
                accepted.contains(&compare_loader_versions(version, bound))
            }
            Self::Prefix(parts) => starts_with(version, parts),
            Self::Within { floor, prefix } => {
                compare_loader_versions(version, floor) != Ordering::Less
                    && starts_with(version, prefix)
            }
        }
    }
}

fn starts_with(version: &str, parts: &[String]) -> bool {
    let (base, _) = split_version(version);
    let actual: Vec<&str> = base.split('.').collect();
    actual.len() >= parts.len()
        && parts
            .iter()
            .zip(&actual)
            .all(|(want, have)| same_part(want, have))
}

fn same_part(a: &str, b: &str) -> bool {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn parse_alternative(raw: &str) -> Option<Vec<Predicate>> {
    if raw.is_empty() {
        return Some(vec![Predicate::Any]);
    }
    raw.split_whitespace().map(parse_predicate).collect()
}

fn parse_predicate(raw: &str) -> Option<Predicate> {
    use Ordering::{Equal, Greater, Less};
    if raw == "*" {
        return Some(Predicate::Any);
    }
    let operators: [(&str, &[Ordering]); 7] = [
        (">=", &[Greater, Equal]),
        ("<=", &[Less, Equal]),
        (">", &[Greater]),
        ("<", &[Less]),
        ("=", &[Equal]),
        ("^", &[]),
        ("~", &[]),
    ];
    let (operator, version) = operators
        .iter()
        .find_map(|(operator, _)| raw.strip_prefix(operator).map(|rest| (*operator, rest)))
        .unwrap_or(("", raw));
    let version = version.trim();
    if !is_version_text(version) {
        return None;
    }
    if let Some(prefix) = wildcard_prefix(version) {
        // Only an exact match may hold a wildcard: `0.19.x` or `=0.19.x`.
        return matches!(operator, "" | "=").then(|| match prefix.is_empty() {
            true => Predicate::Any,
            false => Predicate::Prefix(prefix),
        });
    }
    match operator {
        // `^1.2.3`: from 1.2.3 within major 1; `~1.2.3`: within 1.2.
        "^" | "~" => Some(Predicate::Within {
            floor: version.to_owned(),
            prefix: release_parts(version, if operator == "^" { 1 } else { 2 })?,
        }),
        "" => Some(Predicate::Compare(vec![Equal], version.to_owned())),
        operator => operators
            .iter()
            .find(|(candidate, _)| *candidate == operator)
            .map(|(_, accepted)| Predicate::Compare(accepted.to_vec(), version.to_owned())),
    }
}

/// The first `count` release parts, when the version has them as numbers.
fn release_parts(version: &str, count: usize) -> Option<Vec<String>> {
    let (base, _) = split_version(version);
    let parts: Vec<String> = base.split('.').take(count).map(str::to_owned).collect();
    let numeric = parts.iter().all(|part| part.parse::<u64>().is_ok());
    (numeric && !parts.is_empty()).then_some(parts)
}

/// The parts before an `x`, `X` or `*` part, when the version has one and
/// nothing but numbers before it.
fn wildcard_prefix(version: &str) -> Option<Vec<String>> {
    let parts: Vec<&str> = version.split('.').collect();
    let wildcard = parts
        .iter()
        .position(|part| matches!(*part, "x" | "X" | "*"))?;
    let prefix = &parts[..wildcard];
    prefix
        .iter()
        .all(|part| part.parse::<u64>().is_ok())
        .then(|| prefix.iter().map(|part| (*part).to_owned()).collect())
}

fn is_version_text(version: &str) -> bool {
    version.starts_with(|c: char| c.is_ascii_digit())
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_' | '*'))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn met(alternatives: &[&str], version: &str) -> bool {
        LoaderRequirement::parse(alternatives)
            .unwrap()
            .is_met_by(&LoaderVersion::parse(version).unwrap())
    }

    #[test]
    fn a_minimum_version_rejects_older_loaders() {
        // The reported crash: Architectury 21.2.14 on Fabric Loader 0.19.3.
        assert!(!met(&[">=0.19.5"], "0.19.3"));
        assert!(met(&[">=0.19.5"], "0.19.5"));
        assert!(met(&[">=0.19.5"], "0.20.0"));
    }

    #[test]
    fn comparison_operators_follow_version_order() {
        assert!(met(&[">0.19.5"], "0.19.10"));
        assert!(!met(&[">0.19.5"], "0.19.5"));
        assert!(met(&["<0.20"], "0.19.9"));
        assert!(!met(&["<=0.19"], "0.19.1"));
        assert!(met(&["=0.19.3"], "0.19.3"));
        assert!(met(&["0.19.3"], "0.19.3"));
        assert!(!met(&["0.19.3"], "0.19.4"));
    }

    #[test]
    fn space_separated_predicates_all_hold() {
        assert!(met(&[">=0.19.5 <0.20"], "0.19.7"));
        assert!(!met(&[">=0.19.5 <0.20"], "0.20.0"));
    }

    #[test]
    fn any_alternative_is_enough() {
        assert!(met(&[">=0.20", "0.18.x"], "0.18.4"));
        assert!(!met(&[">=0.20", "0.18.x"], "0.19.0"));
    }

    #[test]
    fn wildcards_caret_and_tilde() {
        assert!(met(&["*"], "0.1.0"));
        assert!(met(&[], "0.1.0"));
        assert!(met(&["0.19.x"], "0.19.12"));
        assert!(!met(&["0.19.x"], "0.20.0"));
        assert!(met(&["^0.19.2"], "0.25.0"));
        assert!(!met(&["^0.19.2"], "0.19.1"));
        assert!(!met(&["^1.2.0"], "2.0.0"));
        assert!(met(&["~0.19.2"], "0.19.9"));
        assert!(!met(&["~0.19.2"], "0.20.0"));
    }

    #[test]
    fn build_metadata_is_ignored_and_pre_releases_sort_first() {
        assert!(met(&[">=0.19.5"], "0.19.5+build.1"));
        assert!(!met(&[">=0.19.5"], "0.19.5-beta.2"));
    }

    #[test]
    fn an_unreadable_requirement_is_not_enforced() {
        assert_eq!(LoaderRequirement::parse(&[">=banana"]), None);
        assert_eq!(LoaderRequirement::parse(&[">=0.19", "?"]), None);
        assert_eq!(LoaderRequirement::parse(&[">0.19.x"]), None);
    }

    #[test]
    fn the_text_round_trips() {
        let requirement = LoaderRequirement::parse(&[">=0.20", "0.18.x"]).unwrap();
        assert_eq!(requirement.as_str(), ">=0.20 || 0.18.x");
        assert_eq!(
            LoaderRequirement::from_text(requirement.as_str()),
            Some(requirement)
        );
    }

    #[test]
    fn missing_release_parts_count_as_zero() {
        // Fabric pads versions: `0.19` and `0.19.0` are the same release.
        assert_eq!(compare_loader_versions("0.19", "0.19.0"), Ordering::Equal);
        assert!(met(&["0.19"], "0.19.0"));
        assert!(met(&["=0.19"], "0.19.0"));
        assert!(met(&["<=0.19"], "0.19.0"));
        assert!(!met(&[">0.19"], "0.19.0"));
    }

    #[test]
    fn versions_order_numerically_with_pre_releases_below_releases() {
        assert_eq!(
            compare_loader_versions("0.19.10", "0.19.9"),
            Ordering::Greater
        );
        assert_eq!(
            compare_loader_versions("0.20.0-beta.10", "0.20.0"),
            Ordering::Less
        );
        assert_eq!(compare_loader_versions("1.0+a", "1.0+b"), Ordering::Equal);
    }
}
