//! Host wall tracing for an interactive HVF run.
use fujimod_emulator_cpu::window_probe_ns;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Write;

#[derive(Clone, Copy, Default)]
struct Run {
    queued: u64,
    start: u64,
    first_native: u64,
    end: u64,
    guest_start: u64,
    guest_ns: u64,
    native_wall_ns: u64,
    local_mmio: u64,
    owner_yields: u64,
}

#[derive(Clone, Copy, Default)]
pub(super) struct ProfileClass {
    count: u64,
    wall_ns: u64,
    thread_ns: u64,
    guest_ns: u64,
    worker_ns: u64,
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct Access {
    address: u64,
    write: bool,
    width: u64,
}

#[derive(Clone, Copy)]
struct AccessSample {
    access: Access,
    entry: u64,
    returned: u64,
    guest: u64,
    service_start: u64,
    end: u64,
    paused: u64,
}

pub(super) struct Profile {
    access_counts: RefCell<HashMap<Access, u64>>,
    access_samples: RefCell<Vec<AccessSample>>,
    access_sample: Cell<Option<AccessSample>>,
    id: u64,
    random: Cell<u64>,
    current: Cell<Option<Run>>,
    runs: RefCell<Vec<Run>>,
    pauses: RefCell<Vec<(u64, u64)>>,
    exits: RefCell<[ProfileClass; 68]>,
    handler: Cell<Option<(usize, u64, u64)>>,
}

impl Profile {
    pub(super) fn new(id: u64) -> Self {
        Self {
            id,
            access_counts: RefCell::default(),
            access_samples: RefCell::default(),
            access_sample: Cell::new(None),
            random: Cell::new(0x3616_45a0_3795_cbbc ^ id),
            current: Cell::new(None),
            runs: RefCell::default(),
            pauses: RefCell::default(),
            exits: RefCell::new([ProfileClass::default(); 68]),
            handler: Cell::new(None),
        }
    }

    pub(super) fn begin(&self, queued: u64, guest: Option<u64>) {
        self.current.set(Some(Run {
            queued,
            start: window_probe_ns(),
            guest_start: guest.unwrap_or(u64::MAX),
            ..Run::default()
        }));
    }

    pub(super) fn enter_native(&self) {
        if let Some(mut run) = self.current.get()
            && run.first_native == 0
        {
            run.first_native = window_probe_ns();
            self.current.set(Some(run));
        }
    }

    pub(super) fn native_call(&self, elapsed: u64) {
        if let Some(mut run) = self.current.get() {
            run.native_wall_ns += elapsed;
            self.current.set(Some(run));
        }
    }

    pub(super) fn local_mmio(&self) {
        if let Some(mut run) = self.current.get() {
            run.local_mmio += 1;
            self.current.set(Some(run));
        }
    }

    pub(super) fn pause(&self, started: u64) {
        if let Some(mut run) = self.current.get() {
            run.owner_yields += 1;
            self.current.set(Some(run));
        }
        let ended = window_probe_ns();
        if let Some(mut sample) = self.access_sample.get() {
            sample.paused += ended.saturating_sub(started.max(sample.service_start));
            self.access_sample.set(Some(sample));
        }
        self.pauses.borrow_mut().push((started, ended));
        if let Some((class, begin, parked)) = self.handler.get() {
            self.handler.set(Some((
                class,
                begin,
                parked + ended.saturating_sub(started.max(begin)),
            )));
        }
    }

    pub(super) fn finish(&self, guest: Option<u64>) {
        self.finish_handler();
        if let Some(mut run) = self.current.take() {
            run.end = window_probe_ns();
            run.guest_ns = guest.unwrap_or(0).saturating_sub(run.guest_start);
            self.runs.borrow_mut().push(run);
        }
    }

    pub(super) fn sample(&self) -> bool {
        let mut random = self.random.get();
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        self.random.set(random);
        self.current.get().is_some() && random & 63 == 0
    }

    pub(super) fn data_abort(&self, address: u64, syndrome: u64, sample: Option<(u64, u64, u64)>) {
        let access = Access {
            address,
            write: syndrome & (1 << 6) != 0,
            width: if syndrome & (1 << 24) == 0 {
                0
            } else {
                1 << (syndrome >> 22 & 3)
            },
        };
        *self.access_counts.borrow_mut().entry(access).or_default() += 1;
        if let Some((returned, wall, guest)) = sample {
            self.access_sample.set(Some(AccessSample {
                access,
                entry: returned.saturating_sub(wall),
                returned,
                guest,
                service_start: window_probe_ns(),
                end: 0,
                paused: 0,
            }));
        }
    }

    pub(super) fn finish_handler(&self) {
        if let Some(mut sample) = self.access_sample.take() {
            sample.end = window_probe_ns();
            self.access_samples.borrow_mut().push(sample);
        }
        if let Some((class, begin, parked)) = self.handler.take() {
            self.exits.borrow_mut()[class].worker_ns += window_probe_ns()
                .saturating_sub(begin)
                .saturating_sub(parked);
        }
    }

    pub(super) fn sample_exit(&self, class: usize, wall: u64, thread: u64, guest: u64) {
        self.handler.set(Some((class, window_probe_ns(), 0)));
        let mut exits = self.exits.borrow_mut();
        let row = &mut exits[class];
        row.count += 1;
        row.wall_ns += wall;
        row.thread_ns += thread;
        row.guest_ns += guest;
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        for (class, exit) in self.exits.get_mut().iter().copied().enumerate() {
            if exit.count != 0 {
                eprintln!(
                    "HVF_BUDGET_EXIT core={} class={class} count={} wall={} thread={} guest={} worker={}",
                    self.id,
                    exit.count,
                    exit.wall_ns,
                    exit.thread_ns,
                    exit.guest_ns,
                    exit.worker_ns
                );
            }
        }
        if let Some(path) = std::env::var_os("FUJIMOD_WINDOW_TRACE_FILE") {
            let path = std::path::PathBuf::from(path);
            let result = (|| -> std::io::Result<()> {
                let runs = path.with_file_name(format!("budget-hvf-{}.tsv", self.id));
                let mut output = std::io::BufWriter::new(std::fs::File::create(runs)?);
                writeln!(
                    output,
                    "queued\tstart\tfirst_native\tend\tguest_ns\tnative_wall_ns\tlocal_mmio\towner_yields"
                )?;
                for run in self.runs.get_mut() {
                    writeln!(
                        output,
                        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                        run.queued,
                        run.start,
                        run.first_native,
                        run.end,
                        run.guest_ns,
                        run.native_wall_ns,
                        run.local_mmio,
                        run.owner_yields
                    )?;
                }
                output.flush()?;
                let pauses = path.with_file_name(format!("budget-hvf-{}-pauses.tsv", self.id));
                let mut output = std::io::BufWriter::new(std::fs::File::create(pauses)?);
                writeln!(output, "start\tend")?;
                for (start, end) in self.pauses.get_mut() {
                    writeln!(output, "{start}\t{end}")?;
                }
                output.flush()?;
                let counts = path.with_file_name(format!("budget-reg-{}-counts.tsv", self.id));
                let mut output = std::io::BufWriter::new(std::fs::File::create(counts)?);
                writeln!(output, "address\twrite\tbytes\tcount")?;
                for (access, count) in self.access_counts.get_mut() {
                    writeln!(
                        output,
                        "{:x}\t{}\t{}\t{count}",
                        access.address,
                        u8::from(access.write),
                        access.width
                    )?;
                }
                output.flush()?;
                let samples = path.with_file_name(format!("budget-reg-{}-samples.tsv", self.id));
                let mut output = std::io::BufWriter::new(std::fs::File::create(samples)?);
                writeln!(
                    output,
                    "address\twrite\tbytes\tentry\treturned\tguest\tservice_start\tend\tpaused"
                )?;
                for row in self.access_samples.get_mut() {
                    writeln!(
                        output,
                        "{:x}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                        row.access.address,
                        u8::from(row.access.write),
                        row.access.width,
                        row.entry,
                        row.returned,
                        row.guest,
                        row.service_start,
                        row.end,
                        row.paused
                    )?;
                }
                output.flush()
            })();
            if let Err(error) = result {
                eprintln!("Could not write the HVF wall budget profile: {error}");
            }
        }
    }
}
