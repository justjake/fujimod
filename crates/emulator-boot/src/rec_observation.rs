//! Passive checks of the firmware's located REC state and display output.
use fujimod_catalog::rec_readiness::{RecReadiness, StateWord};
use fujimod_emulator::board::Board;
use sha2::{Digest, Sha256};

pub(crate) fn read(board: &Board, word: StateWord) -> Result<u32, String> {
    let mut bytes = [0; 4];
    board.inspect_physical(word.address, &mut bytes[..usize::from(word.bytes)])?;
    Ok(u32::from_le_bytes(bytes))
}

fn intact(board: &Board, readiness: &RecReadiness) -> Result<bool, String> {
    for check in &readiness.identity_checks {
        let size = usize::try_from(check.size).map_err(|_| "identity check exceeds memory")?;
        let mut bytes = vec![0; size];
        board.inspect_physical(check.address, &mut bytes)?;
        let digest: String = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if digest != check.sha256 {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn at_rec(board: &Board, readiness: &RecReadiness) -> Result<bool, String> {
    Ok(read(board, readiness.ui_mode)? == readiness.rec_ui_mode
        && read(board, readiness.system_mode)? == readiness.rec_system_mode
        && read(board, readiness.pending_mode)? == 0
        && read(board, readiness.menu_active)? == 0
        && intact(board, readiness)?)
}

/// A frame drawn by the firmware has more than one color.
pub(crate) fn drawn(rgba: &[u8]) -> bool {
    let (pixels, _) = rgba.as_chunks::<4>();
    pixels.iter().any(|pixel| Some(pixel) != pixels.first())
}

pub(crate) fn shooting_screen(board: &Board, readiness: &RecReadiness) -> bool {
    let frames = board.display_frames();
    !frames.is_empty()
        && at_rec(board, readiness).unwrap_or(false)
        && frames.iter().any(|frame| drawn(&frame.rgba))
}
