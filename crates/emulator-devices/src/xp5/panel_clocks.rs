//! XP5 panel pixel-clock PLL state that the panel PLL registers and the clock gates share.
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{AtomicU64, Ordering},
};

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub struct Pll {
    pub n: u32,
    pub fraction: u32,
    pub dividers: [u32; 4],
    pub request: u32,
    pub generation: u64,
}
#[derive(Default, Serialize, Deserialize)]
pub struct State {
    pub plls: [Pll; 4],
    pub selector: u32,
}
#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    requests: [AtomicU64; 4],
}
#[derive(Clone, Default)]
pub struct Clocks(Arc<Shared>);
impl Clocks {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap()
    }
    pub fn selector(&self, value: u32) {
        self.lock().selector = value & 1;
    }

    /// Publish a request and the tick at which it must be settled. The
    /// caller holds the state lock while changing the modeled request.
    pub fn publish_request(&self, bank: usize, request: u32, deadline: u64) {
        let value = deadline
            .checked_mul(8)
            .filter(|_| request < 8)
            .map_or(0, |deadline| deadline | u64::from(request));
        self.0.requests[bank].store(value, Ordering::Release);
    }

    pub fn published_request(&self, bank: usize, tick: u64) -> Option<(u32, u64)> {
        let value = self.0.requests[bank].load(Ordering::Acquire);
        let deadline = value >> 3;
        (tick < deadline).then_some(((value & 7) as u32, deadline))
    }
    /// The XP5 display clock tree as the stock pixel-clock query computes it,
    /// in float32 MHz with low-byte divider reads. Every XP5 firmware modeled
    /// so far carries the same query. Bank 1 is PLL 0 times 12 over its
    /// divider; bank 0 is PLLs 2 and 3 over their dividers times 24 or 48 by
    /// the selector. Fractional PLL words are retained but the query does not
    /// incorporate them.
    pub fn pixel_hz(&self, bank: usize) -> Result<f64, String> {
        let s = self.lock();
        let ratio = |p: Pll| p.n as f32 / ((p.dividers[0] & 255) + 1) as f32;
        let mhz = if bank == 1 {
            ratio(s.plls[0]) * 12.0
        } else {
            let factor = if s.selector == 0 { 24.0 } else { 48.0 };
            ratio(s.plls[2]) * factor * ratio(s.plls[3])
        };
        if !mhz.is_finite() || mhz <= 0.0 {
            return Err(format!("bank{bank} pixel clock not programmed"));
        }
        Ok(mhz as f64 * 1_000_000.0)
    }
}
