//! Exporting a raw file as itself: a copy of the file and a sidecar that carries the edit. The
//! copy is made under a hidden name by an encode worker, and takes its final name when its
//! turn comes, so originals are numbered in photo order like every other file.

use crate::Error;
use std::{
    fmt,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use unlight_output::ImageMetadata;

/// Writes the photo's sidecar to the path it is given.
pub type SidecarWriter = Arc<dyn Fn(&Path) -> Result<(), String> + Send + Sync>;

/// What a job needs to be exported as a copy of its raw file.
#[derive(Clone)]
pub struct Original {
    pub sidecar: SidecarWriter,
    /// What is known without opening the file, which is all a folder or file name can use.
    pub metadata: ImageMetadata,
}

impl fmt::Debug for Original {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Original").field("metadata", &self.metadata).finish_non_exhaustive()
    }
}

/// A copy of a raw file that has no name yet. Dropping it deletes it.
pub(crate) struct PendingCopy {
    partial: PathBuf,
    directory: PathBuf,
    name: PathBuf,
    source: PathBuf,
    sidecar: SidecarWriter,
}

fn io_error(path: &Path, error: &std::io::Error) -> Error {
    Error::Unavailable(format!("couldn't copy {}: {error}", path.display()))
}

/// Copies `source` into `directory` as a hidden file.
pub(crate) fn stage(source: &Path, directory: &Path, sidecar: SidecarWriter) -> Result<PendingCopy, Error> {
    let Some(name) = source.file_name() else {
        return Err(Error::Unavailable(format!("{} has no file name", source.display())));
    };
    // A counter makes the name unique among the encoders working at once, which `exists` can't.
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let serial = COUNTER.fetch_add(1, Ordering::Relaxed);
    let partial = directory.join(format!(".{}.{}-{serial}.unlight-partial", name.to_string_lossy(), std::process::id()));
    if let Err(error) = fs::copy(source, &partial) {
        let _ = fs::remove_file(&partial);
        return Err(io_error(source, &error));
    }
    Ok(PendingCopy { partial, directory: directory.to_owned(), name: PathBuf::from(name), source: source.to_owned(), sidecar })
}

impl Drop for PendingCopy {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.partial);
    }
}

/// `name`, or `name-1.ext`, `name-2.ext`... in the first form that exists neither as a file
/// nor as a sidecar.
fn free_name(directory: &Path, name: &Path) -> PathBuf {
    let stem = name.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let extension = name.extension().map(|extension| extension.to_string_lossy().into_owned());
    let candidate = |suffix: Option<u32>| {
        let stem = match suffix {
            Some(number) => format!("{stem}-{number}"),
            None => stem.clone(),
        };
        match &extension {
            Some(extension) => directory.join(format!("{stem}.{extension}")),
            None => directory.join(stem),
        }
    };
    let taken = |path: &Path| path.exists() || path.with_extension("xmp").exists();
    std::iter::once(None)
        .chain((1..).map(Some))
        .map(candidate)
        .find(|path| !taken(path))
        .unwrap_or_else(|| candidate(None))
}

impl PendingCopy {
    /// Takes the first free name, then writes the sidecar beside it. A sidecar that can't be
    /// written is an error that says the photo did arrive.
    pub(crate) fn publish(self) -> Result<PathBuf, Error> {
        let target = free_name(&self.directory, &self.name);
        fs::rename(&self.partial, &target).map_err(|error| io_error(&self.source, &error))?;
        if let Err(error) = (self.sidecar)(&target.with_extension("xmp")) {
            return Err(Error::Unavailable(format!(
                "{} was copied, but its sidecar wasn't: {error}",
                target.display()
            )));
        }
        Ok(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sidecar(text: &'static str) -> SidecarWriter {
        Arc::new(move |destination| fs::write(destination, text).map_err(|error| error.to_string()))
    }

    #[test]
    fn the_original_is_copied_with_its_sidecar_and_never_overwrites() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("shoot/IMG_1.CR3");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, b"raw bytes").unwrap();
        let out = directory.path().join("out");
        fs::create_dir_all(&out).unwrap();

        let first = stage(&source, &out, sidecar("<xmp/>")).unwrap().publish().unwrap();
        assert_eq!(first, out.join("IMG_1.CR3"));
        assert_eq!(fs::read(&first).unwrap(), b"raw bytes");
        assert_eq!(fs::read(out.join("IMG_1.xmp")).unwrap(), b"<xmp/>");

        let second = stage(&source, &out, sidecar("<xmp/>")).unwrap().publish().unwrap();
        assert_eq!(second, out.join("IMG_1-1.CR3"));
        assert_eq!(fs::read(out.join("IMG_1-1.xmp")).unwrap(), b"<xmp/>");
        assert_eq!(fs::read_dir(&out).unwrap().count(), 4, "no partial files should remain");
    }

    #[test]
    fn a_copy_that_is_never_published_leaves_nothing_behind() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("IMG_1.CR3");
        fs::write(&source, b"raw").unwrap();
        let out = directory.path().join("out");
        fs::create_dir_all(&out).unwrap();
        drop(stage(&source, &out, sidecar("x")).unwrap());
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    }

    #[test]
    fn a_failed_sidecar_says_the_photo_was_copied() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("IMG_1.CR3");
        fs::write(&source, b"raw bytes").unwrap();
        let out = directory.path().join("out");
        fs::create_dir_all(&out).unwrap();
        let failing: SidecarWriter = Arc::new(|_| Err("disk full".to_owned()));
        let error = stage(&source, &out, failing).unwrap().publish().unwrap_err().to_string();
        assert!(error.contains("was copied, but its sidecar wasn't"), "{error}");
        assert!(error.contains("disk full"), "{error}");
        assert_eq!(fs::read(out.join("IMG_1.CR3")).unwrap(), b"raw bytes");
    }
}
