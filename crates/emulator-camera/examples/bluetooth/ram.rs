//! Read-only diagnostics for a stopped board. Translate guest pages separately.
use fujimod_emulator_cpu::Access;
use fujimod_emulator_session::Session;
use std::{ffi::OsString, io::Write, path::PathBuf};

pub struct Dump {
    core: Option<usize>,
    address: u64,
    length: usize,
    path: PathBuf,
}

fn number(s: Option<OsString>) -> Result<u64, String> {
    let s = s
        .as_deref()
        .and_then(|v| v.to_str())
        .ok_or("expected a number for --inspect-ram")?;
    match s.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => s.parse(),
    }
    .map_err(|_| format!("invalid --inspect-ram number {s}"))
}

impl Dump {
    pub fn parse(args: &mut impl Iterator<Item = OsString>) -> Result<Self, String> {
        let core = match args.next() {
            Some(value) if value == "physical" => None,
            value => Some(usize::try_from(number(value)?).map_err(|_| "invalid core")?),
        };
        let address = number(args.next())?;
        let count = number(args.next())?;
        if !(1..=16 * 1024 * 1024).contains(&count) || address.checked_add(count - 1).is_none() {
            return Err("expected a non-wrapping RAM range of 1 byte to 16 MiB".into());
        }
        let path = PathBuf::from(args.next().ok_or("missing --inspect-ram output path")?);
        Ok(Self {
            core,
            address,
            length: count as usize,
            path,
        })
    }

    pub fn save(&self, session: &Session) -> Result<(), String> {
        let mut bytes = vec![0; self.length];
        let mut first = None;
        self.read(&mut bytes, |at, chunk| {
            let pa = match self.core {
                Some(core) => session.board.guest_physical(core, at, Access::Read)?,
                None => at,
            };
            first.get_or_insert(pa);
            session.board.inspect_physical(pa, chunk)
        })?;
        let mut file =
            std::fs::File::create_new(&self.path).map_err(|e| format!("create RAM dump: {e}"))?;
        file.write_all(&bytes)
            .map_err(|e| format!("write RAM dump: {e}"))?;
        println!(
            "{}",
            serde_json::json!({"inspected_ram":{"core":self.core,"start":format!("{:#x}",self.address),"first_physical":format!("{:#x}",first.unwrap()),"length":self.length}})
        );
        Ok(())
    }

    fn read(
        &self,
        bytes: &mut [u8],
        mut read: impl FnMut(u64, &mut [u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut offset = 0;
        while offset < self.length {
            let at = self.address + offset as u64;
            let end = (offset + 4096 - (at as usize & 4095)).min(self.length);
            read(at, &mut bytes[offset..end])?;
            offset = end;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dump(input: &str) -> Result<Dump, String> {
        Dump::parse(&mut input.split_whitespace().map(OsString::from))
    }
    #[test]
    fn checks_the_entire_requested_range() {
        for s in [
            "a 0 1 out",
            "0 0 0 out",
            "0 0 0x1000001 out",
            "0 0xffffffffffffffff 2 out",
            "0 0 1",
            "physical 0xffffffffffffffff 2 out",
            "physical 0 0 out",
        ] {
            assert!(dump(s).is_err(), "{s}");
        }
        assert_eq!(dump("0 0xffffffffffffffff 1 out").unwrap().core, Some(0));
        assert_eq!(dump("physical 0x1000 1 out").unwrap().core, None);
    }

    #[test]
    fn translates_each_page_once_and_stops_on_a_failed_read() {
        let d = dump("2 0x1ffe 4100 out").unwrap();
        let mut bytes = vec![0; d.length];
        let mut seen = Vec::new();
        d.read(&mut bytes, |at, chunk| {
            seen.push((at, chunk.len()));
            chunk.fill((at >> 12) as u8);
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, [(0x1ffe, 2), (0x2000, 4096), (0x3000, 2)]);
        assert_eq!(&bytes[..3], &[1, 1, 2]);
        assert_eq!(&bytes[4097..], &[2, 3, 3]);
        let err = d.read(&mut bytes, |at, _| match at {
            0x1ffe => Ok(()),
            0x2000 => Err("unmapped".into()),
            _ => panic!("continued after failure"),
        });
        assert_eq!(err.unwrap_err(), "unmapped");
    }
}
