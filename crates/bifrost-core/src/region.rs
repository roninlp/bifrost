//! Region grouping helpers: detect a coarse region from profile remarks/address
//! and generate policy groups per region.

use crate::model::{PolicyGroup, PolicyGroupKind, Profile};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy)]
pub struct RegionPreset {
    pub name: &'static str,
    /// Lowercase tokens: country/city names, ISO codes and flag emoji.
    pub aliases: &'static [&'static str],
}

/// Common region presets used for grouping. Ordered so longer names are
/// considered before shorter aliases.
pub const REGION_PRESETS: &[RegionPreset] = &[
    RegionPreset {
        name: "Hong Kong",
        aliases: &["hong kong", "hongkong", "🇭🇰", "hk", "hkg"],
    },
    RegionPreset {
        name: "Taiwan",
        aliases: &["taiwan", "taipei", "🇹🇼", "tw", "tpe"],
    },
    RegionPreset {
        name: "Singapore",
        aliases: &["singapore", "🇸🇬", "sg", "sin"],
    },
    RegionPreset {
        name: "Japan",
        aliases: &["japan", "tokyo", "osaka", "🇯🇵", "jp", "tyo", "kix"],
    },
    RegionPreset {
        name: "South Korea",
        aliases: &["south korea", "korea", "seoul", "🇰🇷", "kr", "icn"],
    },
    RegionPreset {
        name: "United States",
        aliases: &[
            "united states",
            "usa",
            "america",
            "los angeles",
            "san jose",
            "new york",
            "seattle",
            "chicago",
            "dallas",
            "🇺🇸",
            "us",
        ],
    },
    RegionPreset {
        name: "United Kingdom",
        aliases: &[
            "united kingdom",
            "england",
            "london",
            "manchester",
            "🇬🇧",
            "uk",
            "gb",
        ],
    },
    RegionPreset {
        name: "Germany",
        aliases: &[
            "germany",
            "frankfurt",
            "berlin",
            "munich",
            "🇩🇪",
            "de",
            "fra",
        ],
    },
    RegionPreset {
        name: "Netherlands",
        aliases: &["netherlands", "amsterdam", "🇳🇱", "nl", "ams"],
    },
    RegionPreset {
        name: "France",
        aliases: &["france", "paris", "marseille", "🇫🇷", "fr", "cdg"],
    },
    RegionPreset {
        name: "Switzerland",
        aliases: &["switzerland", "zurich", "🇨🇭", "ch", "zrh"],
    },
    RegionPreset {
        name: "Canada",
        aliases: &["canada", "toronto", "vancouver", "montreal", "🇨🇦", "ca", "yyz"],
    },
    RegionPreset {
        name: "Australia",
        aliases: &["australia", "sydney", "melbourne", "🇦🇺", "au", "syd"],
    },
    RegionPreset {
        name: "India",
        aliases: &["india", "mumbai", "delhi", "🇮🇳", "in", "bom"],
    },
    RegionPreset {
        name: "Russia",
        aliases: &["russia", "moscow", "st petersburg", "🇷🇺", "ru", "mow"],
    },
    RegionPreset {
        name: "Iran",
        aliases: &["iran", "tehran", "🇮🇷", "ir", "thr"],
    },
    RegionPreset {
        name: "Turkey",
        aliases: &["turkey", "türkiye", "istanbul", "🇹🇷", "tr", "ist"],
    },
    RegionPreset {
        name: "Brazil",
        aliases: &["brazil", "sao paulo", "🇧🇷", "br", "gru"],
    },
    RegionPreset {
        name: "United Arab Emirates",
        aliases: &["united arab emirates", "dubai", "🇦🇪", "ae", "dxb"],
    },
    RegionPreset {
        name: "Poland",
        aliases: &["poland", "warsaw", "🇵🇱", "pl", "waw"],
    },
    RegionPreset {
        name: "Sweden",
        aliases: &["sweden", "stockholm", "🇸🇪", "se", "arn"],
    },
    RegionPreset {
        name: "Italy",
        aliases: &["italy", "milan", "rome", "🇮🇹", "it", "mxp"],
    },
    RegionPreset {
        name: "Spain",
        aliases: &["spain", "madrid", "barcelona", "🇪🇸", "es", "mad"],
    },
];

fn is_token_char(c: char) -> bool {
    c.is_alphanumeric()
}

fn alias_matches(haystack: &str, alias: &str) -> bool {
    if alias.is_empty() {
        return false;
    }
    if !alias.is_ascii() {
        return haystack.contains(alias);
    }
    let mut from = 0usize;
    while let Some(pos) = haystack[from..].find(alias) {
        let start = from + pos;
        let end = start + alias.len();
        let before = haystack[..start].chars().next_back();
        let after = haystack[end..].chars().next();
        let left_ok = before.is_none_or(|c| !is_token_char(c));
        let right_ok = after.is_none_or(|c| !is_token_char(c));
        if left_ok && right_ok {
            return true;
        }
        from = end;
        if from >= haystack.len() {
            break;
        }
    }
    false
}

/// Canonical region name for arbitrary text (e.g. a profile remark).
pub fn detect_region_from_text(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    if lower.trim().is_empty() {
        return None;
    }
    for preset in REGION_PRESETS {
        for alias in preset.aliases {
            if alias_matches(&lower, alias) {
                return Some(preset.name.to_string());
            }
        }
    }
    None
}

/// Detect the region of a profile from its explicit `region` field, then its
/// remarks. Returns `None` when no preset token is found.
pub fn detect_region(profile: &Profile) -> Option<String> {
    if let Some(explicit) = profile
        .region
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(canonical) = detect_region_from_text(explicit) {
            return Some(canonical);
        }
        return Some(explicit.to_string());
    }
    detect_region_from_text(&profile.remarks)
        .or_else(|| detect_region_from_text(&profile.address))
}

/// Group profiles by detected region. Members are profile ids (or computed ids
/// when empty), in input order.
pub fn group_profiles_by_region(profiles: &[Profile]) -> BTreeMap<String, Vec<String>> {
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in profiles {
        let Some(region) = detect_region(p) else {
            continue;
        };
        let id = if p.id.trim().is_empty() {
            p.compute_id()
        } else {
            p.id.trim().to_string()
        };
        let entry = groups.entry(region).or_default();
        if !entry.contains(&id) {
            entry.push(id);
        }
    }
    groups
}

/// Generate one policy group per detected region (regions with at least one
/// profile). `kind` is typically Selector or UrlTest.
pub fn generate_region_policy_groups(
    profiles: &[Profile],
    kind: PolicyGroupKind,
) -> Vec<PolicyGroup> {
    group_profiles_by_region(profiles)
        .into_iter()
        .filter(|(_, members)| !members.is_empty())
        .map(|(region, members)| PolicyGroup::new(region, kind, members).with_id())
        .collect()
}

/// Generate a policy group for a single region (members matching `region`,
/// matched case-insensitively against detected region names).
pub fn generate_policy_group_for_region(
    profiles: &[Profile],
    region: &str,
    name: Option<&str>,
    kind: PolicyGroupKind,
) -> Option<PolicyGroup> {
    let needle = region.trim().to_lowercase();
    if needle.is_empty() {
        return None;
    }
    let members: Vec<String> = profiles
        .iter()
        .filter(|p| {
            detect_region(p)
                .map(|r| r.to_lowercase() == needle || r.to_lowercase().contains(&needle))
                .unwrap_or(false)
        })
        .map(|p| {
            if p.id.trim().is_empty() {
                p.compute_id()
            } else {
                p.id.trim().to_string()
            }
        })
        .collect();
    if members.is_empty() {
        return None;
    }
    let group_name = name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            REGION_PRESETS
                .iter()
                .find(|p| p.name.to_lowercase().contains(&needle))
                .map(|p| p.name.to_string())
                .unwrap_or_else(|| region.trim().to_string())
        });
    Some(PolicyGroup::new(group_name, kind, members).with_id())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Protocol, TlsMode};

    fn node(remarks: &str) -> Profile {
        Profile {
            remarks: remarks.into(),
            protocol: Protocol::Vless,
            address: "203.0.113.10".into(),
            port: 443,
            tls: TlsMode::Tls,
            ..Profile::default()
        }
    }

    #[test]
    fn detects_common_regions_and_avoids_false_short_matches() {
        assert_eq!(detect_region(&node("Tokyo · Edge 01")), Some("Japan".into()));
        assert_eq!(detect_region(&node("HK Premium")), Some("Hong Kong".into()));
        assert_eq!(detect_region(&node("🇸🇬 SG-02")), Some("Singapore".into()));
        assert_eq!(detect_region(&node("Frankfurt 1")), Some("Germany".into()));
        assert_eq!(detect_region(&node("US East")), Some("United States".into()));
        assert_eq!(
            detect_region(&node("Los Angeles Relay")),
            Some("United States".into())
        );
        // "in" inside a word must not match India; "plus" must not match US.
        assert_eq!(detect_region(&node("Plus Node")), None);
        assert_eq!(detect_region(&node("Berlin")), Some("Germany".into()));
        let mut explicit = node("Edge 01");
        explicit.region = Some("mars".into());
        assert_eq!(detect_region(&explicit), Some("mars".into()));
        let mut canonical = node("Edge 01");
        canonical.region = Some("jp".into());
        assert_eq!(detect_region(&canonical), Some("Japan".into()));
    }

    #[test]
    fn generates_region_groups_with_members() {
        let mut a = node("Tokyo A");
        a.assign_id();
        let mut b = node("Osaka B");
        b.port = 8443;
        b.assign_id();
        let mut c = node("Frankfurt C");
        c.port = 9443;
        c.assign_id();
        let mut unknown = node("Mystery");
        unknown.port = 10443;
        unknown.assign_id();
        let profiles = vec![a.clone(), b.clone(), c.clone(), unknown];
        let groups = generate_region_policy_groups(&profiles, PolicyGroupKind::UrlTest);
        assert_eq!(groups.len(), 2);
        let japan = groups.iter().find(|g| g.name == "Japan").unwrap();
        assert_eq!(japan.kind, PolicyGroupKind::UrlTest);
        assert_eq!(japan.members, vec![a.id.clone(), b.id.clone()]);

        let only = generate_policy_group_for_region(
            &profiles,
            "germany",
            Some("EU Edge"),
            PolicyGroupKind::Selector,
        )
        .unwrap();
        assert_eq!(only.name, "EU Edge");
        assert_eq!(only.members, vec![c.id.clone()]);
        assert!(generate_policy_group_for_region(&profiles, "nowhere", None, PolicyGroupKind::Selector).is_none());
    }
}
