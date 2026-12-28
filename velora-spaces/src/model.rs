//! Which spaces there are and which windows each one has. Nothing here touches the screen.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A window, by its handle.
pub type Id = isize;

/// Left, top, right and bottom.
pub type Rect4 = [i32; 4];

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Placed {
    /// The space it belongs to, by its name.
    pub space: u32,
    /// Its process, because Windows gives old handles to new windows.
    pub pid: u32,
    /// Where it goes on screen, while it waits out of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<Rect4>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Model {
    /// From left to right. Each number is a name that never changes.
    pub spaces: Vec<u32>,
    pub current: usize,
    pub windows: HashMap<Id, Placed>,
}

impl Default for Model {
    fn default() -> Self {
        Self { spaces: vec![1], current: 0, windows: HashMap::new() }
    }
}

/// More would not fit in the overview.
pub const MOST: usize = 9;

impl Model {
    /// What was saved, if it makes sense.
    pub fn read(text: &str) -> Option<Self> {
        let mut model: Self = serde_json::from_str(text).ok()?;
        model.spaces.dedup();
        model.spaces.truncate(MOST);
        let names = model.spaces.clone();
        model.windows.retain(|_, w| names.contains(&w.space));
        (model.current < model.spaces.len()).then_some(model)
    }

    pub fn write(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Forgets the windows that are gone, and gives new ones to the space on screen.
    pub fn sync(&mut self, alive: &[(Id, u32)]) {
        let now: HashMap<Id, u32> = alive.iter().copied().collect();
        self.windows.retain(|id, w| now.get(id) == Some(&w.pid));
        let here = self.spaces[self.current];
        for (id, pid) in alive {
            self.windows.entry(*id).or_insert(Placed { space: here, pid: *pid, home: None });
        }
    }

    pub fn index_of(&self, id: Id) -> Option<usize> {
        let space = self.windows.get(&id)?.space;
        self.spaces.iter().position(|s| *s == space)
    }

    pub fn is_here(&self, id: Id) -> bool {
        self.index_of(id).is_none_or(|i| i == self.current)
    }

    /// A new space at the end. Returns its place.
    pub fn add(&mut self) -> Option<usize> {
        if self.spaces.len() >= MOST {
            return None;
        }
        let name = (1..).find(|n| !self.spaces.contains(n))?;
        self.spaces.push(name);
        Some(self.spaces.len() - 1)
    }

    /// Takes a space out. Its windows go to the one beside it.
    pub fn remove(&mut self, index: usize) -> bool {
        if self.spaces.len() < 2 || index >= self.spaces.len() {
            return false;
        }
        let gone = self.spaces.remove(index);
        let heir = self.spaces[index.saturating_sub(1)];
        self.windows.values_mut().filter(|w| w.space == gone).for_each(|w| w.space = heir);
        if self.current > index || self.current == self.spaces.len() || self.current == index && index > 0 {
            self.current -= 1;
        }
        true
    }

    pub fn send(&mut self, id: Id, index: usize) {
        if let (Some(window), Some(space)) = (self.windows.get_mut(&id), self.spaces.get(index)) {
            window.space = *space;
        }
    }

    /// The space beside the current one, if there is one.
    pub fn beside(&self, step: i32) -> Option<usize> {
        let to = self.current as i32 + step;
        (0..self.spaces.len() as i32).contains(&to).then_some(to as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Model {
        let mut m = Model::default();
        m.sync(&[(10, 1), (11, 1), (12, 2)]);
        m.add();
        m.add();
        m
    }

    #[test]
    fn new_windows_stay_where_the_user_is() {
        let mut m = model();
        assert_eq!(m.spaces, [1, 2, 3]);
        m.current = 1;
        m.sync(&[(10, 1), (12, 2), (13, 5)]);
        assert_eq!((m.index_of(10), m.index_of(11), m.index_of(13)), (Some(0), None, Some(1)));
        assert!(m.is_here(13) && !m.is_here(10) && m.is_here(999));
        // The same handle for a window of another program.
        m.sync(&[(10, 9)]);
        assert_eq!(m.index_of(10), Some(1));
    }

    #[test]
    fn windows_of_a_removed_space_go_to_the_one_beside() {
        let mut m = model();
        m.send(12, 2);
        m.current = 2;
        assert!(m.remove(2));
        assert_eq!((m.current, m.index_of(12)), (1, Some(1)));
        assert!(m.remove(0));
        assert_eq!((m.spaces.clone(), m.current, m.index_of(10)), (vec![2], 0, Some(0)));
        assert!(!m.remove(0));
        // The name is free again.
        assert_eq!(m.add(), Some(1));
        assert_eq!(m.spaces, [2, 1]);
    }

    #[test]
    fn removing_one_does_not_move_the_user() {
        let mut m = model();
        m.current = 2;
        m.remove(0);
        assert_eq!(m.spaces[m.current], 3);
        m.current = 0;
        m.remove(1);
        assert_eq!(m.spaces[m.current], 2);
    }

    #[test]
    fn it_survives_being_saved() {
        let mut m = model();
        m.windows.get_mut(&11).unwrap().home = Some([1, 2, 3, 4]);
        assert_eq!(Model::read(&m.write()), Some(m));
        assert_eq!(Model::read(r#"{"spaces":[1],"current":4,"windows":{}}"#), None);
        assert_eq!(Model::read("nonsense"), None);
    }

    #[test]
    fn there_is_nothing_beyond_the_ends() {
        let mut m = model();
        assert_eq!((m.beside(-1), m.beside(1)), (None, Some(1)));
        m.current = 2;
        assert_eq!(m.beside(1), None);
    }
}
