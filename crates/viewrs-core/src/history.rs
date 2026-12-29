use std::collections::VecDeque;

pub const DEFAULT_MAX_BYTES: usize = 256 * 1024 * 1024;
pub const DEFAULT_MAX_STEPS: Option<usize> = Some(100);

/// 可在同一目标上反复执行和撤销的命令。
/// 若 apply 或 undo 返回错误，命令须自行保证自身和目标均恢复到调用前的状态。
pub trait Command<Target> {
    type Error;

    /// 首次执行或重做。
    fn apply(&mut self, target: &mut Target) -> Result<(), Self::Error>;

    /// 将目标恢复到执行前的状态。
    fn undo(&mut self, target: &mut Target) -> Result<(), Self::Error>;

    /// 当前持有的堆内存估算值，交换缓冲区后可能变化。
    fn estimated_bytes(&self) -> usize;

    /// next 已成功执行。返回 true 时，self 须能一次撤销和重做两次变更，
    /// next 将被丢弃。返回 false 时，两个命令都须保持原状。
    fn try_merge(&mut self, _next: &mut Self) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryLimits {
    /// 设为 0 时禁用历史，包括估算为零字节的命令。
    pub max_bytes: usize,
    /// 撤销与重做的总条目上限。None 不限步数，Some(0) 禁用历史。
    pub max_steps: Option<usize>,
}

impl HistoryLimits {
    pub fn new(max_bytes: usize, max_steps: Option<usize>) -> Self {
        Self {
            max_bytes,
            max_steps,
        }
    }

    fn disabled(self) -> bool {
        self.max_bytes == 0 || self.max_steps == Some(0)
    }
}

impl Default for HistoryLimits {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_BYTES, DEFAULT_MAX_STEPS)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryStats {
    pub undo_count: usize,
    pub redo_count: usize,
    pub current_bytes: usize,
    pub max_bytes: usize,
    pub max_steps: Option<usize>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecuteOutcome {
    Recorded,
    Merged,
    /// 变更已生效，但历史被禁用或单条命令超限，旧历史也已清空。
    AppliedWithoutHistory,
}

struct HistoryEntry<C> {
    command: C,
    accounted_bytes: usize,
    revision: u64,
}

impl<C> HistoryEntry<C> {
    // 裁剪前的临时总额可能超过 usize，提前饱和会少计淘汰后的剩余字节。
    fn update_bytes<T>(&mut self, total: usize) -> u128
    where
        C: Command<T>,
    {
        let other_bytes = total.saturating_sub(self.accounted_bytes);
        self.accounted_bytes = self.command.estimated_bytes();
        (other_bytes as u128).saturating_add(self.accounted_bytes as u128)
    }
}

/// 单个文档的命令历史。游标之前可撤销，游标及之后可重做。
pub struct CommandStack<C> {
    entries: VecDeque<HistoryEntry<C>>,
    cursor: usize,
    next_revision: u64,
    base_revision: u64,
    saved_revision: Option<u64>,
    current_bytes: usize,
    limits: HistoryLimits,
}

impl<C> Default for CommandStack<C> {
    fn default() -> Self {
        Self::with_default_limits()
    }
}

impl<C> CommandStack<C> {
    pub fn new(limits: HistoryLimits) -> Self {
        Self {
            entries: VecDeque::new(),
            cursor: 0,
            next_revision: 1,
            base_revision: 0,
            saved_revision: Some(0),
            current_bytes: 0,
            limits,
        }
    }

    pub fn with_default_limits() -> Self {
        Self::new(HistoryLimits::default())
    }

    pub fn limits(&self) -> HistoryLimits {
        self.limits
    }

    pub fn stats(&self) -> HistoryStats {
        HistoryStats {
            undo_count: self.undo_len(),
            redo_count: self.redo_len(),
            current_bytes: self.current_bytes,
            max_bytes: self.limits.max_bytes,
            max_steps: self.limits.max_steps,
        }
    }

    pub fn can_undo(&self) -> bool {
        self.cursor > 0
    }

    pub fn can_redo(&self) -> bool {
        self.cursor < self.len()
    }

    pub fn undo_len(&self) -> usize {
        self.cursor
    }

    pub fn redo_len(&self) -> usize {
        self.len() - self.cursor
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn current_bytes(&self) -> usize {
        self.current_bytes
    }

    /// 新建分支时会保留的撤销记录字节数，不含即将被截断的重做记录。
    pub fn undo_bytes(&self) -> usize {
        self.entries
            .iter()
            .take(self.cursor)
            .map(|entry| entry.accounted_bytes)
            .sum()
    }

    /// 修订号仅用于当前历史。编号耗尽时会按顺序重编号所有可达状态。
    pub fn current_revision(&self) -> u64 {
        if self.can_undo() {
            self.entries[self.cursor - 1].revision
        } else {
            self.base_revision
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.saved_revision != Some(self.current_revision())
    }

    pub fn mark_saved(&mut self) {
        self.saved_revision = Some(self.current_revision());
    }

    /// 丢弃撤销和重做记录，保留当前修订号及脏状态。仅当前修订上的保存点仍然可达。
    pub fn clear(&mut self) {
        self.base_revision = self.current_revision();
        if self.saved_revision != Some(self.base_revision) {
            self.saved_revision = None;
        }
        self.entries.clear();
        self.cursor = 0;
        self.current_bytes = 0;
    }

    pub fn set_limits(&mut self, limits: HistoryLimits) {
        self.limits = limits;
        self.trim(self.current_bytes as u128);
    }

    pub fn execute<T>(&mut self, mut command: C, target: &mut T) -> Result<ExecuteOutcome, C::Error>
    where
        C: Command<T>,
    {
        command.apply(target)?;
        let accounted_bytes = command.estimated_bytes();
        while self.can_redo() {
            let bytes = self.remove_farthest_redo();
            self.current_bytes = self.current_bytes.saturating_sub(bytes);
        }
        let revision = self.allocate_revision();
        if self.limits.disabled() || accounted_bytes > self.limits.max_bytes {
            self.clear();
            self.base_revision = revision;
            self.saved_revision = None;
            return Ok(ExecuteOutcome::AppliedWithoutHistory);
        }

        if let Some(top) = self.entries.back_mut()
            && self.saved_revision != Some(top.revision)
            && top.command.try_merge(&mut command)
        {
            let total = top.update_bytes::<T>(self.current_bytes);
            top.revision = revision;
            self.trim(total);
            return Ok(if self.is_empty() {
                ExecuteOutcome::AppliedWithoutHistory
            } else {
                ExecuteOutcome::Merged
            });
        }

        self.entries.push_back(HistoryEntry {
            command,
            accounted_bytes,
            revision,
        });
        self.cursor += 1;
        self.trim((self.current_bytes as u128).saturating_add(accounted_bytes as u128));
        Ok(ExecuteOutcome::Recorded)
    }

    pub fn undo<T>(&mut self, target: &mut T) -> Result<bool, C::Error>
    where
        C: Command<T>,
    {
        if !self.can_undo() {
            return Ok(false);
        }
        let entry = &mut self.entries[self.cursor - 1];
        entry.command.undo(target)?;
        let total = entry.update_bytes::<T>(self.current_bytes);
        self.cursor -= 1;
        self.trim(total);
        Ok(true)
    }

    pub fn redo<T>(&mut self, target: &mut T) -> Result<bool, C::Error>
    where
        C: Command<T>,
    {
        let Some(entry) = self.entries.get_mut(self.cursor) else {
            return Ok(false);
        };
        entry.command.apply(target)?;
        let total = entry.update_bytes::<T>(self.current_bytes);
        self.cursor += 1;
        self.trim(total);
        Ok(true)
    }

    fn allocate_revision(&mut self) -> u64 {
        if self.next_revision == u64::MAX {
            let saved = self.saved_revision;
            self.saved_revision = (saved == Some(self.base_revision)).then_some(0);
            self.base_revision = 0;
            self.next_revision = 1;
            for entry in &mut self.entries {
                if saved == Some(entry.revision) {
                    self.saved_revision = Some(self.next_revision);
                }
                entry.revision = self.next_revision;
                self.next_revision = self.next_revision.saturating_add(1);
            }
        }
        let revision = self.next_revision;
        self.next_revision = revision.saturating_add(1);
        revision
    }

    fn remove_farthest_redo(&mut self) -> usize {
        let Some(entry) = self.entries.pop_back() else {
            return 0;
        };
        if self.saved_revision == Some(entry.revision) {
            self.saved_revision = None;
        }
        entry.accounted_bytes
    }

    fn trim(&mut self, mut total: u128) {
        while !self.is_empty()
            && (self.limits.disabled()
                || total > self.limits.max_bytes as u128
                || self.limits.max_steps.is_some_and(|max| self.len() > max))
        {
            let bytes = if self.can_undo() {
                let Some(entry) = self.entries.pop_front() else {
                    break;
                };
                self.cursor -= 1;
                // 新基点仍可达，只有旧基点在本次淘汰后消失。
                if self.saved_revision == Some(self.base_revision) {
                    self.saved_revision = None;
                }
                self.base_revision = entry.revision;
                entry.accounted_bytes
            } else {
                self.remove_farthest_redo()
            };
            total = total.saturating_sub(bytes as u128);
        }
        self.current_bytes = total as usize;
    }
}

#[cfg(test)]
mod tests;
