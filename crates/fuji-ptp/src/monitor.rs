//! Caller-driven read-only polling, independent of an async runtime.
use fujimod_ptp::{self as ptp, DeviceInfo, Property, Session, Transport, Value};
use std::collections::BTreeMap;

pub const MAX_PROPERTIES: usize = 64;
const MAX_DESCRIPTOR_BYTES: usize = 65536;
pub const MAX_VALUE_BYTES: usize = 65536;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollError {
    InvalidSelection,
    Released,
    Canceled,
    Communication,
    ContextDrift,
    DescriptorDrift,
    InvalidReply,
}
impl std::fmt::Display for PollError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "property poll: {self:?}")
    }
}
impl std::error::Error for PollError {}
#[derive(Clone, PartialEq, Eq)]
pub enum State {
    Unsupported,
    Refused(u16),
    Opaque,
    Value(Value),
}
impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => f.write_str("Unsupported"),
            Self::Refused(c) => f.debug_tuple("Refused").field(c).finish(),
            Self::Opaque => f.write_str("Opaque"),
            Self::Value(_) => f.write_str("Value(<redacted>)"),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Baseline,
    Changes,
    RebasedContext,
    RebasedDescriptors,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delta {
    pub code: u16,
    pub before: State,
    pub after: State,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Poll {
    pub kind: Kind,
    pub states: BTreeMap<u16, State>,
    pub deltas: Vec<Delta>,
}
#[derive(Clone, PartialEq, Eq)]
struct Context {
    manufacturer: String,
    model: String,
    firmware: String,
    serial: String,
    mode: u16,
    vendor: u32,
    operations: Vec<u16>,
    properties: Vec<u16>,
}
impl From<DeviceInfo> for Context {
    fn from(i: DeviceInfo) -> Self {
        let mut operations = i.operations;
        operations.sort_unstable();
        operations.dedup();
        let mut properties = i.properties;
        properties.sort_unstable();
        properties.dedup();
        Self {
            manufacturer: i.manufacturer,
            model: i.model,
            firmware: i.device_version,
            serial: i.serial_number,
            mode: i.functional_mode,
            vendor: i.vendor_extension_id,
            operations,
            properties,
        }
    }
}
#[derive(Clone, PartialEq, Eq)]
enum Descriptor {
    Unsupported,
    Refused(u16),
    Opaque(Vec<u8>),
    Known(Property),
}
fn schema(mut p: Property) -> Property {
    p.current = p.default.clone();
    p
}
struct Baseline {
    context: Context,
    descriptors: BTreeMap<u16, Descriptor>,
    states: BTreeMap<u16, State>,
}
pub struct Monitor {
    codes: Vec<u16>,
    baseline: Option<Baseline>,
}
impl std::fmt::Debug for Monitor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Monitor")
            .field("codes", &self.codes)
            .field("has_baseline", &self.baseline.is_some())
            .finish()
    }
}
impl Monitor {
    pub fn new(codes: &[u16]) -> Result<Self, PollError> {
        if codes.is_empty()
            || codes.len() > MAX_PROPERTIES
            || codes.contains(&0)
            || codes.contains(&u16::MAX)
        {
            return Err(PollError::InvalidSelection);
        }
        let mut selected = codes.to_vec();
        selected.sort_unstable();
        selected.dedup();
        if selected.len() != codes.len() {
            return Err(PollError::InvalidSelection);
        }
        Ok(Self {
            codes: selected,
            baseline: None,
        })
    }
    /// Discard only the comparison baseline; no camera operations.
    pub fn reset(&mut self) {
        self.baseline = None;
    }
    /// No baseline mutation occurs until every read and final cancellation check succeeds.
    /// Cancellation is checked between transactions; transport timeouts remain caller policy.
    pub async fn poll<T: Transport>(
        &mut self,
        s: &mut Session<T>,
        mut canceled: impl FnMut() -> bool,
    ) -> Result<Poll, PollError> {
        check(&mut canceled)?;
        let context = Context::from(
            s.device_info()
                .await
                .map_err(|_| PollError::Communication)?,
        );
        let mut states = BTreeMap::new();
        let mut descriptors = BTreeMap::new();
        for &code in &self.codes {
            check(&mut canceled)?;
            let advertised = context.properties.contains(&code)
                && context.operations.contains(&ptp::GET_DEVICE_PROP_DESC)
                && context.operations.contains(&ptp::GET_DEVICE_PROP_VALUE);
            let descriptor = if advertised {
                read_descriptor(s, code).await?
            } else {
                Descriptor::Unsupported
            };
            let state = match &descriptor {
                Descriptor::Unsupported => State::Unsupported,
                Descriptor::Refused(c) => State::Refused(*c),
                Descriptor::Opaque(_) => State::Opaque,
                Descriptor::Known(p) => {
                    check(&mut canceled)?;
                    let state = match s
                        .call(ptp::GET_DEVICE_PROP_VALUE, &[code.into()], None)
                        .await
                    {
                        Ok(reply) => {
                            if !reply.params.is_empty() || reply.data.len() > MAX_VALUE_BYTES {
                                return Err(PollError::InvalidReply);
                            }
                            State::Value(
                                p.data_type
                                    .decode(&reply.data)
                                    .map_err(|_| PollError::InvalidReply)?,
                            )
                        }
                        Err(ptp::Error::Response {
                            code: code @ (ptp::DEVICE_PROP_NOT_SUPPORTED | 0x2002),
                            ..
                        }) => State::Refused(code),
                        Err(_) => return Err(PollError::Communication),
                    };
                    check(&mut canceled)?;
                    if read_descriptor(s, code).await? != descriptor {
                        return Err(PollError::DescriptorDrift);
                    }
                    state
                }
            };
            descriptors.insert(code, descriptor);
            states.insert(code, state);
        }
        check(&mut canceled)?;
        if Context::from(
            s.device_info()
                .await
                .map_err(|_| PollError::Communication)?,
        ) != context
        {
            return Err(PollError::ContextDrift);
        }
        check(&mut canceled)?;
        let kind = match &self.baseline {
            None => Kind::Baseline,
            Some(old) if old.context != context => Kind::RebasedContext,
            Some(old) if old.descriptors != descriptors => Kind::RebasedDescriptors,
            Some(_) => Kind::Changes,
        };
        let deltas = if kind == Kind::Changes {
            let old = &self.baseline.as_ref().unwrap().states;
            states
                .iter()
                .filter_map(|(&code, after)| {
                    let before = &old[&code];
                    (before != after).then(|| Delta {
                        code,
                        before: before.clone(),
                        after: after.clone(),
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        self.baseline = Some(Baseline {
            context,
            descriptors,
            states: states.clone(),
        });
        Ok(Poll {
            kind,
            states,
            deltas,
        })
    }
}
fn check(canceled: &mut impl FnMut() -> bool) -> Result<(), PollError> {
    if canceled() {
        Err(PollError::Canceled)
    } else {
        Ok(())
    }
}
async fn read_descriptor<T: Transport>(
    s: &mut Session<T>,
    code: u16,
) -> Result<Descriptor, PollError> {
    let reply = match s
        .call(ptp::GET_DEVICE_PROP_DESC, &[code.into()], None)
        .await
    {
        Ok(r) => r,
        Err(ptp::Error::Response {
            code: code @ (ptp::DEVICE_PROP_NOT_SUPPORTED | 0x2002),
            ..
        }) => return Ok(Descriptor::Refused(code)),
        Err(_) => return Err(PollError::Communication),
    };
    if !reply.params.is_empty()
        || reply.data.len() > MAX_DESCRIPTOR_BYTES
        || !reply.data.starts_with(&code.to_le_bytes())
    {
        return Err(PollError::InvalidReply);
    }
    let mut reader = ptp::Reader::new(&reply.data);
    Ok(match Property::read(&mut reader) {
        Ok(p) if reader.remaining() == 0 => Descriptor::Known(schema(p)),
        _ => Descriptor::Opaque(reply.data),
    })
}
