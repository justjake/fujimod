use crate::support;
use serde_json::{Value, json};

fn board_definition() -> Value {
    json!({
        "ram_size": 65536,
        "cores": 1,
        "discovery": true,
        "cbar": 0x20000000u32,
        "storage_jedec": 32,
        "storage_geometry": [4096, 256, 8, 8],
        "storage_irq": 37,
        "storage_dma_routes": (207..223).collect::<Vec<_>>(),
        "xp4_dotlcd": {"transfer_bytes": 256, "delay_ticks": 64}
    })
}

fn receiver(address: u32) -> Value {
    json!({"address": address, "request": 21, "capacity": 4, "offer_at": 0, "offer_bytes": 4})
}

#[test]
fn overlapping_fifo_is_refused() {
    let mut definition = board_definition();
    definition["discovery_tx_receiver"] = receiver(0xfff30024);
    let error = match support::board(definition) {
        Ok(_) => panic!("dual FIFO owner accepted"),
        Err(error) => error,
    };
    assert!(
        error.contains("Overlapping XP4 dot-LCD DMA receiver"),
        "{error}"
    );
}

#[test]
fn independent_inputs_are_accepted() {
    let panel_board = support::board(board_definition()).unwrap();
    assert_eq!((panel_board.now(), panel_board.instructions()), (0, 0));

    let mut separate = board_definition();
    separate["discovery_tx_receiver"] = receiver(0xfff30044);
    let separate_board = support::board(separate).unwrap();
    assert_eq!(
        (separate_board.now(), separate_board.instructions()),
        (0, 0)
    );

    let mut receiver_only = board_definition();
    receiver_only.as_object_mut().unwrap().remove("xp4_dotlcd");
    receiver_only["discovery_tx_receiver"] = receiver(0xfff30024);
    let receiver_board = support::board(receiver_only).unwrap();
    assert_eq!(
        (receiver_board.now(), receiver_board.instructions()),
        (0, 0)
    );
}
