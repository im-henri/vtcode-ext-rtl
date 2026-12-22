//! What an answer lacked. A lookup that finds nothing notes the name, and the
//! host then searches the whole workspace for it, loads those files and asks
//! again. Each name is searched for once until files change. Hosts without
//! on-demand sources never see a request for more.
use super::syntax;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashSet};
use vtcode_extension_api::language::{Look, needs};

/// The host looks for up to 512 names at a time.
const WORDS: usize = 400;

#[derive(Default)]
pub(super) struct Demand {
    offered: bool,
    active: Cell<bool>,
    searched: HashSet<(Look, String)>,
    wanted: RefCell<[BTreeSet<String>; 4]>,
}

/// In this order: an instance cannot be judged without its module.
const LOOKS: [Look; 4] = [Look::Definitions, Look::Instances, Look::Uses, Look::Text];

impl Demand {
    pub fn offer(&mut self, params: &Value) {
        self.offered = params["vtcode"]["onDemand"] == true;
    }

    pub fn offered(&self) -> bool {
        self.offered
    }

    pub fn searched(&mut self, params: &Value) {
        if params["reset"] == true {
            self.searched.clear();
        }
        let Ok(look) = serde_json::from_value::<Look>(params["look"].clone()) else {
            return;
        };
        for word in params["words"].as_array().into_iter().flatten() {
            if let Some(word) = word.as_str() {
                self.searched.insert((look, word.to_ascii_lowercase()));
            }
        }
    }

    /// Start answering a request. `last` must do with what is there.
    pub fn begin(&self, last: bool) {
        self.active.set(self.offered && !last);
        for names in self.wanted.borrow_mut().iter_mut() {
            names.clear();
        }
    }

    pub fn want(&self, look: Look, name: &str) {
        if !self.active.get() || name.len() > 200 {
            return;
        }
        if look != Look::Text
            && (!syntax::identifier(name)
                || name.starts_with(['$', '\\'])
                || syntax::reserved(name))
        {
            return;
        }
        let name = name.to_ascii_lowercase();
        let known = (look, name);
        if self.searched.contains(&known) {
            return;
        }
        let slot = LOOKS.iter().position(|l| *l == look).unwrap();
        let wanted = &mut self.wanted.borrow_mut()[slot];
        if wanted.len() < WORDS {
            wanted.insert(known.1);
        }
    }

    /// Run `f` without asking for more, for details that can be left out.
    pub fn quietly<T>(&self, f: impl FnOnce() -> T) -> T {
        let active = self.active.replace(false);
        let result = f();
        self.active.set(active);
        result
    }

    pub fn take(&self) -> Option<Value> {
        let wanted = self.wanted.borrow();
        let (look, names) = LOOKS
            .iter()
            .zip(wanted.iter())
            .find(|(_, n)| !n.is_empty())?;
        Some(needs(*look, &names.iter().cloned().collect::<Vec<_>>()))
    }
}
