//! Call counts and times of the program's own functions, for `cProfile`. The clock is the
//! engine's step count, so a profile is the same on every run.
use std::collections::HashMap;

/// Engine steps in one profiler second.
pub const PER_SECOND: f64 = 1e8;

#[derive(Clone)]
pub struct Row { pub module: u32, pub line: u32, pub name: String, pub calls: u64, pub primitive: u64, pub own: i64, pub total: i64, active: u32 }

#[derive(Clone, Default)]
pub struct Prof {
    /// Steps granted since the start; less the unspent ones, this is the clock.
    pub granted: i64,
    index: HashMap<(usize, usize, u32), usize>,
    pub rows: Vec<Row>,
    /// (row, call depth, start, time in callees)
    stack: Vec<(usize, usize, i64, i64)>,
}
impl Prof {
    pub fn new(fuel: i64) -> Prof { Prof { granted: fuel, ..Default::default() } }
    pub fn enter(&mut self, key: (usize, usize, u32), depth: usize, fuel: i64, row: impl FnOnce() -> (u32, String)) {
        let now = self.granted - fuel;
        let rows = &mut self.rows;
        let i = *self.index.entry(key).or_insert_with(|| {
            let (line, name) = row();
            rows.push(Row { module: key.2, line, name, calls: 0, primitive: 0, own: 0, total: 0, active: 0 });
            rows.len() - 1
        });
        let r = &mut self.rows[i];
        r.calls += 1;
        if r.active == 0 { r.primitive += 1 }
        r.active += 1;
        self.stack.push((i, depth, now, 0));
    }
    pub fn exit(&mut self, depth: usize, fuel: i64) {
        // frames that were running before the profiler started have no entry
        if self.stack.last().is_none_or(|top| top.1 != depth) { return }
        let Some((i, _, start, inner)) = self.stack.pop() else { return };
        let spent = self.granted - fuel - start;
        let r = &mut self.rows[i];
        r.own += spent - inner;
        r.active -= 1;
        if r.active == 0 { r.total += spent }
        if let Some(up) = self.stack.last_mut() { up.3 += spent }
    }
    /// Close what is still running.
    pub fn finish(&mut self, fuel: i64) {
        while let Some(top) = self.stack.last() { let depth = top.1; self.exit(depth, fuel) }
    }
}
