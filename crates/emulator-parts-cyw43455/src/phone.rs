//! External station for a simulated phone. The phone knows only its own
//! credentials and the management and data frames exchanged on the radio.
//! No host network interfaces or SDIO control requests are used.
mod join;
mod link;

use crate::sdio::CommandPort;
use fujimod_emulator_parts_wifi_network::phone::{self, PhoneOptions};
use fujimod_emulator_parts_wifi_network::phone_tcp::TcpOptions;
use link::{Link, Received};
use std::collections::VecDeque;

pub struct Phone {
    ssid: String,
    passphrase: String,
    peer: [u8; 6],
    snonce: [u8; 32],
    connection: Option<(u8, Link)>,
    inbox: VecDeque<Vec<u8>>,
    network: Option<phone::Phone>,
    tcp: Option<TcpOptions>,
}

impl Phone {
    /// Supply a fresh station nonce for each simulated connection.
    pub fn new(
        ssid: &str,
        passphrase: &str,
        peer: [u8; 6],
        snonce: [u8; 32],
    ) -> Result<Self, String> {
        if !(1..=32).contains(&ssid.len())
            || !(8..=63).contains(&passphrase.len())
            || peer == [0; 6]
            || peer[0] & 1 != 0
            || snonce == [0; 32]
        {
            return Err("invalid simulated Wi-Fi station configuration".into());
        }
        Ok(Self {
            ssid: ssid.to_owned(),
            passphrase: passphrase.to_owned(),
            peer,
            snonce,
            connection: None,
            inbox: VecDeque::new(),
            network: None,
            tcp: None,
        })
    }

    /// Connect to the DHCP server's TCP port after acquiring a lease.
    pub fn connect_after_lease(&mut self, port: u16) -> Result<(), String> {
        if port == 0 || self.network.is_some() || self.tcp.is_some() {
            return Err("invalid or late TCP configuration".into());
        }
        self.tcp = Some(TcpOptions {
            port,
            send: Vec::new(),
        });
        Ok(())
    }

    pub fn exchange(&mut self, outbound: &[u8]) -> Result<Vec<u8>, String> {
        self.network
            .as_mut()
            .ok_or("missing phone network")?
            .exchange(outbound)
    }

    pub fn associated(&self) -> bool {
        self.connection.is_some()
    }

    /// The phone has authenticated message three and sent message four.
    /// The host must still validate that reply and install its own keys.
    pub fn installed(&self) -> bool {
        self.connection
            .as_ref()
            .is_some_and(|(_, link)| link.installed())
    }

    /// Try discovery and association or process one pending data frame.
    /// The caller advances virtual time and schedules retries.
    pub fn poll(&mut self, port: &mut CommandPort) -> Result<(), String> {
        let Some((channel, link)) = &mut self.connection else {
            if let Some((ap, channel)) = join::join(port, self.peer, self.ssid.as_bytes())? {
                let link = Link::new(&self.passphrase, &self.ssid, self.peer, ap, self.snonce)?;
                self.connection = Some((channel, link));
            }
            return Ok(());
        };
        if self.inbox.len() >= 32 {
            return Err("simulated phone Ethernet inbox full".into());
        }
        if let Some(mpdu) = port.take_data() {
            match link.receive(&mpdu)? {
                Received::Reply(reply) => transmit(port, *channel, &reply)?,
                Received::Ethernet(ethernet) => self.inbox.push_back(ethernet),
                Received::Ignored => {}
            }
        }
        Ok(())
    }

    /// Run the same DHCP and ARP client used by the open hosted network.
    /// An uplink lost while the AP installs keys is retried by DHCP on its
    /// own timer. The phone never inspects the host's keys or connection state.
    pub fn poll_network(&mut self, port: &mut CommandPort, now_ms: u64) -> Result<(), String> {
        self.poll(port)?;
        if !self.installed() {
            return Ok(());
        }
        let (channel, link) = self.connection.as_mut().ok_or("phone is not associated")?;
        if self.network.is_none() {
            // The association response parser requires AID 1 for this single-peer AP.
            self.network = Some(phone::Phone::from_association(
                PhoneOptions {
                    address: self.peer,
                    tcp: self.tcp.take(),
                    bridge: Vec::new(),
                },
                link.ap,
                1,
            )?);
        }
        let network = self.network.as_mut().ok_or("missing phone network")?;
        for frame in self.inbox.drain(..) {
            network.data(&frame, 1);
        }
        for (kind, frame) in network.poll(now_ms, 1000, 1, 1) {
            if kind != phone::DATA {
                return Err("unexpected management traffic from Ethernet client".into());
            }
            let _delivered = port.receive_data(*channel, &link.send(&frame)?)?;
        }
        Ok(())
    }

    pub fn address(&self) -> Option<[u8; 4]> {
        self.network.as_ref()?.address()
    }

    pub fn send(&mut self, port: &mut CommandPort, ethernet: &[u8]) -> Result<(), String> {
        let (channel, link) = self.connection.as_mut().ok_or("phone is not associated")?;
        transmit(port, *channel, &link.send(ethernet)?)
    }

    pub fn receive(&mut self) -> Option<Vec<u8>> {
        self.inbox.pop_front()
    }
}

fn transmit(port: &mut CommandPort, channel: u8, mpdu: &[u8]) -> Result<(), String> {
    if !port.receive_data(channel, mpdu)? {
        return Err("radio rejected simulated phone frame".into());
    }
    Ok(())
}
