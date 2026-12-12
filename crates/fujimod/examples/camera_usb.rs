//! Native USB adapter for the same camera SDK that platform shells consume.
use fujimod::{
    camera::{
        fuji::{
            archive, backup,
            controls::{self, Control},
            focus::Cell,
            media,
            recipe::{MAX_RECIPE_BYTES, Recipe},
            settings,
            tether::{CaptureSink, FocusArea, Frame, Tether, Timing},
        },
        ptp::{self, Session, UsbTransport},
    },
    usb::connection::{self, Connection, DeviceFilter, TransferOptions},
};
use std::{
    io::{IsTerminal, Read, Write},
    num::NonZeroU32,
    path::Path,
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HELP: &str = "camera_usb inspect | controls | list | slot N | export-recipe N FILE | review-recipe N FILE | apply-recipe N FILE RECOVERY --qualification REFERENCE | archive FILE | diff FILE | backup FILE | focus-area [X Y SIZE] | autofocus | preview JPEG | shoot DIRECTORY FILES_PER_EXPOSURE | drain DIRECTORY";

#[derive(Debug)]
enum Task<'a> {
    Inspect,
    Controls,
    List,
    Slot(u8),
    ExportRecipe(u8, &'a Path),
    ReviewRecipe(u8, Recipe),
    ApplyRecipe {
        slot: u8,
        recipe: Recipe,
        recovery: &'a Path,
        qualification: &'a str,
    },
    Archive(&'a Path),
    Diff(&'a Path),
    Backup(&'a Path),
    FocusArea(Option<FocusArea>),
    Autofocus,
    Preview(&'a Path),
    Shoot(&'a Path, usize),
    Drain(&'a Path),
}
fn slot(text: &str) -> Result<u8> {
    Ok(text
        .parse::<u8>()
        .ok()
        .filter(|n| (1..=7).contains(n))
        .ok_or(HELP)?)
}

fn load_recipe(path: &str) -> Result<Recipe> {
    let mut text = String::new();
    std::fs::File::open(path)?
        .take(MAX_RECIPE_BYTES as u64 + 1)
        .read_to_string(&mut text)?;
    let recipe = Recipe::from_json(&text)?;
    if recipe.settings.is_empty() {
        return Err("empty recipe".into());
    }
    Ok(recipe)
}

fn parse(args: &[String]) -> Result<Task<'_>> {
    let v: Vec<_> = args.iter().map(String::as_str).collect();
    Ok(match v.as_slice() {
        ["inspect"] => Task::Inspect,
        ["controls"] => Task::Controls,
        ["list"] => Task::List,
        ["slot", n] => Task::Slot(slot(n)?),
        ["export-recipe", n, file] => Task::ExportRecipe(slot(n)?, Path::new(*file)),
        ["review-recipe", n, file] => Task::ReviewRecipe(slot(n)?, load_recipe(file)?),
        [
            "apply-recipe",
            n,
            file,
            recovery,
            "--qualification",
            reference,
        ] if !reference.trim().is_empty() => {
            let recovery = Path::new(*recovery);
            if recovery.try_exists()? {
                return Err("choose a new recovery archive path".into());
            }
            Task::ApplyRecipe {
                slot: slot(n)?,
                recipe: load_recipe(file)?,
                recovery,
                qualification: reference,
            }
        }
        ["archive", file] => Task::Archive(Path::new(*file)),
        ["diff", file] => Task::Diff(Path::new(*file)),
        ["backup", file] => Task::Backup(Path::new(*file)),
        ["focus-area"] => Task::FocusArea(None),
        ["focus-area", x, y, size] => Task::FocusArea(Some(FocusArea {
            cell: Cell {
                horizontal: x.parse()?,
                vertical: y.parse()?,
            },
            size: size.parse()?,
        })),
        ["autofocus"] => Task::Autofocus,
        ["preview", file] => Task::Preview(Path::new(*file)),
        ["shoot", dir, n] => Task::Shoot(
            Path::new(*dir),
            n.parse::<usize>().ok().filter(|n| *n > 0).ok_or(HELP)?,
        ),
        ["drain", dir] => Task::Drain(Path::new(*dir)),
        _ => return Err(HELP.into()),
    })
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "--help" {
        println!("{HELP}");
        return Ok(());
    }
    let task = parse(&args)?;
    if matches!(task, Task::ApplyRecipe { .. })
        && !(std::io::stdin().is_terminal() && std::io::stdout().is_terminal())
    {
        return Err("applying a recipe requires an interactive terminal for review".into());
    }
    futures_lite::future::block_on(async {
        let devices = connection::discover(DeviceFilter::Fujifilm).await?;
        let [device] = devices.as_slice() else {
            return Err("connect exactly one Fujifilm camera".into());
        };
        let interfaces = connection::interfaces(device).await?;
        let [selection] = interfaces.as_slice() else {
            return Err("expected one USB bulk interface".into());
        };
        let pipe = Connection::open(
            device,
            *selection,
            TransferOptions {
                timeout: Duration::from_secs(30),
                max_reply_bytes: NonZeroU32::new(1 << 20).unwrap(),
            },
        )
        .await?
        .into_bulk()?;
        let mut session = Session::open(UsbTransport::new(pipe)).await?;
        let result = run(&mut session, task).await;
        let close = async {
            session.close().await?.into_inner().close().await?;
            Ok(())
        }
        .await;
        result.and(close)
    })
}
struct PendingFile {
    path: std::path::PathBuf,
    tmp: tempfile::NamedTempFile,
}
impl PendingFile {
    fn create(path: &Path) -> std::io::Result<Self> {
        let tmp = tempfile::NamedTempFile::new_in(parent(path))?;
        Ok(Self {
            path: path.to_owned(),
            tmp,
        })
    }
    fn publish(self) -> std::io::Result<()> {
        self.tmp.as_file().sync_all()?;
        self.tmp.persist_noclobber(&self.path)?;
        #[cfg(unix)]
        std::fs::File::open(parent(&self.path))?.sync_all()?;
        Ok(())
    }
}
fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}
fn publish(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = PendingFile::create(path)?;
    file.tmp.write_all(bytes)?;
    file.publish()
}
fn io_error(e: std::io::Error) -> ptp::Error {
    ptp::Error::Transport(e.to_string())
}
impl CaptureSink for PendingFile {
    fn write(&mut self, bytes: &[u8]) -> ptp::Result<()> {
        self.tmp.write_all(bytes).map_err(io_error)
    }
    fn finish(self) -> ptp::Result<()> {
        let path = self.path.clone();
        self.publish()
            .map_err(|e| ptp::Error::Transport(format!("{}: {e}", path.display())))?;
        println!("{}", path.display());
        Ok(())
    }
}
fn open_capture(dir: &Path, info: &ptp::ObjectInfo) -> ptp::Result<PendingFile> {
    let name = &info.filename;
    if name.is_empty()
        || name.starts_with('.')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(ptp::Error::Protocol("invalid camera filename".into()));
    }
    let path = dir.join(name);
    if path.try_exists().map_err(io_error)? {
        return Err(ptp::Error::Transport(format!(
            "{} already exists",
            path.display()
        )));
    }
    PendingFile::create(&path).map_err(io_error)
}
fn show_review(saved: &settings::SavedSlot, recipe: &Recipe, review: &settings::Review) {
    println!(
        "Recipe {:?} to {:?} {:?}",
        recipe.name, saved.snapshot.target, saved.name
    );
    for issue in &review.issues {
        match issue {
            settings::ReviewIssue::UnsupportedValue {
                setting,
                requested,
                allowed,
            } => {
                println!(
                    "Unsupported {setting:?} {requested:?} ({} allowed values)",
                    allowed.len()
                );
            }
            other => println!("{other:?}"),
        }
    }
    for effect in &review.consequences {
        if effect.was_satisfied != effect.will_be_satisfied {
            println!(
                "{:?} requirement {:?} changes from {:?} to {:?}",
                effect.setting, effect.dependency, effect.was_satisfied, effect.will_be_satisfied
            );
        }
    }
    for change in &review.planned_changes {
        let action = if change.implicit {
            "Preserve"
        } else if change.reapplied {
            "Reapply"
        } else {
            "Set"
        };
        println!(
            "{action} {:?} {:?} -> {:?}",
            change.setting, change.before, change.after
        );
    }
}

async fn run<T: ptp::StreamingTransport>(s: &mut Session<T>, task: Task<'_>) -> Result<()> {
    let info = s.device_info().await?;
    if !info.manufacturer.eq_ignore_ascii_case("FUJIFILM") {
        return Err("unexpected PTP manufacturer".into());
    }
    println!("{} {}", info.model, info.device_version);
    let identity = settings::Identity {
        model: info.model.clone(),
        firmware: info.device_version.clone(),
        serial: info.serial_number.clone(),
    };
    match task {
        Task::Inspect => {
            println!(
                "Operations {:04x?}\nProperties {:04x?}\nEvents {:04x?}",
                info.operations, info.properties, info.events
            );
            for item in controls::inspect(
                s,
                &info,
                &[
                    Control::UsbMode,
                    Control::Battery,
                    Control::FNumber,
                    Control::ExposureTime,
                    Control::Iso,
                    Control::FilmSimulation,
                    Control::FocusMode,
                    Control::Drive,
                ],
            )
            .await?
            {
                println!("{item:?}");
            }
        }
        Task::Controls => {
            use controls::Descriptor;
            controls::visit_descriptors(s, &info, |code, entry| {
                match entry {
                    Descriptor::Known(p) => {
                        println!("{code:#06x} {:?} writable={}", p.data_type, p.writable)
                    }
                    Descriptor::Refused(reason) => println!("{code:#06x} refused {reason:#06x}"),
                    Descriptor::Opaque(bytes) => {
                        println!("{code:#06x} opaque ({} bytes)", bytes.len())
                    }
                }
                true
            })
            .await?;
        }
        Task::List => {
            for id in s.storage_ids().await? {
                println!("Storage {id:#x} {:?}", s.storage_info(id).await?);
                for obj in media::browse(s, id, 0, &media::Filter::default(), 100_000).await? {
                    println!(
                        "{:#x} {:?} {}",
                        obj.handle, obj.info.filename, obj.info.size
                    );
                }
            }
        }
        Task::Slot(slot) => {
            let caps = settings::Capabilities::documented(identity)?;
            let saved = settings::read_slot(s, &caps, slot).await?;
            let mut recipe = saved.snapshot.recipe(&caps);
            recipe.name = saved.name;
            println!("{}", serde_json::to_string_pretty(&recipe)?);
        }
        Task::ExportRecipe(n, file) => {
            let caps = settings::Capabilities::documented(identity)?;
            let saved = settings::read_slot(s, &caps, n).await?;
            publish(file, saved.portable_recipe(&caps)?.to_json()?.as_bytes())?;
        }
        Task::ReviewRecipe(n, recipe) => {
            let caps = settings::Capabilities::documented(identity)?;
            let saved = settings::read_slot(s, &caps, n).await?;
            show_review(
                &saved,
                &recipe,
                &settings::review(&caps, &saved.snapshot, &recipe),
            );
        }
        Task::ApplyRecipe {
            slot,
            recipe,
            recovery,
            qualification,
        } => {
            let mut caps = settings::Capabilities::documented(identity)?;
            caps.qualification = qualification.to_owned();
            let archive = archive::capture(s, &caps).await?;
            let patch = archive.prepare_recipe(&caps, slot, &recipe)?;
            show_review(patch.destination(), patch.requested(), patch.review());
            if !patch.review().is_compatible() {
                return Err("resolve compatibility issues before applying this recipe".into());
            }
            if patch.review().planned_changes.is_empty() {
                println!("No changes");
                return Ok(());
            }
            publish(recovery, archive.to_json()?.as_bytes())?;
            println!("Recovery archive {recovery:?}");
            println!("Qualification {qualification:?}");
            let confirmation = format!("APPLY C{slot}");
            print!("Type {confirmation} to write the listed settings > ");
            std::io::stdout().flush()?;
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if answer.trim_end_matches(['\r', '\n']) != confirmation {
                return Err("recipe canceled".into());
            }
            patch
                .apply(s, settings::WritePermit::approve(caps.identity.clone()))
                .await?;
            println!("C{slot} settings verified");
        }
        Task::Archive(file) => {
            let caps = settings::Capabilities::documented(identity)?;
            let saved = archive::capture(s, &caps).await?;
            publish(file, saved.to_json()?.as_bytes())?;
        }
        Task::Diff(file) => {
            let caps = settings::Capabilities::documented(identity)?;
            let desired = archive::Archive::from_json(&std::fs::read_to_string(file)?, &caps)?;
            let current = archive::capture(s, &caps).await?;
            for change in desired.diff(&current, &caps)? {
                println!("{change:?}");
            }
        }
        Task::Backup(file) => {
            let caps = backup::BackupCapability {
                identity,
                maximum_bytes: 4 * 1024 * 1024,
                qualification: String::new(),
            };
            publish(file, backup::download(s, &caps).await?.file().bytes())?;
        }
        exposure => {
            if let Task::Drain(dir) | Task::Shoot(dir, _) = exposure {
                std::fs::create_dir_all(dir)?;
            }
            let timing = Timing::default();
            let mut tether = Tether::usb(s, timing).await?;
            let result: Result<()> = async {
                match exposure {
                    Task::FocusArea(None) => println!("{:?}", tether.focus_area().await?),
                    Task::FocusArea(Some(area)) => tether.set_focus_area(area).await?,
                    Task::Autofocus => println!("{:?}", tether.autofocus().await?),
                    Task::Preview(file) => {
                        tether.start_live_view().await?;
                        for _ in 0..timing.attempts {
                            if let Some(jpeg) = tether.preview().await? {
                                publish(file, &jpeg)?;
                                return Ok(());
                            }
                            futures_timer::Delay::new(timing.poll).await;
                        }
                        return Err("timed out waiting for live view".into());
                    }
                    Task::Drain(dir) => {
                        for handle in tether.pending().await? {
                            tether
                                .save_streamed(handle, |i| open_capture(dir, i))
                                .await?;
                        }
                    }
                    Task::Shoot(dir, n) => {
                        tether
                            .sequence_streamed(
                                &[Frame::default()],
                                n,
                                || false,
                                |_, i| open_capture(dir, i),
                            )
                            .await?;
                    }
                    _ => unreachable!(),
                }
                Ok(())
            }
            .await;
            if let Err(cleanup) = tether.release().await {
                if let Err(error) = result {
                    return Err(format!("{error}. Release failed: {cleanup}").into());
                }
                return Err(cleanup.into());
            }
            result?;
        }
    }
    Ok(())
}

#[test]
fn invalid_requests_do_not_connect() {
    for args in [
        vec!["slot", "0"],
        vec!["slot", "8"],
        vec!["shoot", "dir", "0"],
        vec!["drain"],
        vec!["focus-area", "1", "2"],
        vec!["focus-area", "-1", "2", "-1"],
        vec!["autofocus", "shoot"],
    ] {
        assert!(parse(&args.into_iter().map(String::from).collect::<Vec<_>>()).is_err());
    }
}
#[test]
fn publication_refuses_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.raf");
    publish(&path, b"first").unwrap();
    assert!(publish(&path, b"second").is_err());
    assert_eq!(std::fs::read(path).unwrap(), b"first");
}
#[test]
fn partial_captures_stay_private_and_publication_never_clobbers() {
    let dir = tempfile::tempdir().unwrap();
    let info = ptp::ObjectInfo {
        filename: "IMG.RAF".into(),
        ..Default::default()
    };
    let dest = dir.path().join("IMG.RAF");
    {
        let mut partial = open_capture(dir.path(), &info).unwrap();
        partial.write(b"partial").unwrap();
        assert!(!dest.exists());
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    let mut first = open_capture(dir.path(), &info).unwrap();
    let mut rival = open_capture(dir.path(), &info).unwrap();
    first.write(b"one").unwrap();
    first.write(b"two").unwrap();
    rival.write(b"other").unwrap();
    first.finish().unwrap();
    assert!(rival.finish().is_err());
    assert_eq!(std::fs::read(&dest).unwrap(), b"onetwo");
    assert!(open_capture(dir.path(), &info).is_err());
    for name in ["..", "/.", "a/b", "a\\b", ""] {
        let unsafe_info = ptp::ObjectInfo {
            filename: name.into(),
            ..Default::default()
        };
        assert!(open_capture(dir.path(), &unsafe_info).is_err());
    }
}

#[test]
fn signed_focus_area_is_distinct_from_an_autofocus_request() {
    let request = ["focus-area", "-2", "1", "3"].map(String::from);
    assert!(matches!(
        parse(&request),
        Ok(Task::FocusArea(Some(FocusArea {
            cell: Cell {
                horizontal: -2,
                vertical: 1
            },
            size: 3
        })))
    ));
    assert!(matches!(parse(&["autofocus".into()]), Ok(Task::Autofocus)));
}

#[test]
fn recipe_file_and_scope_are_checked_before_usb_access() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("look.json");
    let dest = dir.path().join("recovery.json");
    let file = src.to_str().unwrap();
    let recovery = dest.to_str().unwrap();
    let args = [
        "apply-recipe",
        "3",
        file,
        recovery,
        "--qualification",
        "reference",
    ]
    .map(String::from);
    for bad in [
        "{}",
        r#"{"name":"","settings":{}}"#,
        r#"{"name":"","settings":{"Sharpness":{"Integer":1},"Sharpness":{"Integer":2}}}"#,
    ] {
        std::fs::write(&src, bad).unwrap();
        assert!(parse(&args).is_err());
    }
    std::fs::write(
        &src,
        r#"{"name":"Test","settings":{"Sharpness":{"Integer":-1}}}"#,
    )
    .unwrap();
    assert!(matches!(
        parse(&args).unwrap(),
        Task::ApplyRecipe { slot: 3, .. }
    ));
    assert!(matches!(
        parse(&["review-recipe", "7", file].map(String::from)).unwrap(),
        Task::ReviewRecipe(7, _)
    ));
    assert!(parse(&args[..4]).is_err());
    let mut changed = args.clone();
    changed[1] = "0".into();
    assert!(parse(&changed).is_err());
    changed = args.clone();
    changed[5] = "  ".into();
    assert!(parse(&changed).is_err());
    std::fs::write(dest, b"existing").unwrap();
    assert!(parse(&args).is_err());
}
