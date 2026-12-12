//! Camera Remote / XApp on a network the operator has already joined.
use fujimod_fuji_wireless::{
    Error, Result,
    client::{Access, Purpose},
    gallery::{self, BatchLimits, BatchSelection, Catalog, CatalogLimits, CatalogOrder, Profile},
    native::{self, Direct},
    remote_session::{Entry, bounded},
    storage::Disk,
};
use std::{future::pending, io::Write, net::Ipv4Addr, path::Path, time::Duration};

const HELP: &str = "wifi CAMERA_IPV4 LOCAL_IPV4 CLIENT_NAME COMMAND
  list OFFSET COUNT
  list-dates RANGE OFFSET COUNT
  list-stars RATINGS OFFSET COUNT
  newest COUNT
  thumbnail HANDLE FILE
  resized HANDLE RATE FILE
  download HANDLE EXPECTED_FILENAME DIRECTORY MAX_BYTES
  receive DIRECTORY
  frame legacy|gallery|xapp FILE
  capture legacy|gallery PREVIEW_FILE";
const ACCESS: Access = Access {
    polls: 100,
    interval: Duration::from_millis(100),
};
const TIME: Duration = Duration::from_secs(30);
const LIMITS: CatalogLimits = CatalogLimits {
    max_objects: 100_000,
    max_page: 100,
    max_thumbnail_bytes: 4 << 20,
};
const MAX_IMAGE: usize = 16 << 20;

fn invalid(message: &str) -> Error {
    Error::Protocol(message.to_owned())
}
fn file_error(e: impl std::fmt::Display) -> Error {
    Error::Destination(e.to_string())
}

struct Output<'a> {
    path: &'a Path,
    temp: tempfile::NamedTempFile,
}
impl<'a> Output<'a> {
    fn create(name: &'a str) -> Result<Self> {
        let path = Path::new(name);
        if path.file_name().is_none() || path.symlink_metadata().is_ok() {
            return Err(file_error("supply a new file path"));
        }
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let temp = tempfile::NamedTempFile::new_in(parent).map_err(file_error)?;
        Ok(Self { path, temp })
    }
    fn save(mut self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Err(invalid("empty image"));
        }
        self.temp.write_all(bytes).map_err(file_error)?;
        self.temp.as_file().sync_all().map_err(file_error)?;
        self.temp.persist_noclobber(self.path).map_err(file_error)?;
        println!("{} bytes written to {:?}", bytes.len(), self.path);
        Ok(())
    }
}
enum Task<'a> {
    Page(usize, usize),
    Filtered(gallery::TypedFilter, usize, usize),
    Newest(usize),
    Thumbnail(u32, Output<'a>),
    Resized(u32, u16, Output<'a>),
    Download(u32, &'a str, &'a str, u32),
    Receive(&'a str),
    Remote {
        entry: Entry,
        capture: bool,
        file: Output<'a>,
    },
}
fn count(value: &str) -> Result<usize> {
    value
        .parse()
        .ok()
        .filter(|n| (1..=LIMITS.max_page).contains(n))
        .ok_or_else(|| invalid(HELP))
}
fn handle(value: &str) -> Result<u32> {
    match value.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => value.parse(),
    }
    .ok()
    .filter(|h| !matches!(*h, 0 | u32::MAX))
    .ok_or_else(|| invalid(HELP))
}
fn parse<'a>(args: &[&'a str]) -> Result<Task<'a>> {
    Ok(match args {
        ["list", offset, n] => Task::Page(offset.parse().map_err(|_| invalid(HELP))?, count(n)?),
        [cmd @ ("list-dates" | "list-stars"), input, offset, n] => {
            let filter = if *cmd == "list-dates" {
                let range =
                    gallery::DateRange::from_value(&fujimod_ptp::Value::String((*input).into()))?;
                gallery::TypedFilter::DateRange(range)
            } else {
                if input.is_empty()
                    || input.len() > 6
                    || !input.bytes().all(|b| matches!(b, b'0'..=b'5'))
                {
                    return Err(invalid(HELP));
                }
                gallery::TypedFilter::StarRatings(gallery::StarRatings::new(
                    input.bytes().map(|b| b - b'0'),
                )?)
            };
            Task::Filtered(
                filter,
                offset.parse().map_err(|_| invalid(HELP))?,
                count(n)?,
            )
        }
        ["newest", n] => Task::Newest(count(n)?),
        ["thumbnail", h, file] => Task::Thumbnail(handle(h)?, Output::create(file)?),
        ["resized", h, rate, file] => Task::Resized(
            handle(h)?,
            rate.parse().map_err(|_| invalid(HELP))?,
            Output::create(file)?,
        ),
        ["download", h, name, dir, max] if !name.is_empty() && !dir.is_empty() => {
            let max = max
                .parse::<u32>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| invalid(HELP))?;
            Task::Download(handle(h)?, name, dir, max)
        }
        ["receive", dir] if !dir.is_empty() => Task::Receive(dir),
        [cmd @ ("frame" | "capture"), mode, file] => {
            let capture = *cmd == "capture";
            let entry = match *mode {
                "legacy" => Entry::LegacyDirect,
                "gallery" => Entry::LegacyGallery,
                "xapp" if !capture => Entry::XApp,
                _ => return Err(invalid(HELP)),
            };
            Task::Remote {
                entry,
                capture,
                file: Output::create(file)?,
            }
        }
        _ => return Err(invalid(HELP)),
    })
}
impl Task<'_> {
    fn purpose(&self) -> Purpose {
        match self {
            Self::Receive(_) => Purpose::Receive,
            Self::Remote {
                entry: Entry::LegacyDirect | Entry::XApp,
                ..
            } => Purpose::Remote,
            _ => Purpose::Browse,
        }
    }
}
fn store(dir: &str) -> Result<Disk<'static>> {
    Disk::open(dir).map(|disk| disk.on_published(|item, _| println!("Saved {:?}", item.path)))
}
async fn run(link: &mut Direct, task: Task<'_>) -> Result<()> {
    let camera = link.camera.name.as_str();
    let session = &mut link.session;
    if task.purpose() == Purpose::Browse {
        session
            .open_gallery(ACCESS, LIMITS.max_objects, TIME, pending())
            .await?;
    }
    match task {
        Task::Receive(dir) => {
            let status = gallery::receive_selected(
                session
                    .import()
                    .ok_or_else(|| invalid("missing import connection"))?,
                camera,
                &mut store(dir)?,
                gallery::SelectedLimits {
                    max_offers: 10_000,
                    max_event_polls: 300,
                    poll_interval: Duration::from_millis(100),
                    max_object_bytes: 1 << 30,
                },
                |_| true,
            )
            .await?;
            println!("{} saved, {} skipped", status.saved, status.skipped);
            return Ok(());
        }
        Task::Remote {
            entry,
            capture,
            file,
        } => {
            session
                .start_remote(&mut link.sockets, entry, ACCESS, MAX_IMAGE, TIME, pending())
                .await?;
            let remote = session.remote().ok_or_else(|| invalid("no live view"))?;
            let bytes = if capture {
                remote
                    .shooting
                    .capture_photo(&mut remote.streams.events, MAX_IMAGE, TIME, pending())
                    .await?
            } else {
                remote.streams.frame(TIME, pending()).await?.payload
            };
            return file.save(&bytes);
        }
        _ => {}
    }
    let (command, view) = session.gallery().ok_or_else(|| invalid("no gallery"))?;
    let mut catalog = Catalog::new(command, &mut view.gallery, LIMITS)?;
    let page = match task {
        Task::Page(offset, n) => catalog.load_page(offset, n, || false).await?,
        Task::Filtered(filter, offset, n) => {
            catalog.apply_filter(filter, || false).await?;
            catalog.load_page(offset, n, || false).await?
        }
        Task::Newest(n) => {
            for offset in (0..catalog.gallery().handles.len()).step_by(LIMITS.max_page) {
                catalog.load_page(offset, LIMITS.max_page, || false).await?;
            }
            catalog.cached_page(0, n, CatalogOrder::Newest)?
        }
        Task::Thumbnail(h, _) | Task::Resized(h, _, _) | Task::Download(h, _, _, _) => {
            let index = catalog
                .gallery()
                .handles
                .iter()
                .position(|x| *x == h)
                .ok_or_else(|| invalid("handle absent from current gallery"))?;
            let entry = catalog
                .load_page(index, 1, || false)
                .await?
                .entries
                .pop()
                .ok_or_else(|| invalid("missing metadata"))?;
            match task {
                Task::Thumbnail(_, file) => {
                    return file.save(&catalog.thumbnail(&entry, || false).await?);
                }
                Task::Resized(_, rate, file) => {
                    if catalog.gallery().profile != Profile::XApp {
                        return Err(invalid("resized requires XApp"));
                    }
                    let (command, _) = catalog.into_parts();
                    return file.save(
                        &gallery::download_resized(command, h, rate, MAX_IMAGE, 1 << 20).await?,
                    );
                }
                Task::Download(_, name, dir, max) => {
                    if entry.metadata.filename != name {
                        return Err(invalid("handle no longer matches filename"));
                    }
                    let item = catalog.select(&entry, || false).await?;
                    let (command, gallery) = catalog.into_parts();
                    let result = gallery::download_batch(
                        command,
                        BatchSelection {
                            gallery,
                            items: &[item],
                            camera,
                        },
                        &mut store(dir)?,
                        BatchLimits {
                            max_items: 1,
                            max_object_bytes: max,
                            max_total_bytes: u64::from(max),
                            item_timeout: Duration::from_secs(600),
                            cleanup_timeout: TIME,
                        },
                        |_| true,
                    )
                    .await?;
                    println!("{} saved, {} skipped", result.saved, result.skipped);
                    return Ok(());
                }
                _ => unreachable!(),
            }
        }
        _ => unreachable!(),
    };
    println!("{} objects", page.total);
    for item in page.entries {
        let m = item.metadata;
        println!(
            "{:#x} {:?} {} {:?}",
            m.handle, m.filename, m.size, m.capture_date
        );
    }
    Ok(())
}
fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    if words.is_empty() || words == ["--help"] {
        println!("{HELP}");
        return Ok(());
    }
    let [camera, local, name, rest @ ..] = words.as_slice() else {
        return Err(HELP.into());
    };
    let peer = camera.parse::<Ipv4Addr>()?;
    let local = local.parse::<Ipv4Addr>()?;
    let task = parse(rest)?;
    futures_lite::future::block_on(async {
        let mut link =
            native::open(peer, Some(local), name, task.purpose(), TIME, pending()).await?;
        eprintln!("Connected to {:?}", link.camera.name);
        let result = bounded(Duration::from_secs(1800), pending(), run(&mut link, task)).await;
        if let Err(errors) = link.session.close(TIME).await {
            return Err(format!("Operation {result:?}. Cleanup failed {errors:?}").into());
        }
        result?;
        Ok(())
    })
}

#[test]
fn validates_modes_and_bounds_before_connecting() {
    for args in [
        vec!["capture", "xapp", "file"],
        vec!["newest", "0"],
        vec!["list", "1", "101"],
        vec!["list-dates", "20260229-********", "0", "10"],
        vec!["list-stars", "6", "0", "1"],
        vec!["list-stars", "", "0", "1"],
        vec!["download", "0xffffffff", "a", "dir", "123"],
        vec!["download", "1", "a", "dir", "0"],
        vec!["thumbnail", "0", "file"],
        vec!["receive", ""],
    ] {
        assert!(parse(&args).is_err());
    }
    assert!(matches!(
        parse(&["download", "0x1a", "a", "dir", "100"]),
        Ok(Task::Download(26, "a", "dir", 100))
    ));
    assert_eq!(
        parse(&["receive", "dir"]).unwrap().purpose(),
        Purpose::Receive
    );
}
#[test]
fn never_overwrites_a_preview_even_after_setup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("frame.jpg");
    let file = path.to_str().unwrap();
    let task = parse(&["capture", "gallery", file]).unwrap();
    assert_eq!(task.purpose(), Purpose::Browse);
    let Task::Remote { file: output, .. } = task else {
        unreachable!()
    };
    std::fs::write(&path, b"existing").unwrap();
    assert!(output.save(b"image").is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"existing");
    assert!(parse(&["capture", "legacy", file]).is_err());
}

#[test]
fn parses_filtered_pages_before_connecting() {
    for args in [
        ["list-dates", "20240229-********", "2", "10"],
        ["list-stars", "345", "2", "10"],
    ] {
        assert!(matches!(parse(&args), Ok(Task::Filtered(_, 2, 10))));
    }
}
