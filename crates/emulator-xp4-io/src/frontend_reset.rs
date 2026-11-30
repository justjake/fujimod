//! Reconstructed frontend reset acknowledgment; no other hardware effects.
use fujimod_emulator_devices::{Cx,Device,checkpoint::Checkpoint};
use serde::{Serialize,Deserialize};
use serde_json::Value;
pub const ADDRESS:u64=0xfff50000;
#[derive(Clone,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrontendReset { delay:u64, generation:u64, deadline:Option<u64>, ready:bool }
impl FrontendReset {
 pub fn new(delay:u64)->Self {Self{delay,generation:0,deadline:None,ready:false}}
 fn valid(&self,other:&Self)->Result<(),String> {
  if self.delay!=other.delay || (other.ready && (other.generation==0 || other.deadline.is_some() || other.delay==0)) || (other.generation==0 && (other.ready || other.deadline.is_some())) || (other.generation>0 && !other.ready && ((other.delay>0)!=other.deadline.is_some())) || other.deadline.is_some_and(|v|v<other.delay) {return Err("Invalid frontend reset checkpoint".into())} Ok(())
 }
}
impl Device for FrontendReset {
 fn name(&self)->&'static str {"xp4-gfx-frontend-reset"}
 fn read(&mut self,cx:&mut Cx<'_>,a:u64,n:u8)->u64 {if a==ADDRESS&&n==4 {return self.ready.into()} cx.unmodeled();0}
 fn write(&mut self,cx:&mut Cx<'_>,a:u64,n:u8,v:u64) {
  if a!=ADDRESS||n!=4||v!=0 {cx.unmodeled();return}
  let Some(g)=self.generation.checked_add(1) else {cx.fail("Frontend reset generation overflow");return};
  let deadline=if self.delay==0 {None} else {match cx.now().checked_add(self.delay) {Some(t)=>Some(t),None=>{cx.fail("Frontend reset deadline overflow");return}}};
  self.generation=g;self.deadline=deadline;self.ready=false;if let Some(at)=deadline {cx.schedule(at,g)}
 }
 fn event(&mut self,cx:&mut Cx<'_>,token:u64) {if token==self.generation && self.deadline.is_some_and(|d|d<=cx.now()) {self.ready=true;self.deadline=None}}
 fn next_deadline(&self,_:u64)->Option<u64> {self.deadline}
 fn pollable(&self,a:u64,n:u8)->bool {a==ADDRESS&&n==4}
 fn save(&self)->Value {serde_json::to_value(self).unwrap_or(Value::Null)}
 fn restore(&mut self,v:&Value)->Result<(),String>{let x:Self=serde_json::from_value(v.clone()).map_err(|e|e.to_string())?;self.valid(&x)?;*self=x;Ok(())}
 fn checkpoint(&self)->Result<Checkpoint,String>{Checkpoint::encode(self.name(),self)}
 fn validate_checkpoint(&self,c:&Checkpoint)->Result<(),String>{self.valid(&c.decode::<Self>(self.name())?)}
 fn restore_checkpoint(&mut self,c:&Checkpoint)->Result<(),String>{self.validate_checkpoint(c)?;*self=c.decode(self.name())?;Ok(())}
}
#[cfg(test)] mod tests {
 use super::*;use fujimod_emulator_devices::test_host::TestHost;
 fn read(d:&mut FrontendReset,h:&mut TestHost)->u64{let mut c=h.cx();let v=d.read(&mut c,ADDRESS,4);assert!(c.refusal().is_none());v}
 fn write(d:&mut FrontendReset,h:&mut TestHost){let mut c=h.cx();d.write(&mut c,ADDRESS,4,0);assert!(c.refusal().is_none());}
 #[test] fn delayed_never_ready_stale_and_checkpoint(){for delay in [0,64,256] {let mut d=FrontendReset::new(delay);let mut h=TestHost::new();assert_eq!(read(&mut d,&mut h),0);write(&mut d,&mut h);let cp=d.checkpoint().unwrap();let mut restored=FrontendReset::new(delay);restored.restore_checkpoint(&cp).unwrap();assert!(FrontendReset::new(delay+1).restore_checkpoint(&cp).is_err());
  if delay>0 {h.now=delay-1;d.event(&mut h.cx(),1);assert_eq!(read(&mut d,&mut h),0);h.now=delay;d.event(&mut h.cx(),0);assert_eq!(read(&mut d,&mut h),0);d.event(&mut h.cx(),1);assert_eq!(read(&mut d,&mut h),1);restored.event(&mut h.cx(),1);assert_eq!(read(&mut restored,&mut h),1);write(&mut d,&mut h);d.event(&mut h.cx(),1);assert_eq!(read(&mut d,&mut h),0);h.now+=delay;d.event(&mut h.cx(),2);assert_eq!(read(&mut d,&mut h),1);} else {h.now=100000;d.event(&mut h.cx(),1);assert_eq!(read(&mut d,&mut h),0);} assert!(h.effects.is_empty());}}
 #[test] fn refusal_is_atomic_and_overflow_safe(){let mut d=FrontendReset::new(64);let mut h=TestHost::new();for (a,n,v) in [(ADDRESS,4,1),(ADDRESS,1,0),(ADDRESS+4,4,0),(ADDRESS+1,4,0)] {let before=d.save();let mut c=h.cx();d.write(&mut c,a,n,v);assert!(c.refusal().is_some());assert_eq!(d.save(),before);}for (a,n) in [(ADDRESS,1),(ADDRESS+4,4),(ADDRESS+1,4)] {let before=d.save();let mut c=h.cx();d.read(&mut c,a,n);assert!(c.refusal().is_some());assert_eq!(d.save(),before);}h.now=u64::MAX;let before=d.save();let mut c=h.cx();d.write(&mut c,ADDRESS,4,0);assert!(c.refusal().is_some());assert_eq!(d.save(),before);assert!(h.effects.is_empty());}
}
