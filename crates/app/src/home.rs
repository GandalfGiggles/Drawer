//! Where Drawer keeps the settings, the brushes of the user and unsaved work. On Windows that is
//! a folder beside the program, so everything moves along when both are copied.

use std::fs;
use std::io::{Error, Result};
use std::path::{Path, PathBuf};
use std::time::Duration;

const BESIDE: &str = "Drawer data";
/// The folder for unsaved work. The settings and the brushes are beside it.
const RECOVERY: &str = "recovery";

pub fn recovery_folder() -> Option<PathBuf> {
    let usual = usual_folder();
    let beside = if cfg!(windows) {
        let program = std::env::current_exe().ok();
        program.and_then(|program| Some(program.parent()?.join(BESIDE)))
    } else {
        None
    };
    let folder = beside.filter(|beside| is_ready(beside, usual.as_deref())).or(usual)?;
    Some(folder.join(RECOVERY))
}

/// Where each system wants such files. Drawer uses it where nothing can be written beside the
/// program. Until stage 6 everything was here.
fn usual_folder() -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|home| home.join("Library/Application Support"))
    } else {
        home().map(|home| home.join(".local/share"))
    };
    Some(base?.join("Drawer"))
}

/// Makes the folder if there is none, with a copy of everything from the old one. Returns whether
/// it can be used. The old one stays as it is.
fn is_ready(folder: &Path, old: Option<&Path>) -> bool {
    if !folder.is_dir() {
        // Under another name until it is complete. Otherwise a half one would count later.
        let making = folder.with_file_name(format!("{BESIDE} {}", std::process::id()));
        if fs::create_dir(&making).is_err() {
            return false;
        }
        let made = old.map_or(Ok(()), |old| bring_over(old, &making));
        // Virus scanners like to look into new files, and nothing can be renamed meanwhile.
        let done = made.is_ok()
            && (0..20).any(|_| {
                let renamed = fs::rename(&making, folder).is_ok();
                if !(renamed || folder.is_dir()) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                renamed || folder.is_dir()
            });
        // Still there if something went wrong, or if another Drawer was quicker.
        let _ = fs::remove_dir_all(&making);
        if !done {
            return false;
        }
    }
    let probe = folder.join(format!("{}.probe", std::process::id()));
    let writes = fs::write(&probe, "").is_ok();
    let _ = fs::remove_file(probe);
    writes
}

fn bring_over(old: &Path, new: &Path) -> Result<()> {
    let settings = old.join(crate::remember::FILE);
    if settings.is_file() {
        fs::copy(&settings, new.join(crate::remember::FILE))?;
    }
    copy_files(&old.join(crate::shelf::FOLDER), &new.join(crate::shelf::FOLDER), |_| true)?;
    // Work that a crash left behind, but not that of a Drawer that is running.
    let recovery = old.join(RECOVERY);
    copy_files(&recovery, &new.join(RECOVERY), |file| {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let name = name.split('.').next().unwrap_or_default();
        let lock = fs::File::open(recovery.join(format!("{name}.lock")));
        lock.is_ok_and(|lock| lock.try_lock().is_ok())
    })
}

fn copy_files(from: &Path, to: &Path, wanted: impl Fn(&Path) -> bool) -> Result<()> {
    if !from.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(to)?;
    for file in fs::read_dir(from)? {
        let file = file?.path();
        if file.is_file() && wanted(&file) {
            let name = file.file_name().ok_or_else(|| Error::other("a file without a name"))?;
            fs::copy(&file, to.join(name))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recovery::Recovery;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("drawer-home-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn names(folder: &Path) -> Vec<String> {
        let files = fs::read_dir(folder).unwrap();
        let mut names: Vec<_> =
            files.map(|file| file.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn everything_moves_in_once() {
        let place = Folder::new("moving");
        let (old, new) = (place.0.join("old"), place.0.join(BESIDE));
        fs::create_dir_all(old.join("brushes")).unwrap();
        fs::create_dir_all(old.join("recovery")).unwrap();
        fs::write(old.join("settings.txt"), "mine").unwrap();
        fs::write(old.join("brushes/1.brush"), "leaf").unwrap();
        // One Drawer crashed, and another one is running.
        fs::write(old.join("recovery/7-1.lock"), "cat").unwrap();
        fs::write(old.join("recovery/7-1.drawer"), "work").unwrap();
        let (running, _) = Recovery::start(&place.0.join("old/recovery")).unwrap();

        assert!(is_ready(&new, Some(&old)));
        assert_eq!(names(&place.0), [BESIDE, "old"]);
        assert_eq!(names(&new), ["brushes", "recovery", "settings.txt"]);
        assert_eq!(names(&new.join("recovery")), ["7-1.drawer", "7-1.lock"]);
        assert_eq!(fs::read_to_string(new.join("brushes/1.brush")).unwrap(), "leaf");
        assert_eq!(names(&old.join("brushes")), ["1.brush"]);
        running.finish();

        // From now on the old one has nothing to say any more.
        fs::write(new.join("settings.txt"), "newer").unwrap();
        assert!(is_ready(&new, Some(&old)));
        assert_eq!(fs::read_to_string(new.join("settings.txt")).unwrap(), "newer");
    }

    #[test]
    fn a_new_computer_begins_with_nothing() {
        let place = Folder::new("new");
        let new = place.0.join(BESIDE);
        assert!(is_ready(&new, Some(&place.0.join("never"))));
        assert!(names(&new).is_empty());
        // Nothing can be made here, so the usual place is used.
        assert!(!is_ready(&place.0.join("missing").join(BESIDE), None));
        fs::write(place.0.join("file"), "").unwrap();
        assert!(!is_ready(&place.0.join("file").join(BESIDE), None));
    }
}
