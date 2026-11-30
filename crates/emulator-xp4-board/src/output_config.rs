//! Reconstructed six-word output configuration handshake. No output rendering,
//! DMA, interrupts, or physical block identity is implied.
use fujimod_emulator_devices::{checkpoint::Checkpoint, Cx, Device};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
pub const BASE: u64 = 0xfffab000;
const NAME: &str = "xp4-output-config";
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputConfigDefinition { pub delay_ticks: u64, #[serde(default)] pub never_complete: bool }
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending { generation: u64, deadline: Option<u64> }
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputConfig { config: OutputConfigDefinition, words: [u32; 5], coverage: u8, generation: u64, ready: bool, pending: Option<Pending> }
impl OutputConfig {
 pub fn new(config: OutputConfigDefinition) -> Result<Self,String> {
  if !(1..=54_000_000).contains(&config.delay_ticks) { return Err("Invalid XP4 output configuration delay".into()); }
  Ok(Self {config,words:[0;5],coverage:0,generation:0,ready:false,pending:None})
 }
 fn index(cx:&mut Cx<'_>,address:u64,size:u8)->Option<usize> {
  if size != 4 || address & 3 != 0 || !(BASE..BASE+24).contains(&address) { cx.unsupported(format!("Unsupported XP4 output configuration access at {address:#x}, width {size}")); None } else {Some(((address-BASE)/4) as usize)}
 }
 fn validate(&self,other:&Self)->Result<(),String> {
  let bad = self.config != other.config || other.coverage > 31 || other.generation > u64::MAX-1 || (other.ready && (other.generation == 0 || other.config.never_complete)) || (other.ready && other.pending.is_some()) || other.pending.as_ref().is_some_and(|p| p.generation == 0 || p.generation != other.generation || p.deadline.is_none() != other.config.never_complete || p.deadline.is_some_and(|at| at < other.config.delay_ticks)) || (other.generation > 0 && !other.ready && other.pending.is_none());
  if bad {Err("Invalid or mismatched XP4 output configuration checkpoint".into())} else {Ok(())}
 }
}
impl Device for OutputConfig {
 fn name(&self)->&'static str {NAME}
 fn read(&mut self,cx:&mut Cx<'_>,address:u64,size:u8)->u64 {match Self::index(cx,address,size) {Some(0)=>u64::from(self.ready),Some(i)=>u64::from(self.words[i-1]),None=>0}}
 fn write(&mut self,cx:&mut Cx<'_>,address:u64,size:u8,value:u64) {
  let Some(i)=Self::index(cx,address,size) else{return};
  if value>u32::MAX as u64 {cx.unsupported("XP4 output configuration value exceeds word");return;}
  if i!=0 {self.words[i-1]=value as u32;self.coverage |= 1 << (i-1);return;}
  if value!=0 {cx.unsupported(format!("Unsupported XP4 output configuration command {value:#x}"));return;}
  if self.coverage != 31 {cx.unsupported("XP4 output configuration requires five fresh configuration words");return;}
  let Some(g)=self.generation.checked_add(1).filter(|x|*x<u64::MAX) else {cx.fail("XP4 output configuration generation overflow");return};
  let deadline=if self.config.never_complete {None} else {match cx.now().checked_add(self.config.delay_ticks) {Some(v)=>Some(v),None=>{cx.fail("XP4 output configuration deadline overflow");return}}};
  self.coverage=0; self.generation=g; self.ready=false; self.pending=Some(Pending{generation:g,deadline});
  if let Some(at)=deadline {cx.schedule(at,g);}
 }
 fn event(&mut self,cx:&mut Cx<'_>,token:u64) {if self.pending.as_ref().is_some_and(|p| p.generation==token && p.deadline.is_some_and(|at|at<=cx.now())) {self.pending=None;self.ready=true;}}
 fn save(&self)->Value {json!(self)}
 fn restore(&mut self,v:&Value)->Result<(),String> {let other:Self=serde_json::from_value(v.clone()).map_err(|e|e.to_string())?;self.validate(&other)?;*self=other;Ok(())}
 fn checkpoint(&self)->Result<Checkpoint,String> {Checkpoint::encode(NAME,self)}
 fn validate_checkpoint(&self,c:&Checkpoint)->Result<(),String> {self.validate(&c.decode(NAME)?)}
 fn restore_checkpoint(&mut self,c:&Checkpoint)->Result<(),String> {self.validate_checkpoint(c)?;*self=c.decode(NAME)?;Ok(())}
 fn fingerprint(&self)->Result<Value,String> {Ok(self.save())}
}
