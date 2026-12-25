//! Batch export on a worker. It describes the photos to `unlight_deliver`, which decodes, renders
//! and encodes them on a device of its own, and turns what comes back into events for the UI.

use crate::{
    export_plan::{self, ExportPlan},
    state::export::ExportFailure,
};
use anyhow::{Context, Result};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
};
use unlight_catalog::{Catalog, VariantId};
use unlight_deliver::{Batch, Event, Extras, Job, Original, SidecarWriter};
use unlight_output::{CollisionPolicy, ExportSettings, ImageMetadata};

pub enum ExportEvent {
    Started { name: String },
    /// `path` is the file that was written, or the one that was already there.
    Finished { skipped: bool, device_losses: u32, path: Option<PathBuf> },
    Failed(ExportFailure),
    Done { cancelled: bool },
}

#[derive(Clone)]
pub struct ExportJob {
    pub variants: Vec<VariantId>,
    pub settings: ExportSettings,
    /// Where each file goes, what it's numbered and what it claims about its author.
    pub plan: ExportPlan,
}

/// A running export. Dropping it cancels what's left and waits for the file in progress.
pub struct Exporter {
    cancel: Arc<AtomicBool>,
    events: Receiver<ExportEvent>,
    thread: Option<thread::JoinHandle<()>>,
}

/// What the plan adds to every file's metadata.
fn extras(plan: &ExportPlan) -> Extras {
    let present = |text: &str| {
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    Extras {
        custom_text: present(&plan.naming.custom_text),
        creator: present(&plan.attribution.creator),
        copyright: present(&plan.attribution.copyright),
    }
}

fn sidecar_for(catalog: &Arc<Catalog>, id: VariantId) -> SidecarWriter {
    let catalog = catalog.clone();
    Arc::new(move |destination: &Path| catalog.write_sidecar_copy(id, destination).map_err(|error| error.to_string()))
}

/// Describes one photo. A photo the catalog can't find becomes a job that fails with the reason
/// and keeps its number.
fn job_for(catalog: &Arc<Catalog>, id: VariantId, index: usize, plan: &ExportPlan) -> Job {
    let lookup = || -> Result<Job> {
        let variant = catalog.variant(id)?;
        let photo = catalog.photo(variant.photo)?;
        let name = photo
            .path
            .file_name()
            .map_or_else(|| format!("photo {}", id.0), |name| name.to_string_lossy().into_owned());
        // The sidecar is read, never written: an export doesn't touch the source folder.
        let original = plan.original.then(|| Original {
            sidecar: sidecar_for(catalog, id),
            metadata: export_plan::metadata_from_catalog(&photo, variant.rating),
        });
        Ok(Job {
            name,
            path: photo.path,
            recipe: variant.recipe.effective(),
            orientation: variant.recipe.orientation,
            rating: variant.rating,
            problem: None,
            sequence: plan.sequence_for(index),
            extras: extras(plan),
            original,
        })
    };
    lookup().unwrap_or_else(|error| Job {
        name: format!("photo {}", id.0),
        path: PathBuf::new(),
        recipe: Default::default(),
        orientation: Default::default(),
        rating: 0,
        problem: Some(format!("{error:#}")),
        sequence: plan.sequence_for(index),
        extras: Extras::default(),
        original: None,
    })
}

/// With the files going beside the originals, an overwrite must not hit a camera file or a
/// photo in the catalog. Answers the name to use instead when it would. It is asked when the
/// file takes its name, in photo order, so two photos of one batch can't both pick the same.
/// The name it is given is the finished one, and is used as it is.
fn guard_originals(catalog: &Catalog, plan: &ExportPlan, settings: &ExportSettings) -> impl Fn(&Path, &str, &str) -> Option<String> {
    let beside = plan.location.place == export_plan::Place::SameAsOriginal && settings.collision == CollisionPolicy::Overwrite;
    move |directory, stem, extension| {
        if !beside {
            return None;
        }
        let is_photo = |name: &str| catalog.has_photo_named(directory, name).unwrap_or(true);
        unused_name(directory, stem, extension, &is_photo)
    }
}

/// `name_beside_originals` for what is in `directory` now.
fn unused_name(directory: &Path, stem: &str, extension: &str, is_photo: &dyn Fn(&str) -> bool) -> Option<String> {
    let siblings: Vec<String> = std::fs::read_dir(directory)
        .ok()?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    export_plan::name_beside_originals(stem, extension, &siblings, is_photo)
}

fn locate(plan: &ExportPlan, job: &Job, metadata: &ImageMetadata) -> Result<PathBuf, String> {
    plan.locate(&job.path, metadata).map_err(|error| format!("{error:#}"))
}

fn translate(event: Event, variants: &[VariantId]) -> ExportEvent {
    match event {
        Event::Started { name, .. } => ExportEvent::Started { name },
        Event::Finished { path, skipped, device_losses, .. } => ExportEvent::Finished { skipped, device_losses, path },
        Event::Failed { index, name, message } => {
            ExportEvent::Failed(ExportFailure { name, message, variant: variants.get(index).copied() })
        }
    }
}

fn run(
    catalog: &Arc<Catalog>,
    job: &ExportJob,
    cancel: &AtomicBool,
    events: &Sender<ExportEvent>,
    wake: &(dyn Fn() + Sync),
) {
    let send = |event: ExportEvent| {
        let _ = events.send(event);
        wake();
    };
    if let Err(error) = job.plan.preflight() {
        send(ExportEvent::Failed(ExportFailure {
            name: "Export folder".to_owned(),
            message: format!("{error:#}"),
            variant: None,
        }));
        send(ExportEvent::Done { cancelled: false });
        return;
    }
    let jobs = job.variants.iter().enumerate().map(|(index, id)| job_for(catalog, *id, index, &job.plan)).collect();
    let locator = |photo: &Job, metadata: &ImageMetadata| locate(&job.plan, photo, metadata);
    let guard = guard_originals(catalog, &job.plan, &job.settings);
    let mut batch = Batch::new(jobs, &job.settings, Path::new(""));
    batch.options.mask_rasters = crate::mask_rasters();
    batch.locate = Some(&locator);
    batch.guard = Some(&guard);
    let summary = unlight_deliver::run(&batch, cancel, &|event| send(translate(event, &job.variants)));
    send(ExportEvent::Done { cancelled: summary.cancelled });
}

impl Exporter {
    pub fn start(catalog: Arc<Catalog>, job: ExportJob, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, events) = mpsc::channel();
        let flag = cancel.clone();
        let thread = thread::Builder::new()
            .name("unlight-export".into())
            .spawn(move || run(&catalog, &job, &flag, &sender, wake.as_ref()))
            .context("starting the export thread")?;
        Ok(Self { cancel, events, thread: Some(thread) })
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn try_next(&self) -> Option<ExportEvent> {
        self.events.try_recv().ok()
    }
}

impl Drop for Exporter {
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_name_with_braces_is_looked_for_as_it_is() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("a{b}.jpg"), b"x").unwrap();
        fs::write(directory.path().join("a{b}-1.jpg"), b"x").unwrap();
        let photo = |name: &str| name == "a{b}.jpg";
        assert_eq!(unused_name(directory.path(), "a{b}", "jpg", &photo).as_deref(), Some("a{b}-2"));
    }

    #[test]
    fn a_name_that_is_not_a_photo_in_the_folder_is_left_alone() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("shot.jpg"), b"x").unwrap();
        assert_eq!(unused_name(directory.path(), "shot", "jpg", &|_| false), None);
        assert_eq!(unused_name(directory.path(), "shot", "jpg", &|_| true).as_deref(), Some("shot-1"));
    }
}
