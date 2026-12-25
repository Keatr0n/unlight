//! Moving files to the desktop trash, following the freedesktop.org trash specification for
//! the home trash. Nothing here deletes a file for good: a file that can't be moved there,
//! for instance because it's on another drive, is left where it is.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

/// `$XDG_DATA_HOME/Trash`, or `~/.local/share/Trash`.
pub fn home_trash() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/share")))?;
    Some(base.join("Trash"))
}

fn encode_path(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut text = String::new();
    for byte in path.as_os_str().as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => text.push(*byte as char),
            other => text.push_str(&format!("%{other:02X}")),
        }
    }
    text
}

fn make_private_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(path)
}

/// Claims a free name in `info` by creating its `.trashinfo`, and returns the name. Creating
/// the file exclusively is what keeps two trashers from picking the same one. `recorded` is
/// the path as the trash should remember it.
fn claim_name(info: &Path, files: &Path, recorded: &Path, date: &str) -> io::Result<(String, PathBuf)> {
    let base = recorded.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let contents = format!("[Trash Info]\nPath={}\nDeletionDate={date}\n", encode_path(recorded));
    for attempt in 0.. {
        let name = if attempt == 0 { base.clone() } else { format!("{base}.{attempt}") };
        if fs::symlink_metadata(files.join(&name)).is_ok() {
            continue;
        }
        let record = info.join(format!("{name}.trashinfo"));
        match OpenOptions::new().write(true).create_new(true).open(&record) {
            Ok(mut file) => {
                file.write_all(contents.as_bytes())?;
                return Ok((name, record));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    unreachable!("the attempt counter doesn't end")
}

/// The file's own entry, with only its folder resolved. Resolving the entry itself would
/// turn a symlink into whatever it points at, and that is what would get moved.
fn resolve_entry(file: &Path) -> io::Result<PathBuf> {
    let name = file.file_name().ok_or_else(|| io::Error::other("not a file path"))?;
    let parent = file.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let entry = fs::canonicalize(parent)?.join(name);
    fs::symlink_metadata(&entry)?;
    Ok(entry)
}

/// Moves `entry` into the trash at `trash`. `topdir` is set for a per-drive trash, whose
/// records hold paths relative to the drive's root.
fn move_into(trash: &Path, entry: &Path, date: &str, topdir: Option<&Path>) -> io::Result<()> {
    let (files, info) = (trash.join("files"), trash.join("info"));
    make_private_dir(&files)?;
    make_private_dir(&info)?;
    let recorded = topdir.and_then(|top| entry.strip_prefix(top).ok()).unwrap_or(entry);
    let (name, record) = claim_name(&info, &files, recorded, date)?;
    if let Err(error) = fs::rename(entry, files.join(&name)) {
        let _ = fs::remove_file(&record);
        return Err(if error.raw_os_error() == Some(18) {
            io::Error::other("it's on a different drive from that trash")
        } else {
            error
        });
    }
    Ok(())
}

/// Moves `file` into the home trash at `trash`, which has to be on its drive.
pub fn move_to_trash(trash: &Path, file: &Path, date: &str) -> io::Result<()> {
    move_into(trash, &resolve_entry(file)?, date, None)
}

fn device_of(path: &Path) -> io::Result<u64> {
    Ok(fs::metadata(path)?.dev())
}

fn nearest_existing(path: &Path) -> &Path {
    path.ancestors().find(|each| each.exists()).unwrap_or(Path::new("/"))
}

/// The root of the drive `folder` is on: the highest ancestor still on the same device.
fn mount_top(folder: &Path, device: u64) -> PathBuf {
    let mut top = folder;
    for ancestor in folder.ancestors().skip(1) {
        match device_of(ancestor) {
            Ok(found) if found == device => top = ancestor,
            _ => break,
        }
    }
    top.to_owned()
}

fn current_uid() -> io::Result<u32> {
    Ok(fs::metadata("/proc/self")?.uid())
}

/// The trash for a drive other than the home one, as the specification lays out: the shared
/// `.Trash/<uid>` if `.Trash` is a real directory with the sticky bit, else `.Trash-<uid>`.
pub fn per_mount_trash(topdir: &Path, uid: u32) -> io::Result<PathBuf> {
    let shared = topdir.join(".Trash");
    if let Ok(found) = fs::symlink_metadata(&shared)
        && found.is_dir()
        && !found.file_type().is_symlink()
        && found.mode() & 0o1000 != 0
    {
        let own = shared.join(uid.to_string());
        if make_private_dir(&own).is_ok() {
            return Ok(own);
        }
    }
    let own = topdir.join(format!(".Trash-{uid}"));
    make_private_dir(&own)?;
    Ok(own)
}

/// Trashes a file wherever it is: in the home trash if it's on the home drive, otherwise in
/// that drive's own trash. If neither can be made, the file stays where it is. Nothing is
/// ever copied and deleted.
pub fn trash_file(home: &Path, file: &Path, date: &str) -> io::Result<()> {
    let entry = resolve_entry(file)?;
    let folder = entry.parent().unwrap_or(&entry);
    let device = device_of(folder)?;
    if device_of(nearest_existing(home)).is_ok_and(|home_device| home_device == device) {
        return move_into(home, &entry, date, None);
    }
    let top = mount_top(folder, device);
    let trash = per_mount_trash(&top, current_uid()?).map_err(|error| {
        io::Error::other(format!("it's on another drive and that drive's trash can't be made ({error})"))
    })?;
    move_into(&trash, &entry, date, Some(&top))
}

/// The local time in the format `.trashinfo` files use.
pub fn deletion_date() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_trashed_file_leaves_its_place_and_is_recorded_for_restoring() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shoot/IMG 1.dng");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, b"raw").unwrap();
        let trash = dir.path().join("Trash");
        move_to_trash(&trash, &file, "2024-05-01T12:00:00").unwrap();
        assert!(!file.exists());
        assert_eq!(fs::read(trash.join("files/IMG 1.dng")).unwrap(), b"raw");
        let info = fs::read_to_string(trash.join("info/IMG 1.dng.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath="));
        assert!(info.contains("/shoot/IMG%201.dng\n"), "{info}");
        assert!(info.ends_with("DeletionDate=2024-05-01T12:00:00\n"));
    }

    #[test]
    fn two_files_with_one_name_both_survive() {
        let dir = tempfile::tempdir().unwrap();
        let trash = dir.path().join("Trash");
        for folder in ["a", "b"] {
            let file = dir.path().join(folder).join("same.dng");
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, folder).unwrap();
            move_to_trash(&trash, &file, "2024-05-01T12:00:00").unwrap();
        }
        let mut kept: Vec<_> = fs::read_dir(trash.join("files"))
            .unwrap()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect();
        kept.sort();
        assert_eq!(kept, ["a", "b"]);
    }

    #[test]
    fn a_missing_file_is_an_error_and_leaves_no_record() {
        let dir = tempfile::tempdir().unwrap();
        let trash = dir.path().join("Trash");
        assert!(move_to_trash(&trash, &dir.path().join("gone.dng"), "2024-05-01T12:00:00").is_err());
        let records = fs::read_dir(trash.join("info")).map_or(0, Iterator::count);
        assert_eq!(records, 0);
    }

    #[test]
    fn a_symlink_is_moved_and_its_target_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("elsewhere/real.dng");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"raw").unwrap();
        let link = dir.path().join("shoot/link.dng");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let trash = dir.path().join("Trash");
        trash_file(&trash, &link, "2024-05-01T12:00:00").unwrap();
        assert!(fs::symlink_metadata(&link).is_err(), "the link left its folder");
        assert_eq!(fs::read(&target).unwrap(), b"raw", "what it pointed at is untouched");
        let moved = fs::symlink_metadata(trash.join("files/link.dng")).unwrap();
        assert!(moved.file_type().is_symlink());
        let info = fs::read_to_string(trash.join("info/link.dng.trashinfo")).unwrap();
        assert!(info.contains("/shoot/link.dng\n"), "{info}");
    }

    #[test]
    fn a_shared_trash_needs_a_real_sticky_directory() {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path();
        let uid = 1234;
        assert_eq!(per_mount_trash(top, uid).unwrap(), top.join(".Trash-1234"), "no .Trash at all");
        assert_eq!(fs::metadata(top.join(".Trash-1234")).unwrap().mode() & 0o777, 0o700);
        fs::create_dir(top.join(".Trash")).unwrap();
        assert_eq!(per_mount_trash(top, uid).unwrap(), top.join(".Trash-1234"), "not sticky");
        fs::set_permissions(top.join(".Trash"), fs::Permissions::from_mode(0o1777)).unwrap();
        assert_eq!(per_mount_trash(top, uid).unwrap(), top.join(".Trash/1234"));
        assert_eq!(fs::metadata(top.join(".Trash/1234")).unwrap().mode() & 0o777, 0o700);
    }

    #[test]
    fn a_symlinked_dot_trash_is_not_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let top = dir.path();
        fs::create_dir(top.join("real")).unwrap();
        fs::set_permissions(top.join("real"), fs::Permissions::from_mode(0o1777)).unwrap();
        std::os::unix::fs::symlink(top.join("real"), top.join(".Trash")).unwrap();
        assert_eq!(per_mount_trash(top, 7).unwrap(), top.join(".Trash-7"));
    }

    #[test]
    fn a_per_drive_trash_records_the_path_from_the_drive_root() {
        let dir = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(dir.path()).unwrap();
        let file = top.join("photos/a b.dng");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, b"raw").unwrap();
        let trash = per_mount_trash(&top, 99).unwrap();
        move_into(&trash, &file, "2024-05-01T12:00:00", Some(&top)).unwrap();
        let info = fs::read_to_string(trash.join("info/a b.dng.trashinfo")).unwrap();
        assert!(info.contains("Path=photos/a%20b.dng\n"), "{info}");
        assert!(trash.join("files/a b.dng").exists());
    }
}
