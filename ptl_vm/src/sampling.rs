//! P10 source-site cache. Only constructed inside a profile session.
use crate::Proto;
use ptl_tensor::profile::{self, Site};
use std::collections::HashMap;
#[derive(Default)]
pub(crate) struct Sampler { sites: HashMap<usize, Vec<usize>>, ticks: u32 }
impl Sampler {
    fn site(&mut self, p: &Proto, pc: usize) -> usize {
        let key = p as *const Proto as usize;
        let ids = self.sites.entry(key).or_insert_with(|| {
            let _pause = profile::metadata();
            p.spans.iter().map(|s| profile::register(Site { sym: p.name.clone(), file: p.file.clone(),
                line: s.line.max(1) as usize, col: s.col.max(1) as usize })).collect()
        });
        ids.get(pc).copied().unwrap_or(0)
    }
    pub fn observe<'a>(&mut self, p: &Proto, pc: usize, frames: impl Iterator<Item = (&'a Proto, usize)>) {
        let id = self.site(p, pc);
        self.ticks = self.ticks.wrapping_add(1);
        if pc == 0 { profile::call(id); }
        // Source stacks are needed only when the sampler polls, or enters a callee.
        if self.ticks & 127 == 0 || pc == 0 {
            let _pause = profile::metadata();
            let ids = frames.map(|(p, pc)| self.site(p, pc.saturating_sub(1))).collect::<Vec<_>>();
            profile::stack(&ids);
        }
        profile::at(id);
    }
}
