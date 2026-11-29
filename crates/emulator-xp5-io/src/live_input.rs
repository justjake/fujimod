//! Research aid: inputs typed into a running session from outside.
//!
//! `FUJIMOD_LIVE_INPUT` names a text file a console appends to. Each line is one press:
//! `SEQ adc CHANNEL SAMPLE DURATION_MS`, `SEQ gpio PORT PIN LEVEL DURATION_MS` or
//! `SEQ stick CHANNEL SAMPLE PORT PIN DURATION_MS` (a focus stick tilt: the ladder sample first,
//! the stick's common contact low 60 ms later, both released together) or
//! `SEQ touch X Y DURATION_MS` (one finger on the touch panel at panel coordinates X, Y: the
//! panel's interrupt pad, GPIO 0.2, pulses high when the finger lands and when it lifts) or
//! `SEQ dial TIMER_CHANNEL COUNTS` (COUNTS signed, added to an externally counted timer). A line is
//! taken once, when its SEQ exceeds every SEQ seen so far; the press starts at the guest time
//! of the next device read and lasts DURATION_MS guest milliseconds. This exists for bodies
//! whose controls are not cataloged yet; it is not a model of anything.
use std::sync::Mutex;
use std::time::Instant;

#[derive(Clone, Copy)]
enum Kind {
    Adc {
        channel: usize,
        sample: u16,
    },
    Gpio {
        port: usize,
        pin: usize,
        level: bool,
    },
}
struct Press {
    kind: Kind,
    start_ns: u64,
    end_ns: u64,
    started: bool,
}
#[derive(Default)]
struct Live {
    path: Option<String>,
    checked: Option<Instant>,
    seen: u64,
    presses: Vec<Press>,
    dials: [i64; 16],
    /// Fingers put on the touch panel: start, end, x, y.
    touches: Vec<(u64, u64, u16, u16)>,
    /// Guest time of the latest device access, for readers that are not given the time.
    now_ns: u64,
}
static LIVE: Mutex<Option<Live>> = Mutex::new(None);

/// Whether this process reads a live input file: devices then leave the words it changes to
/// their own reads instead of a published fast path.
pub fn active() -> bool {
    static ACTIVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ACTIVE.get_or_init(|| std::env::var_os("FUJIMOD_LIVE_INPUT").is_some())
}

fn with<R>(now_ns: u64, f: impl FnOnce(&mut Live) -> R) -> Option<R> {
    let mut guard = LIVE.lock().ok()?;
    let live = guard.get_or_insert_with(|| Live {
        path: std::env::var("FUJIMOD_LIVE_INPUT").ok(),
        ..Live::default()
    });
    let path = live.path.clone()?;
    if live.checked.is_none_or(|at| at.elapsed().as_millis() >= 20) {
        live.checked = Some(Instant::now());
        if let Ok(text) = std::fs::read_to_string(&path) {
            for line in text.lines() {
                let fields: Vec<&str> = line.split_whitespace().collect();
                let Some(seq) = fields.first().and_then(|s| s.parse::<u64>().ok()) else {
                    continue;
                };
                if seq <= live.seen {
                    continue;
                }
                let number = |i: usize| fields.get(i).and_then(|s| s.parse::<u64>().ok());
                let parsed = match fields.get(1).copied() {
                    Some("adc") => number(2).zip(number(3)).zip(number(4)).map(|((c, s), d)| {
                        (
                            Kind::Adc {
                                channel: c as usize,
                                sample: s.min(4095) as u16,
                            },
                            d,
                        )
                    }),
                    Some("gpio") => number(2).zip(number(3)).zip(number(4)).zip(number(5)).map(
                        |(((port, pin), level), d)| {
                            (
                                Kind::Gpio {
                                    port: port as usize,
                                    pin: pin as usize,
                                    level: level != 0,
                                },
                                d,
                            )
                        },
                    ),
                    _ => None,
                };
                live.seen = seq;
                eprintln!(
                    "FUJIMOD XP5 live input: {} at {} ms",
                    fields[1..].join(" "),
                    now_ns / 1_000_000
                );
                if fields.get(1).copied() == Some("stick") {
                    let stick = number(2)
                        .zip(number(3))
                        .zip(number(4))
                        .zip(number(5))
                        .zip(number(6));
                    if let Some(((((channel, sample), port), pin), duration_ms)) = stick {
                        let end_ns = now_ns.saturating_add(duration_ms.saturating_mul(1_000_000));
                        live.presses.push(Press {
                            kind: Kind::Adc {
                                channel: channel as usize,
                                sample: sample.min(4095) as u16,
                            },
                            start_ns: now_ns,
                            end_ns: end_ns.saturating_add(60_000_000),
                            started: false,
                        });
                        live.presses.push(Press {
                            kind: Kind::Gpio {
                                port: port as usize,
                                pin: pin as usize,
                                level: false,
                            },
                            start_ns: now_ns.saturating_add(60_000_000),
                            end_ns,
                            started: false,
                        });
                    }
                    continue;
                }
                if fields.get(1).copied() == Some("touch") {
                    if let Some(((x, y), duration_ms)) = number(2).zip(number(3)).zip(number(4)) {
                        let end_ns = now_ns.saturating_add(duration_ms.saturating_mul(1_000_000));
                        live.touches.push((
                            now_ns,
                            end_ns,
                            x.min(0xffff) as u16,
                            y.min(0xffff) as u16,
                        ));
                        for at in [now_ns, end_ns] {
                            live.presses.push(Press {
                                kind: Kind::Gpio {
                                    port: 0,
                                    pin: 2,
                                    level: true,
                                },
                                start_ns: at,
                                end_ns: at.saturating_add(5_000_000),
                                started: false,
                            });
                        }
                    }
                    continue;
                }
                if fields.get(1).copied() == Some("dial") {
                    let counts = fields.get(3).and_then(|s| s.parse::<i64>().ok());
                    if let Some((channel, counts)) = number(2).zip(counts)
                        && let Some(dial) = live.dials.get_mut(channel as usize)
                    {
                        *dial += counts;
                    }
                    continue;
                }
                if let Some((kind, duration_ms)) = parsed {
                    live.presses.push(Press {
                        kind,
                        start_ns: now_ns,
                        end_ns: now_ns.saturating_add(duration_ms.saturating_mul(1_000_000)),
                        started: false,
                    });
                }
            }
        }
    }
    live.now_ns = live.now_ns.max(now_ns);
    Some(f(live))
}

/// The touch panel's one finger as of the latest device access: `(touching, x, y)`. After a
/// finger lifts it stays reported, not touching, at its last place.
pub fn touch() -> (bool, u16, u16) {
    let Ok(guard) = LIVE.lock() else {
        return (false, 0, 0);
    };
    let Some(live) = guard.as_ref() else {
        return (false, 0, 0);
    };
    match live.touches.iter().rev().find(|t| live.now_ns >= t.0) {
        Some(&(_, end, x, y)) => (live.now_ns < end, x, y),
        None => (false, 0, 0),
    }
}

/// The sample a held ladder key presents on `channel` now, if any.
pub fn adc(channel: usize, now_ns: u64) -> Option<u16> {
    with(now_ns, |live| {
        live.presses
            .retain(|p| !matches!(p.kind, Kind::Adc { .. }) || now_ns < p.end_ns);
        // The newest press on a channel wins: a switch left in one position (a press with a very
        // long duration) is moved by the next one.
        live.presses.iter().rev().find_map(|p| match p.kind {
            Kind::Adc { channel: c, sample } if c == channel && now_ns >= p.start_ns => {
                Some(sample)
            }
            _ => None,
        })
    })
    .flatten()
}

/// GPIO input levels to apply now: each press drives its level once, and the opposite
/// level once when it ends.
pub fn gpio(now_ns: u64) -> Vec<(usize, usize, bool)> {
    with(now_ns, |live| {
        let mut edges = Vec::new();
        for press in &mut live.presses {
            if let Kind::Gpio { port, pin, level } = press.kind {
                if !press.started && now_ns >= press.start_ns {
                    press.started = true;
                    edges.push((port, pin, level));
                }
                if now_ns >= press.end_ns {
                    edges.push((port, pin, !level));
                }
            }
        }
        live.presses
            .retain(|p| !matches!(p.kind, Kind::Gpio { .. }) || now_ns < p.end_ns);
        edges
    })
    .unwrap_or_default()
}

/// Counts turned into externally counted timer `channel` since the guest last loaded it.
pub fn dial(channel: usize, now_ns: u64) -> u32 {
    with(now_ns, |live| {
        live.dials.get(channel).copied().unwrap_or(0) as u32
    })
    .unwrap_or(0)
}

/// The guest loaded timer `channel`: its count starts again from the loaded word.
pub fn dial_loaded(channel: usize) {
    if let Ok(mut guard) = LIVE.lock()
        && let Some(dial) = guard.as_mut().and_then(|live| live.dials.get_mut(channel))
    {
        *dial = 0;
    }
}
