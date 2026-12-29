//! Parameter lists; see the parent module.

#[allow(unused_imports)]
use super::{Kind, Param, p};

pub fn stated(id: &str) -> Option<&'static [Param]> {
    match id {
        _ => None,
    }
}
