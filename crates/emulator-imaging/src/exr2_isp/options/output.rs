//! Plan options of the EXR II output banks model in `fujimod-emulator-exr2-isp`.
use crate::exr2_isp::dma;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeometryPolicy {
    SkipIncomplete,
    RefuseIncomplete,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub stop_ticks: u64,
    pub clock: dma::Clock,
    /// Latency of a one-shot (`+0xd8 = 1`) readout. The run's declared output
    /// clock times continuous live-view frames; a still's single frame keeps
    /// the body's declared readout latency, which stock waits for before it
    /// programs the still pipeline.
    #[serde(default)]
    pub still_clock: Option<dma::Clock>,
    pub geometry: GeometryPolicy,
    #[serde(default)]
    pub diagnostic_reads: bool,
}
