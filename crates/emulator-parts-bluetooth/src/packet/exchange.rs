//! LE 1M ACL data exchange. Bluetooth Core 5.4 Vol 6 Part B §§2.4,
//! 4.1.1, 4.5.6, 4.5.9 and 4.5.10 (LLID, T_IFS, replies to invalid
//! CRCs, acknowledgment/flow control, initial data length).
//! <https://www.bluetooth.com/wp-content/uploads/Files/Specification/HTML/Core-54/out/en/low-energy-controller/link-layer-specification.html>
use super::{Controller, LinkEvent, Packet, check_data, framed};
use crate::{Frame, frame_size, h4_acl};
use serde::{Deserialize, Serialize};

const LIMIT: usize = 27;
const IFS_US: u64 = 150;

#[derive(Debug, PartialEq, Eq)]
pub struct Exchange {
    /// H4 ACL bytes for a complete incoming L2CAP frame or a disconnection event.
    pub h4: Vec<u8>,
    pub reply: Option<Reply>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Reply {
    /// First preamble bit, in the same advertising-relative clock as the request.
    pub start_us: u64,
    /// Complete dewhitened LE 1M packet on the central's channel.
    pub bytes: Vec<u8>,
}

// The unacknowledged payload stays at the front of the controller queue.
// A pending empty PDU must still be retried even if the host queues data.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExchangeState {
    sn: bool,
    nesn: bool,
    offset: usize,
    sent: u8,
    incoming: Frame,
}

impl ExchangeState {
    pub(crate) fn valid(&self, controller: &Controller) -> bool {
        let partial = &self.incoming.0;
        !controller.encrypted
            && controller.pending_key.is_none()
            && controller.supervision.is_some_and(|timer| timer.anchored())
            && (partial.len() < 4 || frame_size(partial).is_some_and(|n| partial.len() < n))
            && if self.sent == 0 {
                self.offset == 0
            } else {
                self.offset.is_multiple_of(LIMIT)
                    && controller.outgoing.front().is_some_and(|frame| {
                        self.offset < frame.0.len()
                            && usize::from(self.sent) == (frame.0.len() - self.offset).min(LIMIT)
                    })
            }
    }

    // Reassemble once, only for a new SN. An empty PDU carries no
    // continuation bytes and leaves any partial L2CAP frame intact.
    fn receive(&mut self, pdu: &[u8]) -> Result<Vec<u8>, String> {
        check_data(pdu)?;
        let llid = pdu[0] & 3;
        if llid == 3 || pdu.len() > LIMIT + 2 {
            return Err("expected unencrypted legacy LE ACL data".into());
        }
        if (pdu[0] & 8 != 0) != self.nesn {
            return Ok(Vec::new());
        }
        self.nesn = !self.nesn;
        if pdu.len() == 2 {
            return Ok(Vec::new());
        }
        let partial = &mut self.incoming.0;
        if (llid == 2) != partial.is_empty() {
            return Err("unexpected LE L2CAP fragment boundary".into());
        }
        partial.extend_from_slice(&pdu[2..]);
        if partial.len() < 4 {
            return Ok(Vec::new());
        }
        let total = frame_size(partial).ok_or("invalid LE L2CAP header")?;
        if partial.len() > total {
            return Err("LE L2CAP fragment exceeds declared length".into());
        }
        if partial.len() == total {
            let h4 = h4_acl(partial);
            partial.clear();
            return Ok(h4);
        }
        Ok(Vec::new())
    }

    fn acknowledge(&mut self, controller: &mut Controller) {
        self.sn = !self.sn;
        self.offset += usize::from(self.sent);
        if controller
            .outgoing
            .front()
            .is_some_and(|f| self.offset == f.0.len())
        {
            controller.outgoing.pop_front();
            self.offset = 0;
        }
    }

    fn transmit(&mut self, controller: &Controller, retry: bool) -> Vec<u8> {
        let payload = controller
            .outgoing
            .front()
            .map_or(&[][..], |f| &f.0[self.offset..]);
        if !retry {
            self.sent = payload.len().min(LIMIT) as u8;
        }
        let llid = if self.offset == 0 && self.sent != 0 {
            2
        } else {
            1
        };
        let mut pdu = vec![
            llid | (u8::from(self.sn) << 3) | (u8::from(self.nesn) << 2),
            self.sent,
        ];
        pdu.extend_from_slice(&payload[..usize::from(self.sent)]);
        pdu
    }
}

impl Controller {
    /// Exchange one packet pair per connection event, starting with the
    /// first central packet after CONNECT_IND. Use the central preamble start
    /// in microseconds since advertising enable. Poll supervision separately
    /// between events. A reply is scheduled, not an advance of the input clock.
    ///
    /// This opts the link into packet-level ACL until disconnect. Do not mix
    /// with virtual ACL delivery or supervision-only packet observations.
    /// Only unencrypted LL Data PDUs of up to 27 payload octets are supported.
    /// The peripheral ends its turn with MD clear even with more data queued.
    pub fn exchange_data_packet_at(
        &mut self,
        elapsed_us: u64,
        channel: u8,
        bytes: &[u8],
    ) -> Result<Exchange, String> {
        let packet = Packet::parse(bytes)?;
        let event = self.packet_event(elapsed_us, channel, &packet)?;
        let deadline = self.link_deadline_us().ok_or("missing LE deadline")?;
        if elapsed_us >= deadline || event == LinkEvent::Poll {
            return Ok(Exchange {
                h4: self.observe_link(elapsed_us, LinkEvent::Poll)?,
                reply: None,
            });
        }
        if self.encrypted
            || self.pending_key.is_some()
            || (self.exchange.is_none() && self.supervision.is_some_and(|t| t.anchored()))
        {
            return Err("packet-level LE ACL requires a fresh unencrypted link".into());
        }
        let start_us = elapsed_us
            .checked_add(bytes.len() as u64 * 8 + IFS_US)
            .ok_or("LE reply time overflow")?;
        // Stage reception so malformed requests cannot consume an event,
        // acknowledge a frame or partially append its L2CAP fragment.
        let mut state = self.exchange.clone().unwrap_or_else(|| ExchangeState {
            sn: false,
            nesn: false,
            offset: 0,
            sent: 0,
            incoming: Frame(Vec::new()),
        });
        let mut retry = self.exchange.is_some();
        let mut h4 = Vec::new();
        if let LinkEvent::Packet { crc_ok: true } = event {
            h4 = state.receive(packet.pdu)?;
            retry &= (packet.pdu[0] & 4 != 0) == state.sn;
        }
        let disconnect = self.observe_link(elapsed_us, event)?;
        let Some(link) = self.parameters else {
            return Ok(Exchange {
                h4: disconnect,
                reply: None,
            });
        };
        if self.exchange.is_some() && !retry {
            state.acknowledge(self);
        }
        let pdu = state.transmit(self, retry);
        self.exchange = Some(state);
        let bytes = framed(link.access_address, link.crc_init, &pdu);
        Ok(Exchange {
            h4,
            reply: Some(Reply { start_us, bytes }),
        })
    }
}
