//! In-app updates via Sparkle 2 (loaded at runtime from `Contents/Frameworks`).
//!
//! The framework is loaded with `NSBundle` instead of linked, so `cargo run`, `--snap` renders and
//! non-bundle builds keep working with the updater simply disabled.

use std::path::{Path, PathBuf};

/// Why the updater did not start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisableReason {
    Headless,
    EnvOptOut,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    NotInAppBundle,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    FrameworkMissing,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    LoadFailed,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    NotMainThread,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    UnsupportedPlatform,
}

/// Env var that turns the updater off (`1` or `true`).
pub const DISABLE_ENV: &str = "DARKRUNE_DISABLE_UPDATER";

/// Policy gate before touching AppKit: headless renders and an explicit opt-out never start Sparkle.
pub fn start_decision(headless: bool, env_opt_out: Option<&str>) -> Result<(), DisableReason> {
    if headless {
        return Err(DisableReason::Headless);
    }
    if matches!(env_opt_out, Some("1" | "true")) {
        return Err(DisableReason::EnvOptOut);
    }
    Ok(())
}

/// `<X>.app/Contents/Frameworks/Sparkle.framework` when `exe` is `<X>.app/Contents/MacOS/<bin>`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn sparkle_framework_path(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    let is_bundle = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && app.extension()? == "app";
    is_bundle.then(|| contents.join("Frameworks").join("Sparkle.framework"))
}

/// Starts Sparkle once (main thread only). Idempotent; later calls return the first result.
pub fn start(headless: bool) -> Result<(), DisableReason> {
    let env = std::env::var(DISABLE_ENV).ok();
    start_decision(headless, env.as_deref())?;
    let result = platform::start();
    eprintln!("darkrune: updater {result:?}");
    result
}

/// Shows Sparkle's "Check for Updates" flow; no-op when the updater is not running.
pub fn check_for_updates() {
    platform::check_for_updates();
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{DisableReason, sparkle_framework_path};
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{MainThreadMarker, msg_send};
    use objc2_foundation::{NSBundle, NSString};
    use std::cell::OnceCell;

    thread_local! {
        static CONTROLLER: OnceCell<Result<Retained<AnyObject>, DisableReason>> =
            const { OnceCell::new() };
    }

    pub fn start() -> Result<(), DisableReason> {
        if MainThreadMarker::new().is_none() {
            return Err(DisableReason::NotMainThread);
        }
        CONTROLLER.with(|cell| {
            cell.get_or_init(create)
                .as_ref()
                .map(|_| ())
                .map_err(|e| *e)
        })
    }

    fn create() -> Result<Retained<AnyObject>, DisableReason> {
        let exe = std::env::current_exe().map_err(|_| DisableReason::NotInAppBundle)?;
        let fw = sparkle_framework_path(&exe).ok_or(DisableReason::NotInAppBundle)?;
        if !fw.exists() {
            return Err(DisableReason::FrameworkMissing);
        }
        let path = NSString::from_str(&fw.to_string_lossy());
        let bundle = NSBundle::bundleWithPath(&path).ok_or(DisableReason::LoadFailed)?;
        // SAFETY: loading a framework runs its initialisers; Sparkle.framework is ours,
        // signed with the app's Team ID and embedded by scripts/package_macos.sh.
        if !unsafe { bundle.load() } {
            return Err(DisableReason::LoadFailed);
        }
        let cls =
            AnyClass::get(c"SPUStandardUpdaterController").ok_or(DisableReason::LoadFailed)?;
        // SAFETY: `SPUStandardUpdaterController` is Sparkle 2's public controller class;
        // `initWithStartingUpdater:updaterDelegate:userDriverDelegate:` takes (BOOL, id, id)
        // and returns an initialised instance (or nil). Called on the main thread.
        let controller: Option<Retained<AnyObject>> = unsafe {
            let obj: Allocated<AnyObject> = msg_send![cls, alloc];
            msg_send![
                obj,
                initWithStartingUpdater: Bool::YES,
                updaterDelegate: None::<&AnyObject>,
                userDriverDelegate: None::<&AnyObject>
            ]
        };
        controller.ok_or(DisableReason::LoadFailed)
    }

    pub fn check_for_updates() {
        CONTROLLER.with(|cell| {
            if let Some(Ok(controller)) = cell.get() {
                // SAFETY: `checkForUpdates:` is the controller's IBAction taking an `id` sender.
                let _: () =
                    unsafe { msg_send![&**controller, checkForUpdates: None::<&AnyObject>] };
            }
        });
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::DisableReason;

    pub fn start() -> Result<(), DisableReason> {
        Err(DisableReason::UnsupportedPlatform)
    }

    pub fn check_for_updates() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparkle_framework_path_inside_bundle() {
        let exe = Path::new("/Applications/Darkrune.app/Contents/MacOS/darkrune");
        assert_eq!(
            sparkle_framework_path(exe),
            Some(PathBuf::from(
                "/Applications/Darkrune.app/Contents/Frameworks/Sparkle.framework"
            ))
        );
    }

    #[test]
    fn sparkle_framework_path_none_outside_bundle() {
        assert_eq!(
            sparkle_framework_path(Path::new("/repo/target/release/darkrune")),
            None
        );
        assert_eq!(
            sparkle_framework_path(Path::new("/x/Contents/MacOS/darkrune")),
            None
        );
    }

    #[test]
    fn start_decision_headless_is_disabled() {
        assert_eq!(start_decision(true, None), Err(DisableReason::Headless));
    }

    #[test]
    fn start_decision_env_opt_out() {
        assert_eq!(
            start_decision(false, Some("1")),
            Err(DisableReason::EnvOptOut)
        );
        assert_eq!(
            start_decision(false, Some("true")),
            Err(DisableReason::EnvOptOut)
        );
        assert_eq!(start_decision(false, Some("0")), Ok(()));
        assert_eq!(start_decision(false, None), Ok(()));
    }
}
