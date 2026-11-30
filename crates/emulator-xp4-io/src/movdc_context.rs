//! Optional exact-address diagnostic write observer. No hardware effects.
use std::collections::{BTreeMap, BTreeSet};
use fujimod_emulator_devices::{Cx, Device};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovdcContext { addresses: BTreeSet<u64>, values: BTreeMap<u64,u32> }
impl MovdcContext {
    pub fn new(addresses: &[u64]) -> Result<Self,String> {
        let unique: BTreeSet<_> = addresses.iter().copied().collect();
        if unique.is_empty() || unique.len()!=addresses.len() || unique.iter().any(|&a| a%4!=0 || a>u32::MAX as u64-3) {
            return Err("Invalid context observer addresses".into());
        }
        Ok(Self {addresses:unique, values:BTreeMap::new()})
    }
    pub fn ranges(&self) -> Vec<(u64,u64)> {
        let mut ranges:Vec<(u64,u64)>=Vec::new();
        for &a in &self.addresses {
            if let Some((_,end))=ranges.last_mut() && *end==a { *end+=4; } else { ranges.push((a,a+4)); }
        }
        ranges
    }
    fn validate(&self, s:&Self)->Result<(),String> {
        if self.addresses!=s.addresses || s.values.keys().any(|a| !self.addresses.contains(a)) { return Err("Invalid context observer checkpoint".into()); }
        Ok(())
    }
}
impl Device for MovdcContext {
    fn name(&self)->&'static str { "gfx-movdc-context-write-sink" }
    fn read(&mut self,cx:&mut Cx<'_>,_:u64,_:u8)->u64 { cx.unmodeled(); 0 }
    fn write(&mut self,cx:&mut Cx<'_>,a:u64,size:u8,v:u64) {
        if size!=4 || v>u32::MAX as u64 || !self.addresses.contains(&a) { cx.unmodeled(); return; }
        self.values.insert(a,v as u32);
    }
    fn save(&self)->Value { json!(self) }
    fn checkpoint(&self)->Result<fujimod_emulator_devices::checkpoint::Checkpoint,String> {
        fujimod_emulator_devices::checkpoint::Checkpoint::encode(self.name(),self)
    }
    fn validate_checkpoint(&self,c:&fujimod_emulator_devices::checkpoint::Checkpoint)->Result<(),String> { self.validate(&c.decode(self.name())?) }
    fn restore_checkpoint(&mut self,c:&fujimod_emulator_devices::checkpoint::Checkpoint)->Result<(),String> {
        let s:Self=c.decode(self.name())?; self.validate(&s)?; *self=s; Ok(())
    }
    fn restore(&mut self,v:&Value)->Result<(),String> {
        let s:Self=serde_json::from_value(v.clone()).map_err(|e|e.to_string())?; self.validate(&s)?; *self=s; Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use fujimod_emulator_devices::{Host,Record};
    #[derive(Default)] struct H { events:usize, irqs:usize, records:usize }
    impl Host for H {
        fn now(&self)->u64{0} fn schedule(&mut self,_:usize,_:u64,_:u64){self.events+=1}
        fn set_irq(&mut self,_:u32,_:bool){self.irqs+=1} fn raise_irq(&mut self,_:usize,_:u32)->Result<(),String>{self.irqs+=1;Ok(())}
        fn ram_read(&self,_:u64,_:&mut[u8])->Result<(),String>{Err("no RAM".into())}
        fn ram_write(&mut self,_:u64,_:&[u8])->Result<(),String>{Err("no RAM".into())}
        fn record(&mut self,_:Record){self.records+=1}
    }
    #[test] fn exact_write_read_and_width_refusals() {
        let mut d=MovdcContext::new(&[0xfff50318,0xfff50320]).unwrap(); let mut h=H::default();
        d.write(&mut Cx::new(&mut h,0,0,0),0xfff50318,4,0x02040504); let before=d.save();
        for (a,n) in [(0xfff50318,1),(0xfff5031c,4),(0xfff50319,4)] { let mut cx=Cx::new(&mut h,0,0,0); d.write(&mut cx,a,n,1); assert!(cx.refusal().is_some()); }
        let mut cx=Cx::new(&mut h,0,0,0); d.write(&mut cx,0xfff50318,4,1u64<<32); assert!(cx.refusal().is_some());
        let mut cx=Cx::new(&mut h,0,0,0); d.read(&mut cx,0xfff50318,4); assert!(cx.refusal().is_some());
        assert_eq!(d.save(),before); assert_eq!((h.events,h.irqs,h.records),(0,0,0));
    }
    #[test] fn construction_checkpoint_and_ownership() {
        assert!(MovdcContext::new(&[]).is_err()); assert!(MovdcContext::new(&[1]).is_err()); assert!(MovdcContext::new(&[4,4]).is_err());
        let mut d=MovdcContext::new(&[4,8,16]).unwrap(); assert_eq!(d.ranges(),vec![(4,12),(16,20)]);
        let mut h=H::default(); d.write(&mut Cx::new(&mut h,0,0,0),4,4,123); let expected=d.save(); let c=d.checkpoint().unwrap(); let mut copy=MovdcContext::new(&[4,8,16]).unwrap(); copy.restore_checkpoint(&c).unwrap(); assert_eq!(copy.save(),expected); d.restore_checkpoint(&c).unwrap();
        let other=MovdcContext::new(&[4,8]).unwrap(); assert!(other.validate_checkpoint(&c).is_err());
        let bad=json!({"addresses":[4,8,16],"values":{"12":3}}); assert!(d.restore(&bad).is_err());
    }
}
