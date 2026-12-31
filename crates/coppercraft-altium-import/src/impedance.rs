//! Rules that follow an impedance profile, in Altium's terms. CopperCraft names the profile
//! (`IMPEDANCEPROFILE=90R diff`); Altium marks the rule `IMPEDANCEPROFILEDRIVEN=TRUE`, points at a
//! profile of the layer stack by GUID (`IMPEDANCEPROFILEID`) and copies its target in ohms
//! (`IMPEDANCEPROFILEVALUE`). Writing adds Altium's keys next to ours; reading names the profile
//! for a rule that has only Altium's keys. The profiles themselves live in the Board6 record as
//! `V9_IMPEDANCEPROFILEn_*` keys.

use coppercraft_altium::pcb::PropRecord;
pub use coppercraft_model::impedance::profile_guid;
use coppercraft_model::impedance::{BASIS, ImpedanceProfile};
use coppercraft_model::rules::{Rule, RuleKind};

/// Put `profiles` in a Board6 record: id, name, target and whether it is a pair. Each profile's
/// widths per layer are in `V9_TRACEIMPEDANCEn_*` keys, written with the stack of a new file
/// (`writeback/stack_v8.rs`).
pub fn write_profiles(board: &mut PropRecord, profiles: &[ImpedanceProfile]) {
    for (i, p) in profiles.iter().enumerate() {
        let name = p.name.replace('|', "/");
        let k = |s: &str| format!("V9_IMPEDANCEPROFILE{i}_{s}");
        board.set(&k("ID"), &profile_guid(&p.name));
        board.set(&k("NAME"), &name);
        board.set(&k("DISPLAY_NAME"), &format!("{}{} ({name})", if p.differential { 'D' } else { 'S' }, p.target.round()));
        board.set(&k("IMPEDANCE"), &format!("{:.6}", p.target));
        board.set(&k("ISDIFFPAIR"), if p.differential { "TRUE" } else { "FALSE" });
    }
}

/// The profiles of a Board6 record with their Altium ids. A profile with no name takes its
/// display name.
pub fn read_profiles(board: &PropRecord) -> Vec<(String, ImpedanceProfile)> {
    let mut out = vec![];
    for i in 0.. {
        let k = |s: &str| format!("V9_IMPEDANCEPROFILE{i}_{s}");
        let Some(id) = board.get(&k("ID")) else { break };
        let name = board.get(&k("NAME")).filter(|n| !n.is_empty()).or_else(|| board.get(&k("DISPLAY_NAME"))).unwrap_or_default();
        let differential = board.get_bool(&k("ISDIFFPAIR")).unwrap_or(false);
        let target = board.get_f64(&k("IMPEDANCE")).unwrap_or(0.0);
        out.push((id, ImpedanceProfile { name, differential, target, ..Default::default() }));
    }
    out
}

/// Give every rule that names one of `profiles` Altium's keys for it. Rules naming no profile,
/// or one the board does not have, are left as they are. Our own key for the sizes goes.
pub fn to_altium(rules: &mut [Rule], profiles: &[ImpedanceProfile]) {
    for r in rules {
        r.remove(BASIS);
        let Some(p) = r.get("IMPEDANCEPROFILE").and_then(|n| profiles.iter().find(|p| p.name.eq_ignore_ascii_case(n))) else { continue };
        r.set("IMPEDANCEPROFILEDRIVEN", "TRUE");
        r.set("IMPEDANCEPROFILEID", profile_guid(&p.name));
        r.set("IMPEDANCEPROFILEVALUE", format!("{:.6}", p.target));
    }
}

/// Name the profile of every impedance-driven rule that has only Altium's keys: the profile whose
/// GUID it gives, else the one profile of the right kind (differential for a diff pair rule) with
/// its target. Returns the rules that stay unresolved, by name.
pub fn from_altium(rules: &mut [Rule], profiles: &[ImpedanceProfile]) -> Vec<String> {
    from_altium_ids(rules, profiles, &[])
}

/// As [`from_altium`], with the Altium ids of profiles read from the same file tried first.
pub fn from_altium_ids(rules: &mut [Rule], profiles: &[ImpedanceProfile], ids: &[(String, String)]) -> Vec<String> {
    let mut left = Vec::new();
    for r in rules {
        if r.get("IMPEDANCEPROFILE").is_some() || !r.get("IMPEDANCEPROFILEDRIVEN").is_some_and(|v| v.eq_ignore_ascii_case("TRUE")) {
            continue;
        }
        let id = r.get("IMPEDANCEPROFILEID").unwrap_or("");
        let value: Option<f64> = r.get("IMPEDANCEPROFILEVALUE").and_then(|v| v.trim().parse().ok());
        let diff = r.kind() == RuleKind::DiffPairsRouting;
        let by_value: Vec<&ImpedanceProfile> = profiles.iter().filter(|p| p.differential == diff && value.is_some_and(|v| (p.target - v).abs() < 0.01)).collect();
        let named = ids.iter().find(|(i, _)| i.eq_ignore_ascii_case(id)).and_then(|(_, n)| profiles.iter().find(|p| &p.name == n));
        let found = named.or_else(|| profiles.iter().find(|p| profile_guid(&p.name).eq_ignore_ascii_case(id))).or(match by_value[..] {
            [p] => Some(p),
            _ => None,
        });
        match found {
            Some(p) => r.set("IMPEDANCEPROFILE", p.name.clone()),
            None => left.push(r.name().to_string()),
        }
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(name: &str, differential: bool, target: f64) -> ImpedanceProfile {
        ImpedanceProfile { name: name.into(), differential, target, ..Default::default() }
    }

    #[test]
    fn impedance_rules_carry_altium_keys_both_ways() {
        let profiles = vec![profile("90R diff", true, 90.0), profile("50R", false, 50.0)];
        let mut rules = vec![Rule::new(RuleKind::DiffPairsRouting, "HS diff pair", 1), Rule::new(RuleKind::Width, "HS width", 1), Rule::new(RuleKind::Width, "Plain", 2)];
        rules[0].set("IMPEDANCEPROFILE", "90R diff");
        rules[1].set("IMPEDANCEPROFILE", "90r DIFF");
        to_altium(&mut rules, &profiles);
        assert_eq!(rules[0].get("IMPEDANCEPROFILEDRIVEN"), Some("TRUE"));
        assert_eq!(rules[0].get("IMPEDANCEPROFILEVALUE"), Some("90.000000"));
        assert_eq!(rules[0].get("IMPEDANCEPROFILEID"), rules[1].get("IMPEDANCEPROFILEID"));
        assert_eq!(rules[2].get("IMPEDANCEPROFILEDRIVEN"), None);

        // Read back with only Altium's keys: by GUID, then by target and kind.
        let mut back = rules.clone();
        for r in &mut back {
            r.remove("IMPEDANCEPROFILE");
        }
        assert!(from_altium(&mut back, &profiles).is_empty());
        assert_eq!(back[0].get("IMPEDANCEPROFILE"), Some("90R diff"));
        let mut native = Rule::new(RuleKind::Width, "Altium width", 1);
        native.set("IMPEDANCEPROFILEDRIVEN", "TRUE");
        native.set("IMPEDANCEPROFILEID", "{00000000-0000-0000-0000-000000000000}");
        native.set("IMPEDANCEPROFILEVALUE", "50.000000");
        let mut unknown = native.clone();
        unknown.set("NAME", "Odd");
        unknown.set("IMPEDANCEPROFILEVALUE", "75");
        let mut more = vec![native, unknown];
        assert_eq!(from_altium(&mut more, &profiles), vec!["Odd".to_string()]);
        assert_eq!(more[0].get("IMPEDANCEPROFILE"), Some("50R"));
    }

    #[test]
    fn profiles_go_through_a_board_record() {
        let profiles = vec![profile("90R diff", true, 90.0), profile("50R", false, 50.0)];
        let mut rec = PropRecord::from_pairs(&[("RECORD", "Board")]);
        write_profiles(&mut rec, &profiles);
        let back = read_profiles(&rec);
        assert_eq!(back.iter().map(|(_, p)| p.clone()).collect::<Vec<_>>(), profiles);
        assert_eq!(back[0].0, profile_guid("90R diff"));
        // An Altium rule pointing at the file's own id finds the profile by it.
        let mut r = Rule::new(RuleKind::Width, "W", 1);
        r.set("IMPEDANCEPROFILEDRIVEN", "TRUE");
        r.set("IMPEDANCEPROFILEID", "{ABC}");
        let ids = vec![("{abc}".to_string(), "50R".to_string())];
        let mut rules = vec![r];
        assert!(from_altium_ids(&mut rules, &profiles, &ids).is_empty());
        assert_eq!(rules[0].get("IMPEDANCEPROFILE"), Some("50R"));
    }
}
