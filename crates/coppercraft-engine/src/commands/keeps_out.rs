//! The `keeps_out` of `pcb.items.set`: which kinds of object a keepout keeps out.

use crate::{Error, Result};
use coppercraft_model::pcb::{self, Board, KeepOutKinds, KeptOut};
use coppercraft_model::Id;
use serde_json::{Value, json};

const NAMES: &str = "\"via\", \"track\", \"copper\", \"smd_pad\" and \"through_pad\"";

/// The kinds a caller named, each with whether it is kept out: a list names all that are, an object
/// changes only the ones in it.
pub(super) fn parse(v: &Value) -> Result<Vec<(KeptOut, bool)>> {
    let refused = || Error::Refused(format!("keeps_out is a list from {NAMES}, such as [\"via\"], or an object that changes some of them, such as {{\"track\": false}}; it got {v}"));
    let kind = |name: &Value| serde_json::from_value::<KeptOut>(name.clone()).map_err(|_| refused());
    match v {
        Value::Array(list) => {
            let on = list.iter().map(kind).collect::<Result<Vec<_>>>()?;
            Ok(KeptOut::ALL.iter().map(|k| (*k, on.contains(k))).collect())
        }
        Value::Object(map) => map.iter().map(|(name, on)| Ok((kind(&json!(name))?, on.as_bool().ok_or_else(refused)?))).collect(),
        _ => Err(refused()),
    }
}

/// Change what the free keepout `id` of `b` keeps out.
pub(super) fn apply(b: &mut Board, id: Id, change: &[(KeptOut, bool)]) -> Result<()> {
    let was = b.kept_out(None, id);
    let kinds: Vec<KeptOut> = KeptOut::ALL.into_iter().filter(|&k| change.iter().find(|c| c.0 == k).map_or_else(|| pcb::keeps_out(was, k), |c| c.1)).collect();
    if kinds.is_empty() {
        return Err(Error::Refused(format!("keepout {} would keep nothing out: leave it at least one of {NAMES}, or delete it with edit.delete", id.0)));
    }
    KeepOutKinds::set(&mut b.keepout_kinds, None, id, kinds);
    Ok(())
}
