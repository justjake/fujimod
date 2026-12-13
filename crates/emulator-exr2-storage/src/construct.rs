//! EXR II board constructors for this crate's models.
use crate::{nand, sata_host as sata, sdio};
use fujimod_emulator_devices::bus::InterruptLine;
use fujimod_emulator_devices::parts::sd_card;
use fujimod_emulator_exr2_plan::{
    BuiltBoard, Card, CardPins, Model,
    construction::{Builder, Built, Constructors, decode, line},
};
use fujimod_emulator_exr2_resources::Resources;
use fujimod_emulator_ip::sdhci::host as sdhc;
use fujimod_emulator_parts_wifi::WifiModule;
use fujimod_emulator_storage::fat;

/// Add this crate's EXR II constructors.
pub fn register(constructors: &mut Constructors) {
    constructors.add("nand", nand);
    constructors.add("sd-host", sd_host);
    constructors.add("sata-host", sata_host);
    constructors.add("sdio-host", sdio_host);
    constructors.add("sdhci-clocks", sdhci_clocks);
}

fn nand(builder: Builder<'_>, model: Model) -> Result<Built, String> {
    let Builder { resources, .. } = builder;
    let Model::Nand {
        options,
        medium,
        clock_gate,
    } = model
    else {
        return Err("constructor called for another model kind".into());
    };
    Ok(Built::Device({
        let options: crate::nand::Options = decode(options)?;
        let controller = nand::NandController::new(
            options,
            resources
                .inputs
                .nands
                .remove(&medium)
                .ok_or_else(|| format!("missing NAND input {medium}"))?,
        )?;
        Box::new(match clock_gate {
            Some(clock) => controller.with_clock_gate(resources.clock(&clock)?.nand_gate()),
            None => controller,
        })
    }))
}

fn sd_host(builder: Builder<'_>, model: Model) -> Result<Built, String> {
    let Builder {
        name,
        resources,
        built,
        ..
    } = builder;
    let Model::SdHost {
        options,
        clock_gate,
        card,
        pins,
        present,
        protected,
        irq,
    } = model
    else {
        return Err("constructor called for another model kind".into());
    };
    Ok(Built::Device({
        let options: sdhc::Options = decode(options)?;
        let card = medium(&mut *resources, card)?;
        connect_slot(name, &mut *resources, built, pins, present, protected)?;
        let contacts =
            fujimod_emulator_devices::parts::card_contacts::Contacts::new(present, protected);
        let host = sdhc::SdHost::new(
            options,
            sdhc::Wiring {
                card,
                contacts: contacts.clone(),
                irq: line(irq)?,
            },
        )?;
        let host = if let Some(clock) = clock_gate {
            host.with_register_gate(resources.clock(&clock)?.sd0_gate())
        } else {
            host
        };
        built.contacts.insert(name.to_owned(), contacts);
        Box::new(host)
    }))
}

/// Sectors of the medium an empty SATA card slot holds (2 GiB).
const EMPTY_SLOT_SECTORS: u32 = 0x40_0000;

fn sata_host(builder: Builder<'_>, model: Model) -> Result<Built, String> {
    let Builder {
        name,
        resources,
        built,
        ..
    } = builder;
    let Model::SataHost {
        options,
        card,
        pins,
        present,
        protected,
        irq,
    } = model
    else {
        return Err("constructor called for another model kind".into());
    };
    let options: sata::Options = if options.is_null() {
        sata::Options::default()
    } else {
        decode(options)?
    };
    let wiring = match (options.card_bridge.is_some(), card, irq) {
        (false, None, None) if pins.is_none() && !present => None,
        (true, card, Some(irq)) => {
            let card = match card {
                Some(card) => medium(&mut *resources, card)?,
                // An empty slot: the smallest SDHC medium, never presented.
                None if !present => sd_card::Card::new(sd_card::Options {
                    sectors: EMPTY_SLOT_SECTORS,
                    max_dirty_sectors: 1,
                })?,
                None => return Err("a SATA card slot holding a card needs its medium".into()),
            };
            connect_slot(name, &mut *resources, built, pins, present, protected)?;
            let contacts =
                fujimod_emulator_devices::parts::card_contacts::Contacts::new(present, protected);
            built.contacts.insert(name.to_owned(), contacts.clone());
            Some(sata::Wiring {
                card,
                contacts,
                irq: line(InterruptLine::Core {
                    core: irq.core,
                    line: irq.line,
                })?,
            })
        }
        (true, _, None) => {
            return Err("a SATA card bridge needs an interrupt line".into());
        }
        (false, _, _) => {
            return Err("a SATA host without a card bridge has no card slot".into());
        }
    };
    Ok(Built::Device(Box::new(sata::SataHost::new(
        options, wiring,
    )?)))
}

/// The card a slot holds at power-on.
fn medium(resources: &mut Resources, card: Card) -> Result<sd_card::Card, String> {
    match card {
        Card::Blank { options } => {
            let options: sd_card::Options = decode(options)?;
            sd_card::Card::new(options)
        }
        Card::Formatted { options, files } => {
            let options: fujimod_emulator_storage::fat::Options = decode(options)?;
            fat::format(
                &options,
                resources
                    .inputs
                    .files
                    .get(&files)
                    .ok_or_else(|| format!("missing card files input {files}"))?,
            )
        }
        Card::Retained { input } => resources
            .inputs
            .cards
            .remove(&input)
            .ok_or_else(|| format!("missing retained medium {input}")),
    }
}

/// Connect a card slot's detect and write-protect contacts to their GPIO pads.
fn connect_slot(
    name: &str,
    resources: &mut Resources,
    built: &BuiltBoard,
    pins: Option<CardPins>,
    present: bool,
    protected: bool,
) -> Result<(), String> {
    let Some(pins) = pins else {
        return Ok(());
    };
    pins.detect.validate()?;
    pins.protect.validate()?;
    if pins.detect == pins.protect {
        return Err("SD detect and protect must use distinct pads".into());
    }
    let pads = resources.pads(&pins.gpio)?;
    if pads.input_level(pins.detect)? != (present == pins.present_high)
        || pads.input_level(pins.protect)? != (protected == pins.protected_high)
    {
        return Err("SD contact reset levels differ from the connected GPIO pads".into());
    }
    resources.card_pins.insert(
        name.to_owned(),
        fujimod_emulator_exr2_resources::CardPins {
            gpio: *built
                .node_ids
                .get(&pins.gpio)
                .ok_or("SD GPIO has not been constructed")?,
            pads,
            detect: pins.detect,
            present_high: pins.present_high,
            protect: pins.protect,
            protected_high: pins.protected_high,
        },
    );
    Ok(())
}

fn sdio_host(_builder: Builder<'_>, model: Model) -> Result<Built, String> {
    let Model::SdioHost {
        options,
        module,
        irq,
    } = model
    else {
        return Err("constructor called for another model kind".into());
    };
    Ok(Built::Device({
        let options: crate::sdio::Options = decode(options)?;
        let module: fujimod_emulator_parts_wifi::Options = decode(module)?;
        Box::new(sdio::SdioHost::new(
            sdio::BASE,
            "exr2-sdio",
            options,
            sdio::Wiring {
                module: WifiModule::new(module)?,
                irq: line(irq)?,
            },
        )?)
    }))
}

fn sdhci_clocks(builder: Builder<'_>, model: Model) -> Result<Built, String> {
    let Builder { windows, .. } = builder;
    let Model::SdhciClocks { words } = model else {
        return Err("constructor called for another model kind".into());
    };
    Ok(Built::Device({
        if words.len() != windows.len()
            || words.iter().any(|&(address, _)| {
                !matches!(address, 0xfff5002c | 0xfff5102c)
                    || !windows.iter().any(|w| w.base == address && w.size == 2)
            })
        {
            return Err("SD clock-only nodes require their physical clock words".into());
        }
        Box::new(fujimod_emulator_ip::sdhci::Clocks::new(&words)?)
    }))
}
