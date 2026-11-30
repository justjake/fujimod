//! Bounded disconnected HDMI fixture; reset words are explicit reconstructed inputs.
use fujimod_emulator_devices::{Cx, Device, checkpoint::Checkpoint};
use serde::{Deserialize, Serialize};
use serde_json::Value;
const BASE: u64 = 0xfff7b000;
const GROUPS: [(u64,u64); 10] = [(4,4),(0x18,0x18),(0x20,0x2c),(0x120,0x130),(0x150,0x1bc),(0x1e0,0x1f8),(0x220,0x258),(0x280,0x2fc),(0x320,0x3f8),(0xa8c,0xa8c)];
fn offsets() -> Vec<u64> { GROUPS.iter().flat_map(|&(a,b)| (a..=b).step_by(4)).chain([0x98,0x9c]).collect() }
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HdmiOffline { initial: u32, words: Vec<u32> }
impl HdmiOffline {
 pub fn new(initial:u32)->Self { Self { initial, words:vec![initial; offsets().len()] } }
 fn validate(&self, other:&Self)->Result<(),String> { if other.initial != self.initial || other.words.len()!=offsets().len() { Err("HDMI fixture identity differs".into()) } else { Ok(()) } }
}
impl Device for HdmiOffline {
 fn name(&self)->&'static str { "xp4-hdmi-disconnected" }
 fn read(&mut self,cx:&mut Cx<'_>,address:u64,size:u8)->u64 {
  let off=address.wrapping_sub(BASE);
  if size==4 { if let Some(i)=offsets().iter().position(|&o|o==off) { return self.words[i].into(); } if [8,0x90,0x94].contains(&off) { return 0; } }
  cx.unmodeled();0
 }
 fn write(&mut self,cx:&mut Cx<'_>,address:u64,size:u8,value:u64) {
  let off=address.wrapping_sub(BASE);
  if size==4 && value<=u32::MAX.into() { if let Some(i)=offsets().iter().position(|&o|o==off) { self.words[i]=value as u32;return; } if [0x90,0x94].contains(&off) && value==0 {return;} }
  cx.unmodeled();
 }
 fn save(&self)->Value { serde_json::to_value(self).unwrap_or(Value::Null) }
 fn restore(&mut self,v:&Value)->Result<(),String> { let x:Self=serde_json::from_value(v.clone()).map_err(|e|e.to_string())?;self.validate(&x)?;*self=x;Ok(()) }
 fn checkpoint(&self)->Result<Checkpoint,String> {Checkpoint::encode(self.name(),self)}
 fn validate_checkpoint(&self,c:&Checkpoint)->Result<(),String> {self.validate(&c.decode::<Self>(self.name())?)}
 fn restore_checkpoint(&mut self,c:&Checkpoint)->Result<(),String> {self.validate_checkpoint(c)?;*self=c.decode(self.name())?;Ok(())}
}
#[cfg(test)] mod tests {
 use super::*; use fujimod_emulator_devices::test_host::TestHost;
 #[test] fn bounded_state_and_negative_controls(){
  let mut d=HdmiOffline::new(0);let mut h=TestHost::new();assert_eq!(offsets().len(),151);
  for o in offsets() {let mut c=h.cx(); d.write(&mut c,BASE+o,4,0xa5a55a5a);assert!(!c.is_unmodeled());let mut c=h.cx();assert_eq!(d.read(&mut c,BASE+o,4),0xa5a55a5a);assert!(!c.is_unmodeled());}
  let cp=d.checkpoint().unwrap();assert!(HdmiOffline::new(0).restore_checkpoint(&cp).is_ok());assert!(HdmiOffline::new(1).restore_checkpoint(&cp).is_err());
  for o in [8,0x90,0x94] {let mut c=h.cx();assert_eq!(d.read(&mut c,BASE+o,4),0);assert!(!c.is_unmodeled());}
  for o in [0x90,0x94] {let mut c=h.cx();d.write(&mut c,BASE+o,4,0);assert!(!c.is_unmodeled());let mut c=h.cx();d.write(&mut c,BASE+o,4,1);assert!(c.is_unmodeled());}
  for (o,size,value) in [(8,4,0),(0,4,0),(0x10,4,0),(4,1,0),(4,2,0),(0x2fd,4,0)] {let mut c=h.cx();d.write(&mut c,BASE+o,size,value);assert!(c.is_unmodeled());}
  for (o,size) in [(0,4),(0x10,4),(4,1),(4,2),(0x2fd,4)] {let mut c=h.cx();d.read(&mut c,BASE+o,size);assert!(c.is_unmodeled());}
 }
}
#[cfg(test)] mod archived_transcript {
 use super::*; use fujimod_emulator_devices::test_host::TestHost;
 #[test] fn three_seeds_reproduce_original_accesses_and_retained_words() {
  let path=std::env::var("HDMI_TRANSCRIPT").expect("HDMI_TRANSCRIPT points to saved isolated original-call output");
  let transcript:Value=serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
  for case in transcript["cases"].as_array().unwrap() {
   let seed=case["seed"].as_u64().unwrap() as u32; let mut d=HdmiOffline::new(seed);let mut h=TestHost::new();
   let actions=case["accesses"].as_array().unwrap();assert_eq!(actions.len(),196);
   for a in actions {let off=a["offset"].as_u64().unwrap();let val=a["value"].as_u64().unwrap();let mut cx=h.cx();
    match a["kind"].as_str().unwrap() {"read"=>assert_eq!(d.read(&mut cx,BASE+off,4),val,"read at {off:x}"),"write"=>d.write(&mut cx,BASE+off,4,val),_=>panic!("unexpected action")};assert!(!cx.is_unmodeled(),"refused {off:x}");
   }
   for (o,v) in case["final_registers"].as_object().unwrap() {let off=u64::from_str_radix(o,16).unwrap();let mut cx=h.cx();assert_eq!(d.read(&mut cx,BASE+off,4),v.as_u64().unwrap(),"final {off:x}");assert!(!cx.is_unmodeled());}
  }
 }
}
