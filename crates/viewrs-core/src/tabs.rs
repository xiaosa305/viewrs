use crate::stars::path_key;
use std::path::{Path, PathBuf};

pub const MAX_TABS: usize = 16;

#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash)]
pub struct TabId(u64);

#[derive(Debug, Eq, PartialEq)]
pub struct TabLimitReached;

#[derive(Debug)]
pub struct TabEntry {
    pub id: TabId,
    pub path: PathBuf,
    pub dirty: bool,
}

#[derive(Debug, Default)]
pub struct TabManager {
    entries: Vec<TabEntry>,
    active: Option<TabId>,
    next_id: u64,
}

impl TabManager {
    pub fn entries(&self) -> &[TabEntry] {
        &self.entries
    }
    pub fn active(&self) -> Option<TabId> {
        self.active
    }

    pub fn find(&self, path: &Path) -> Option<TabId> {
        let key = path_key(path);
        self.entries
            .iter()
            .find(|entry| path_key(&entry.path) == key)
            .map(|entry| entry.id)
    }

    pub fn replace_path(&mut self, id: TabId, path: &Path) -> bool {
        let Some(index) = self.index(id) else {
            return false;
        };
        if self.find(path).is_some_and(|other| other != id) {
            return false;
        }
        self.entries[index].path = path.into();
        true
    }

    pub fn open(&mut self, path: &Path) -> Result<TabId, TabLimitReached> {
        if let Some(id) = self.find(path) {
            self.active = Some(id);
            return Ok(id);
        }
        if self.entries.len() == MAX_TABS {
            return Err(TabLimitReached);
        }
        let id = TabId(self.next_id);
        self.next_id = self.next_id.checked_add(1).ok_or(TabLimitReached)?;
        self.entries.push(TabEntry {
            id,
            path: path.into(),
            dirty: false,
        });
        self.active = Some(id);
        Ok(id)
    }

    fn index(&self, id: TabId) -> Option<usize> {
        self.entries.iter().position(|entry| entry.id == id)
    }

    pub fn activate(&mut self, id: TabId) -> bool {
        if self.index(id).is_none() {
            return false;
        }
        self.active = Some(id);
        true
    }

    pub fn switch(&mut self, delta: isize) -> Option<TabId> {
        let current = self.index(self.active?)?;
        let count = self.entries.len();
        let target = (current + delta.rem_euclid(count as isize) as usize) % count;
        self.active = Some(self.entries[target].id);
        self.active
    }

    pub fn reorder(&mut self, id: TabId, target: usize) -> bool {
        let Some(index) = self.index(id) else {
            return false;
        };
        if target >= self.entries.len() {
            return false;
        }
        let entry = self.entries.remove(index);
        self.entries.insert(target, entry);
        true
    }

    /// The host confirms unsaved changes before closing.
    pub fn close(&mut self, id: TabId) -> Option<TabEntry> {
        let index = self.index(id)?;
        let entry = self.entries.remove(index);
        if self.active == Some(id) {
            self.active = self
                .entries
                .get(index)
                .or_else(|| self.entries.last())
                .map(|entry| entry.id);
        }
        Some(entry)
    }

    pub fn set_dirty(&mut self, id: TabId, dirty: bool) -> bool {
        let Some(index) = self.index(id) else {
            return false;
        };
        self.entries[index].dirty = dirty;
        true
    }

    pub fn dirty_tabs(&self) -> impl Iterator<Item = &TabEntry> {
        self.entries.iter().filter(|entry| entry.dirty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_reuses_tabs_even_at_capacity() {
        let mut tabs = TabManager::default();
        let first = tabs.open(Path::new("0")).unwrap();
        for i in 1..MAX_TABS {
            tabs.open(Path::new(&i.to_string())).unwrap();
        }
        assert_eq!(tabs.open(Path::new("extra")), Err(TabLimitReached));
        assert_eq!(tabs.open(Path::new("0")), Ok(first));
        assert_eq!(tabs.active(), Some(first));
        assert_eq!(tabs.entries().len(), MAX_TABS);
        assert!(!tabs.replace_path(first, Path::new("1")));
        assert!(tabs.replace_path(first, Path::new("next")));
        assert_eq!(tabs.find(Path::new("next")), Some(first));
        assert_eq!(tabs.find(Path::new("0")), None);
    }

    #[test]
    fn stable_ids_dirty_order_and_close_focus() {
        let mut tabs = TabManager::default();
        let [a, b, c] = ["a", "b", "c"].map(|name| tabs.open(Path::new(name)).unwrap());
        assert!(tabs.set_dirty(a, true) && tabs.set_dirty(c, true));
        assert!(tabs.reorder(c, 0));
        assert_eq!(tabs.dirty_tabs().map(|e| e.id).collect::<Vec<_>>(), [c, a]);
        assert_eq!(tabs.switch(-1), Some(b));
        assert!(tabs.activate(a));
        tabs.close(a);
        assert_eq!(tabs.active(), Some(b));
        tabs.close(b);
        assert_eq!(tabs.active(), Some(c));
        tabs.close(c);
        assert_eq!(tabs.active(), None);
        assert_eq!(tabs.switch(1), None);
    }
}
