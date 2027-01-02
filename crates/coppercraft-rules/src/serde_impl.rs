//! Serde for [`Rule`]: a list of `"KEY=VALUE"` strings in record order, so a rule is one compact,
//! readable, lossless line in Coppercraft's text formats (`{"rule":["RULEKIND=Clearance",...]}`).

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::rule::Rule;

impl Serialize for Rule {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let v: Vec<String> = self.props().iter().map(|(k, v)| format!("{k}={v}")).collect();
        v.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Rule {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Rule, D::Error> {
        let v = Vec::<String>::deserialize(d)?;
        let mut pairs = Vec::with_capacity(v.len());
        for s in v {
            let (k, val) = s.split_once('=').ok_or_else(|| serde::de::Error::custom(format!("rule property `{s}` has no `=`")))?;
            pairs.push((k.to_string(), val.to_string()));
        }
        Ok(Rule::from_props(&pairs))
    }
}
