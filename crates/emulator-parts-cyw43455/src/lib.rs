//! CYW43455 Wi-Fi transport. Bluetooth uses the independent HCI UART.
pub mod backplane;
pub mod phone;
pub mod sdio;
pub mod startup;
use fujimod_emulator_parts_cyw43455_wire as wire;

use fujimod_emulator_devices::checkpoint::Checkpoint;
use fujimod_emulator_ip::sdhci::sdh30::{Command, Endpoint};

impl Endpoint for sdio::CommandPort {
    fn complete(
        &mut self,
        c: Command,
        data: &mut [u8],
        now_ms: u64,
    ) -> Result<Option<u32>, String> {
        self.complete(c.word, c.argument, c.size, c.count, data, now_ms)
    }
    fn diagnostic_registers(&self) -> Vec<(&'static str, u32)> {
        self.registers()
    }
    fn protocol_diagnostics(&self) -> Option<serde_json::Value> {
        self.control_diagnostics()
    }
    fn irq(&self) -> bool {
        self.irq()
    }
    fn poll(&mut self, now_ms: u64) -> Result<(), String> {
        self.poll(now_ms)
    }
    fn next_poll_ms(&self) -> Option<u64> {
        self.next_poll_ms()
    }
    fn checkpoint(&self) -> Result<Checkpoint, String> {
        self.checkpoint()
    }
    fn validate_checkpoint(&self, saved: &Checkpoint) -> Result<(), String> {
        self.validate_checkpoint(saved)
    }
    fn restore_checkpoint(&mut self, saved: &Checkpoint) -> Result<(), String> {
        self.restore_checkpoint(saved)
    }
}
