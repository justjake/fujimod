//! In-memory diagnostic artifact storage for model observation tests.
use crate::state::export::{self, Encoding, Reference, Sink};
use serde_json::Value;

#[derive(Default)]
pub struct Memory(pub Vec<u8>);
impl Sink for Memory {
    fn store(&mut self, encoding: Encoding, bytes: &[u8]) -> Result<Reference, String> {
        let reference = Reference {
            path: "memory.bin".into(),
            offset: self.0.len() as u64,
            length: bytes.len(),
            encoding,
        };
        self.0.extend_from_slice(bytes);
        Ok(reference)
    }
}
impl Memory {
    pub fn expand(&self, value: Value) -> Value {
        export::expand(value, &mut |r| {
            assert_eq!(r.path, "memory.bin");
            Ok(self.0[r.offset as usize..r.offset as usize + r.length].to_vec())
        })
        .unwrap()
    }
}
