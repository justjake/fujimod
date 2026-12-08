//! Graph nodes for clocked byte serial, request DMA, and selector devices.
//! The fixed external bit level and every channel/request/IRQ connection are
//! constructor inputs. Guest descriptor addresses are the only RAM authority.
use crate::{
    dma::{peripheral, routing},
    spi::byte_fifo,
};
use fujimod_emulator_devices::bus::InterruptLine;
use fujimod_emulator_devices::dma::Direction;
use fujimod_emulator_devices::{Cx, Device, graph::Mapping};
use fujimod_emulator_parts_io::serial::{InputLevel, Wire};
use fujimod_emulator_parts_lens::x_mount_link;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Input {
    Fixed {
        high: bool,
    },
    XMountStartup {
        configuration: x_mount_link::Configuration,
    },
}
impl Input {
    fn wire(&self) -> Result<Box<dyn Wire>, String> {
        Ok(match self {
            Self::Fixed { high } => Box::new(InputLevel(*high)),
            Self::XMountStartup { configuration } => {
                Box::new(x_mount_link::Link::new(configuration.clone())?)
            }
        })
    }
}
#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub serial_base: u64,
    pub dma_base: u64,
    /// The request selector block, or `None` on a SoC whose DMA control word names the request line.
    pub routing_base: Option<u64>,
    pub channels: [usize; 2],
    pub transmit_request: u8,
    pub receive_request: u8,
    pub frame_ticks: u64,
    pub irq_targets: Vec<(usize, usize, u32)>,
    /// Electrical sense of the DMA channels' completion outputs.
    #[serde(default)]
    pub completion: peripheral::CompletionLevel,
    /// The UART these channels also serve, on a SoC where it shares them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uart: Option<UartRoute>,
}
/// A UART transmitter served by the same DMA channels and request selector.
#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UartRoute {
    pub base: u64,
    pub transmit_request: u8,
    /// Declared byte time; not measured.
    pub byte_ticks: u64,
}
pub(crate) struct Transport {
    wiring: Options,
    windows: Vec<(u64, u64)>,
    serial: byte_fifo::ByteFifo,
    dma: peripheral::PeripheralChannels,
    routing: Option<routing::Block98500>,
    uart: Option<fujimod_emulator_exr2_uart::transmitter::Transmitter>,
}
impl Transport {
    pub(crate) fn windows(&self) -> &[(u64, u64)] {
        &self.windows
    }
    fn new(wiring: Options, input: Input) -> Result<Self, String> {
        Self::with_wire(wiring, input.wire()?)
    }
    fn with_wire(wiring: Options, wire: Box<dyn Wire>) -> Result<Self, String> {
        if wiring.channels.iter().any(|c| *c >= 8)
            || wiring.channels[0] == wiring.channels[1]
            || wiring.transmit_request >= 32
            || wiring.receive_request >= 32
            || wiring.transmit_request == wiring.receive_request
            || wiring.uart.as_ref().is_some_and(|u| {
                u.transmit_request >= 32
                    || [wiring.transmit_request, wiring.receive_request]
                        .contains(&u.transmit_request)
            })
            || wiring.irq_targets.iter().any(|(channel, cpu, line)| {
                !wiring.channels.contains(channel) || *cpu > 1 || *line >= 128
            })
        {
            return Err("invalid EXR II serial/DMA channel, request or IRQ wiring".into());
        }
        let serial = byte_fifo::ByteFifo::new(wiring.serial_base, wiring.frame_ticks, wire)?;
        let port = serial.port();
        let shared = routing::SharedRouting::default();
        let mut connections = BTreeMap::from([
            (
                wiring.transmit_request,
                peripheral::Connection {
                    address: wiring.serial_base + 0x1c,
                    direction: Direction::Transmit,
                    port: port.clone(),
                },
            ),
            (
                wiring.receive_request,
                peripheral::Connection {
                    address: wiring.serial_base + 0x18,
                    direction: Direction::Receive,
                    port,
                },
            ),
        ]);
        let uart = wiring
            .uart
            .as_ref()
            .map(|u| {
                fujimod_emulator_exr2_uart::transmitter::Transmitter::new(u.base, u.byte_ticks)
            })
            .transpose()?;
        if let (Some(route), Some(uart)) = (&wiring.uart, &uart) {
            connections.insert(
                route.transmit_request,
                peripheral::Connection {
                    address: uart.data_address(),
                    direction: Direction::Transmit,
                    port: uart.port(),
                },
            );
        }
        let mut interrupts: [Vec<InterruptLine>; 8] = std::array::from_fn(|_| vec![]);
        for &(channel, core, line) in &wiring.irq_targets {
            let irq = InterruptLine::Core { core, line };
            if interrupts[channel].contains(&irq) {
                return Err("duplicate EXR II serial/DMA IRQ wire".into());
            }
            interrupts[channel].push(irq);
        }
        let dma = peripheral::PeripheralChannels::new(
            wiring.dma_base,
            shared.clone(),
            if wiring.routing_base.is_some() {
                peripheral::RequestSelect::Routing
            } else {
                peripheral::RequestSelect::Control
            },
            wiring.completion,
            connections,
            interrupts,
        )?;
        let routing = wiring
            .routing_base
            .map(|base| routing::Block98500::new(base, shared))
            .transpose()?;
        let mut windows = vec![(wiring.serial_base, wiring.serial_base + 0x24)];
        windows.extend(wiring.routing_base.map(|base| (base, base + 8)));
        windows.extend(uart.as_ref().map(|u| u.window()));
        windows.extend(wiring.channels.iter().map(|c| {
            let base = wiring.dma_base + (*c as u64) * 0x40;
            (base, base + 0x40)
        }));
        windows.sort_unstable();
        if windows.windows(2).any(|p| p[0].1 > p[1].0) {
            return Err("EXR II serial/DMA windows overlap".into());
        }
        Ok(Self {
            wiring,
            windows,
            serial,
            dma,
            routing,
            uart,
        })
    }
    fn next(&self, now: u64) -> Option<u64> {
        [self.serial.next_deadline(now), self.dma.next_deadline(now)]
            .into_iter()
            .flatten()
            .min()
    }
    fn device(&mut self, address: u64, size: u8) -> Result<&mut dyn Device, String> {
        if self.wiring.serial_base <= address && address < self.wiring.serial_base + 0x24 {
            return Ok(&mut self.serial);
        }
        if self
            .wiring
            .routing_base
            .is_some_and(|base| base <= address && address < base + 8)
        {
            return self
                .routing
                .as_mut()
                .map(|routing| routing as &mut dyn Device)
                .ok_or_else(|| "EXR II serial/DMA routing block is absent".into());
        }
        if let Some(uart) = self.uart.as_mut().filter(|u| {
            let (begin, end) = u.window();
            begin <= address && address < end
        }) {
            return Ok(uart);
        }
        if self.contains(address, size) {
            return Ok(&mut self.dma);
        }
        Err("EXR II serial/DMA address is outside its selected windows".into())
    }
    fn contains(&self, address: u64, size: u8) -> bool {
        if size != 4 || address & 3 != 0 {
            return false;
        }
        (self.wiring.serial_base <= address && address < self.wiring.serial_base + 0x24)
            || self
                .wiring
                .routing_base
                .is_some_and(|base| base <= address && address < base + 8)
            || self.uart.as_ref().is_some_and(|u| {
                let (begin, end) = u.window();
                begin <= address && address < end
            })
            || self.wiring.channels.iter().any(|c| {
                let base = self.wiring.dma_base + (*c as u64) * 0x40;
                base <= address && address < base + 0x40
            })
    }
}
impl Device for Transport {
    fn name(&self) -> &'static str {
        "exr2-serial-dma-transport"
    }
    fn read(&mut self, cx: &mut Cx<'_>, address: u64, size: u8) -> u64 {
        match self.device(address, size) {
            Ok(device) => device.read(cx, address, size),
            Err(error) => {
                cx.fail(error);
                0
            }
        }
    }
    fn write(&mut self, cx: &mut Cx<'_>, address: u64, size: u8, value: u64) {
        match self.device(address, size) {
            Ok(device) => device.write(cx, address, size, value),
            Err(error) => cx.fail(error),
        }
    }
    fn next_deadline(&self, now: u64) -> Option<u64> {
        self.next(now)
    }
    fn advance(&mut self, cx: &mut Cx<'_>) {
        let now = cx.now();
        let mut cursor = now;
        while let Some(at) = self.next(cursor).filter(|at| *at <= now) {
            cursor = at;
            cx.at_tick(at, |cx| self.serial.advance(cx));
            if let Some(error) = cx.take_refusal() {
                cx.fail(error);
                return;
            }
            cx.at_tick(at, |cx| self.dma.advance(cx));
            if let Some(error) = cx.take_refusal() {
                cx.fail(error);
                return;
            }
        }
    }

    fn checkpoint(&self) -> Result<fujimod_emulator_devices::checkpoint::Checkpoint, String> {
        Ok(
            fujimod_emulator_devices::checkpoint::Checkpoint::encode(self.name(), &self.wiring)?
                .with_children(
                    [
                        Some(self.serial.checkpoint()?),
                        Some(self.dma.checkpoint()?),
                        self.uart.as_ref().map(|u| u.checkpoint()).transpose()?,
                    ]
                    .into_iter()
                    .flatten()
                    .collect(),
                ),
        )
    }
    fn validate_checkpoint(
        &self,
        saved: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        let wiring: Options = saved.decode(self.name())?;
        let children = 2 + usize::from(self.uart.is_some());
        if wiring != self.wiring || saved.children().len() != children || !saved.blobs().is_empty()
        {
            return Err("serial/DMA checkpoint wiring differs".into());
        }
        self.serial.validate_checkpoint(&saved.children()[0])?;
        self.dma.validate_checkpoint(&saved.children()[1])?;
        match &self.uart {
            Some(uart) => uart.validate_checkpoint(&saved.children()[2]),
            None => Ok(()),
        }
    }
    fn restore_checkpoint(
        &mut self,
        saved: &fujimod_emulator_devices::checkpoint::Checkpoint,
    ) -> Result<(), String> {
        self.validate_checkpoint(saved)?;
        self.serial.restore_checkpoint(&saved.children()[0])?;
        self.dma.restore_checkpoint(&saved.children()[1])?;
        match &mut self.uart {
            Some(uart) => uart.restore_checkpoint(&saved.children()[2]),
            None => Ok(()),
        }
    }
    fn save(&self) -> Value {
        json!({"wiring":self.wiring,"serial":self.serial.save(),"dma":self.dma.save(),
            "routing":self.routing.as_ref().map(|routing| routing.save()),
            "uart":self.uart.as_ref().map(|uart| uart.fingerprint()).transpose().unwrap_or(None)})
    }
    fn fingerprint(&self) -> Result<Value, String> {
        Ok(self.save())
    }
}

/// Creates independent SPI, selector, and peripheral-DMA nodes for a board.
pub struct Nodes {
    transport: Transport,
}
impl Nodes {
    pub fn new(wiring: Options, input: Input) -> Result<Self, String> {
        Ok(Self {
            transport: Transport::new(wiring, input)?,
        })
    }

    pub(crate) fn with_wire(wiring: Options, wire: Box<dyn Wire>) -> Result<Self, String> {
        Ok(Self {
            transport: Transport::with_wire(wiring, wire)?,
        })
    }

    pub(crate) fn into_transport(self) -> Transport {
        self.transport
    }

    pub fn windows(&self) -> &[(u64, u64)] {
        self.transport.windows()
    }

    pub fn devices(self) -> Vec<(Vec<Mapping>, Box<dyn Device>)> {
        let Transport {
            wiring,
            serial,
            dma,
            routing,
            uart,
            ..
        } = self.transport;
        let serial_window = Mapping {
            base: wiring.serial_base,
            size: 0x24,
        };

        let dma_windows = wiring
            .channels
            .iter()
            .map(|channel| Mapping {
                base: wiring.dma_base + (*channel as u64) * 0x40,
                size: 0x40,
            })
            .collect();
        let mut devices = vec![(vec![serial_window], Box::new(serial) as Box<dyn Device>)];
        if let (Some(base), Some(routing)) = (wiring.routing_base, routing) {
            devices.push((
                vec![Mapping { base, size: 8 }],
                Box::new(routing) as Box<dyn Device>,
            ));
        }
        if let Some(uart) = uart {
            let (base, end) = uart.window();
            devices.push((
                vec![Mapping {
                    base,
                    size: end - base,
                }],
                Box::new(uart) as Box<dyn Device>,
            ));
        }
        devices.push((dma_windows, Box::new(dma) as Box<dyn Device>));
        devices
    }
}
#[cfg(test)]
mod tests;
