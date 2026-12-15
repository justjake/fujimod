use super::*;
use fujimod_emulator_parts_cyw43455_fullmac::control::regulatory::{NULL_COUNTRY, WORLD_COUNTRY};

fn exchange(
    port: &mut CommandPort,
    sequence: u8,
    set: bool,
    input: &[u8],
    status: i32,
    expected: &[u8],
) {
    let command = if set { 263u32 } else { 262 };
    control_exchange(port, sequence, command, input, status, expected);
}

fn chunk(flags: u16, data: &[u8]) -> Vec<u8> {
    let mut input = b"clmload\0".to_vec();
    input.extend((0x1000 | flags).to_le_bytes());
    input.extend(2u16.to_le_bytes());
    input.extend((data.len() as u32).to_le_bytes());
    input.extend([0; 4]);
    input.extend(data);
    input.resize(input.len().next_multiple_of(8), 0);
    input
}

#[test]
fn country_changes_only_after_complete_download_and_clears_on_processor_reset() {
    let mut port = fullmac_port(0x248000, MAC);
    let boot = |port: &mut CommandPort| {
        prepare_fullmac(port);
        write_backplane_word(port, 0x18102408, 1);
    };
    boot(&mut port);
    let country = b"country\0\0\0\0\0";
    exchange(&mut port, 255, false, country, 0, &NULL_COUNTRY);
    // Synthetic two-section BLOB with valid CRCs.
    let mut blob: Vec<_> = [
        0x424f4c42, 60, 0xedb28686, 1, 2, 0, 60, 8, 0x89bef217, 0, 0, 68, 4, 0xff52448a, 0,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();
    blob.extend(b"CLM DATA");
    blob.extend(0x4345u32.to_le_bytes());
    exchange(&mut port, 0, true, &chunk(4, &blob[48..]), -2, &[]);
    exchange(&mut port, 1, true, &chunk(2, &blob[..48]), 0, &[]);
    let saved = port.checkpoint().unwrap();
    let mut resumed = fullmac_port(0x248000, MAC);
    resumed.restore_checkpoint(&saved).unwrap();
    exchange(&mut resumed, 2, false, country, 0, &NULL_COUNTRY);
    exchange(&mut resumed, 3, true, &chunk(4, &blob[48..]), 0, &[]);
    exchange(&mut resumed, 4, false, country, 0, &WORLD_COUNTRY);
    exchange(&mut resumed, 5, false, b"clmload_status\0", 0, &[0; 4]);
    write_backplane_word(&mut resumed, 0x18102800, 1);
    boot(&mut resumed);
    exchange(&mut resumed, 255, false, country, 0, &NULL_COUNTRY);
}
