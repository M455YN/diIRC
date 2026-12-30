//! Changing to the native client and back, see `src/lib/handover.ts` and `native/src/handover.rs`.

use crate::{IrcState, LogState};
use semver::Version;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use tokio::io::AsyncWriteExt;

const TO_NATIVE: &str = "to-native.json";
const TO_TAURI: &str = "to-tauri.json";
/// Every client writes down where its program is, so the other one can start it. The native one adds its version below.
const PROGRAM: &str = "program.txt";
/// Exists while the user has chosen the native client. The native one deletes it on the way back.
const USE_NATIVE: &str = "use-native";

/// Set while this client closes, so it does not connect again and take the nick from the native one.
pub static LEAVING: AtomicBool = AtomicBool::new(false);

fn data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_data_dir().map_err(|error| error.to_string())
}

pub fn remember_program(app: &AppHandle) {
    // Programs under development and test instances are not for the other client.
    if cfg!(any(debug_assertions, mobile)) || std::env::var_os(crate::TEST_INSTANCE_ENV).is_some() {
        return;
    }
    // Inside an AppImage the program itself is in a temporary place.
    let program = std::env::var_os("APPIMAGE").map(PathBuf::from).or_else(|| std::env::current_exe().ok());
    if let (Some(program), Ok(dir)) = (program, data_dir(app)) {
        let _ = std::fs::create_dir_all(&dir);
        if let Err(error) = std::fs::write(dir.join(PROGRAM), program.to_string_lossy().as_bytes()) {
            log::warn!("The native client will not find this one: {error}");
        }
    }
}

const NATIVE: &str = if cfg!(windows) { "luna-native.exe" } else { "luna-native" };

/// Finds the native client. The installers bring one along (`tauri.native.conf.json`).
#[cfg(desktop)]
fn native_program(dir: &Path, version: &Version) -> Result<PathBuf, String> {
    // The variable moves the data of the native client, for tests.
    let moved = std::env::var_os("LUNA_NATIVE_DATA").map(PathBuf::from);
    let data = moved.clone().or_else(|| dir.parent().map(PathBuf::from)).ok_or("not_found")?;
    let known = std::fs::read_to_string(data.join("luna-native").join(PROGRAM)).unwrap_or_default();
    let ours = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join(NATIVE))).filter(|path| path.is_file());
    let home = moved.or_else(dirs::data_local_dir).ok_or("not_found")?.join("luna-native");
    choose(&known, ours.as_deref(), version, &home)
}

/// `known` is what the native client wrote down, `ours` the one that came with this client in the same `version`.
/// Ours is never started where it is: there it could not update itself, would be in the way of the next installer,
/// and in an AppImage it would be gone together with this client.
#[cfg(desktop)]
fn choose(known: &str, ours: Option<&Path>, version: &Version, home: &Path) -> Result<PathBuf, String> {
    let mut lines = known.lines().map(str::trim);
    let known = lines.next().map(PathBuf::from).filter(|path| path.is_absolute() && path.is_file());
    let is_older = lines.next().and_then(|line| Version::parse(line).ok()).is_none_or(|known| known < *version);
    match (known, ours) {
        (Some(known), None) => Ok(known),
        (Some(known), Some(_)) if !is_older => Ok(known),
        // An older one that still runs cannot be replaced; starting it only shows its window.
        (Some(known), Some(ours)) => Ok(unpack(ours, home).unwrap_or(known)),
        (None, Some(ours)) => unpack(ours, home).map_err(|error| format!("{}: {error}", home.display())),
        (None, None) => Err("not_found".into()),
    }
}

#[cfg(desktop)]
fn unpack(program: &Path, home: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(home)?;
    let (new, place) = (home.join(format!("{NATIVE}.new")), home.join(NATIVE));
    std::fs::copy(program, &new)?;
    std::fs::rename(&new, &place)?;
    Ok(place)
}

#[cfg(desktop)]
fn command(program: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    // Leftovers of an AppImage, whose files are gone when this client has ended.
    for name in ["APPIMAGE", "APPDIR", "ARGV0", "LD_LIBRARY_PATH"] {
        command.env_remove(name);
    }
    if let Some(folder) = program.parent() {
        command.current_dir(folder);
    }
    command
}

/// Starts the native client instead of this one when the user has changed to it, so old shortcuts open the right one.
/// Returns false when this client is to start.
#[cfg(desktop)]
pub fn start_native(identifier: &str, version: &Version) -> bool {
    if cfg!(debug_assertions) || std::env::var_os(crate::TEST_INSTANCE_ENV).is_some() {
        return false;
    }
    let Some(dir) = dirs::data_dir().map(|dir| dir.join(identifier)) else { return false };
    if !dir.join(USE_NATIVE).exists() {
        return false;
    }
    native_program(&dir, version).is_ok_and(|program| stays(command(&program)).is_ok())
}

/// Whether the program starts and does not fail right away. Otherwise a broken native client would lock the user out of both.
#[cfg(desktop)]
fn stays(mut program: std::process::Command) -> std::io::Result<()> {
    let mut child = program.spawn()?;
    for _ in 0..20 {
        match child.try_wait() {
            // It ends without an error when its window was already open.
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(std::io::Error::other(status.to_string())),
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => return Ok(()),
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn handover_read(app: AppHandle) -> Result<Option<String>, String> {
    match tokio::fs::read_to_string(data_dir(&app)?.join(TO_TAURI)).await {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
pub async fn handover_done(app: AppHandle) -> Result<(), String> {
    tokio::fs::remove_file(data_dir(&app)?.join(TO_TAURI)).await.map_err(|error| error.to_string())
}

/// Both clients had this server under different ids. The native one, which has just closed, joins the histories
/// and takes over our id.
#[cfg(desktop)]
#[tauri::command]
pub async fn handover_same_server(app: AppHandle, old: String, new: String) -> Result<(), String> {
    let program = native_program(&data_dir(&app)?, &app.package_info().version)?;
    let mut command = command(&program);
    command.args(["--same-server", &old, &new]);
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    // It takes a moment; one that does not know the argument would never end.
    for _ in 0..300 {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("the native client failed: {status}")),
            Ok(None) => tokio::time::sleep(Duration::from_millis(100)).await,
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("the native client does not answer".into())
}

#[cfg(mobile)]
#[tauri::command]
pub async fn handover_same_server(_old: String, _new: String) -> Result<(), String> {
    Err("not_found".into())
}

/// Writes the whole file or nothing. It holds passwords, so only the user may read it.
async fn write_private(path: &Path, content: &str) -> std::io::Result<()> {
    let temporary = path.with_extension("tmp");
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(&temporary).await?;
    file.write_all(content.as_bytes()).await?;
    file.sync_all().await?;
    drop(file);
    tokio::fs::rename(temporary, path).await
}

/// Leaves everything for the native client, disconnects, starts it and closes this one.
#[cfg(desktop)]
#[tauri::command]
pub async fn switch_to_native(app: AppHandle, irc: State<'_, IrcState>, logs: State<'_, LogState>, content: String) -> Result<(), String> {
    let dir = data_dir(&app)?;
    let program = native_program(&dir, &app.package_info().version)?;
    tokio::fs::create_dir_all(&dir).await.map_err(|error| error.to_string())?;
    let file = dir.join(TO_NATIVE);
    write_private(&file, &content).await.map_err(|error| error.to_string())?;

    LEAVING.store(true, Ordering::Relaxed);
    let servers: Vec<String> = irc.senders.lock().await.keys().cloned().collect();
    for server in servers {
        let _ = crate::disconnect_irc(app.clone(), irc.clone(), logs.clone(), server).await;
    }
    // The servers need a moment to free the nick.
    tokio::time::sleep(Duration::from_millis(500)).await;

    let start = command(&program);
    let started = tauri::async_runtime::spawn_blocking(move || stays(start)).await.map_err(std::io::Error::other).and_then(|result| result);
    if let Err(error) = started {
        LEAVING.store(false, Ordering::Relaxed);
        let _ = tokio::fs::remove_file(&file).await;
        return Err(format!("{}: {error}", program.display()));
    }
    if let Err(error) = tokio::fs::write(dir.join(USE_NATIVE), "").await {
        log::warn!("Shortcuts will still open this client: {error}");
    }
    app.exit(0);
    Ok(())
}

/// There is no native client for phones.
#[cfg(mobile)]
#[tauri::command]
pub async fn switch_to_native(_content: String) -> Result<(), String> {
    Err("not_found".into())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn the_newest_native_client_is_chosen() {
        let root = std::env::temp_dir().join(format!("luna-choose-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let (own, ours, home) = (root.join("own.exe"), root.join("ours.exe"), root.join("home"));
        std::fs::write(&own, "own").unwrap();
        std::fs::write(&ours, "ours").unwrap();
        let version = Version::parse("0.3.5-10").unwrap();
        let known = |version: &str| format!("{}\n{version}\n", own.display());
        let place = home.join(NATIVE);

        assert_eq!(choose("", None, &version, &home), Err("not_found".into()));
        assert_eq!(choose(&known("0.3.5-9"), None, &version, &home), Ok(own.clone()));
        // It has updated itself, or it is the same.
        assert_eq!(choose(&known("0.3.5-10"), Some(&ours), &version, &home), Ok(own.clone()));
        assert!(!home.exists());
        // 9 is older than 10, and one without a version is older than all.
        for known in [known("0.3.5-9"), known(""), String::new(), "Z:/gone.exe\n9.0.0".into()] {
            assert_eq!(choose(&known, Some(&ours), &version, &home), Ok(place.clone()));
            assert_eq!(std::fs::read_to_string(&place).unwrap(), "ours");
            std::fs::write(&place, "changed").unwrap();
        }
        // The place is taken: an older one is better than none.
        std::fs::remove_file(&place).unwrap();
        std::fs::create_dir_all(place.join("x")).unwrap();
        assert_eq!(choose(&known("0.3.5-9"), Some(&ours), &version, &home), Ok(own.clone()));
        assert!(choose("", Some(&ours), &version, &home).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_broken_native_client_does_not_lock_the_user_out() {
        let run = |line: &str| {
            let mut program = std::process::Command::new("cmd");
            program.args(["/c", line]);
            stays(program)
        };
        assert!(run("exit 101").is_err());
        assert!(run("exit 0").is_ok());
        assert!(run("ping -n 4 127.0.0.1 >nul").is_ok());
        assert!(stays(std::process::Command::new("Z:/no/such/program.exe")).is_err());
    }
}
