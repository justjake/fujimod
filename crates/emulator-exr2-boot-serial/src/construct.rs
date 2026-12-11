//! The EXR II board constructor of the boot serial blocks.
use fujimod_emulator_exr2_plan::{
    Model,
    construction::{Builder, Built, Constructors},
};

/// Add the boot serial blocks' EXR II constructor.
pub fn register(constructors: &mut Constructors) {
    constructors.add("power", power);
}

fn power(builder: Builder<'_>, model: Model) -> Result<Built, String> {
    let Builder {
        name,
        windows,
        resources,
        ..
    } = builder;
    let Model::Power { options, gpio } = model else {
        return Err("constructor called for another model kind".into());
    };
    // The UART, its DMA channel and the request selector belong to this node
    // unless the board gives them to a serial/DMA node that shares them.
    let spi0 = (0xfff84000, 0x20);
    let shared = [(0xfff46080, 0x10), (0xfff02080, 0x40), (0xfff98500, 8)];
    let owned = |&(base, size): &(u64, u64)| {
        windows
            .iter()
            .any(|window| window.base == base && window.size == size)
    };
    let with_uart = shared.iter().all(owned);
    if !owned(&spi0) || windows.len() != if with_uart { 4 } else { 1 } {
        return Err(format!(
            "{name} requires its physical SPI0 window, with or without the UART/DMA/request-selector windows"
        ));
    }
    let mut devices = crate::BootSerialBlocks::new(
        options,
        crate::Wiring {
            gpio: resources.pads(&gpio)?,
        },
    )?
    .devices();
    assert_eq!(devices.len(), 5);
    if !with_uart {
        // Keep SPI0 and the coordinator.
        devices = devices
            .into_iter()
            .enumerate()
            .filter(|(index, _)| matches!(index, 0 | 4))
            .map(|(_, device)| device)
            .collect();
    }
    let coordinator = devices.len() - 1;
    Ok(Built::Nodes {
        devices: devices
            .into_iter()
            .map(|(mapping, device)| (mapping.map(|mapping| vec![mapping]), device))
            .collect(),
        public: 0,
        // Every physical register block can start or cancel a serial
        // deadline. Wake the shared coordinator when any is accessed.
        edges: (0..coordinator).map(|block| (coordinator, block)).collect(),
    })
}
