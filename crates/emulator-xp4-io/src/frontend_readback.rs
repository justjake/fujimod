//! Two frontend fields, retained only after a supported guest write.
use fujimod_emulator_devices::{Cx,Device,checkpoint::Checkpoint};
use serde::{Serialize,Deserialize};use serde_json::Value;
pub const BASE:u64=0xfff50184;const MASK:u32=0x1fff1fff;
#[derive(Clone,Serialize,Deserialize,Default)] #[serde(deny_unknown_fields)]
pub struct FrontendReadback {words:[Option<u32>;2]}
impl FrontendReadback {pub fn new()->Self{Self::default()}
 fn index(a:u64,n:u8)->Option<usize>{if n==4 && (a==BASE||a==BASE+4) {Some(((a-BASE)/4) as usize)}else{None}}
 fn valid(x:&Self)->Result<(),String>{if x.words.iter().flatten().any(|v|v & !MASK!=0){Err("Invalid frontend readback checkpoint".into())}else{Ok(())}}
}
impl Device for FrontendReadback {
 fn name(&self)->&'static str {"xp4-gfx-frontend-readback"}
 fn read(&mut self,cx:&mut Cx<'_>,a:u64,n:u8)->u64 {if let Some(i)=Self::index(a,n) {if let Some(v)=self.words[i] {return v.into()}} cx.unmodeled();0}
 fn write(&mut self,cx:&mut Cx<'_>,a:u64,n:u8,v:u64){if let Some(i)=Self::index(a,n) {if v<=u32::MAX as u64 && (v as u32)&!MASK==0 {self.words[i]=Some(v as u32);return}}cx.unmodeled();}
 fn save(&self)->Value {serde_json::to_value(self).unwrap_or(Value::Null)}
 fn restore(&mut self,v:&Value)->Result<(),String>{let x:Self=serde_json::from_value(v.clone()).map_err(|e|e.to_string())?;Self::valid(&x)?;*self=x;Ok(())}
 fn checkpoint(&self)->Result<Checkpoint,String>{Checkpoint::encode(self.name(),self)}
 fn validate_checkpoint(&self,c:&Checkpoint)->Result<(),String>{Self::valid(&c.decode::<Self>(self.name())?)}
 fn restore_checkpoint(&mut self,c:&Checkpoint)->Result<(),String>{self.validate_checkpoint(c)?;*self=c.decode(self.name())?;Ok(())}
}
#[cfg(test)] mod tests {
 use super::*;use fujimod_emulator_devices::test_host::TestHost;
 #[test] fn distinct_writes_uninitialized_and_snapshot(){let mut d=FrontendReadback::new();let mut h=TestHost::new();for a in [BASE,BASE+4]{let mut c=h.cx();d.read(&mut c,a,4);assert!(c.refusal().is_some());}let mut c=h.cx();d.write(&mut c,BASE,4,0x01230567);assert!(c.refusal().is_none());let mut c=h.cx();assert_eq!(d.read(&mut c,BASE,4),0x01230567);let mut c=h.cx();d.read(&mut c,BASE+4,4);assert!(c.refusal().is_some());let cp=d.checkpoint().unwrap();let mut restored=FrontendReadback::new();restored.restore_checkpoint(&cp).unwrap();let mut c=h.cx();restored.read(&mut c,BASE+4,4);assert!(c.refusal().is_some());let mut c=h.cx();restored.write(&mut c,BASE+4,4,0x1abc0456);assert!(c.refusal().is_none());let mut c=h.cx();assert_eq!(restored.read(&mut c,BASE+4,4),0x1abc0456);let mut c=h.cx();assert_eq!(restored.read(&mut c,BASE,4),0x01230567);let mut c=h.cx();restored.write(&mut c,BASE,4,0);assert!(c.refusal().is_none());let mut c=h.cx();assert_eq!(restored.read(&mut c,BASE,4),0);assert!(h.effects.is_empty());}
 #[test] fn bad_access_and_corrupt_state_do_not_mutate(){let mut d=FrontendReadback::new();let mut h=TestHost::new();for(a,n,v)in[(BASE,4,0x20000000),(BASE,4,0x2000),(BASE,1,1),(BASE+1,4,1),(BASE+8,4,1),(BASE,4,1u64<<32)]{let old=d.save();let mut c=h.cx();d.write(&mut c,a,n,v);assert!(c.refusal().is_some());assert_eq!(d.save(),old);}for(a,n)in[(BASE,1),(BASE+1,4),(BASE+8,4)]{let mut c=h.cx();d.read(&mut c,a,n);assert!(c.refusal().is_some());}let old=d.save();assert!(d.restore(&serde_json::json!({"words":[1,0x2000]})).is_err());assert_eq!(d.save(),old);assert!(h.effects.is_empty());}
}
