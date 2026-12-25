use std::path::PathBuf;

/// Why one photo of a batch didn't make it. The text is shown to the user as it is.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the file is missing: {}", .0.display())]
    Missing(PathBuf),
    #[error("couldn't decode the raw file: {0}")]
    Decode(#[from] unlight_raw::Error),
    #[error(transparent)]
    Render(#[from] unlight_engine::EngineError),
    #[error(transparent)]
    Output(#[from] unlight_output::Error),
    #[error("{0}")]
    Unavailable(String),
    #[error("the export was cancelled")]
    Cancelled,
    #[error("internal error: {0}")]
    Internal(String),
}

impl Error {
    /// Whether the photo was left out because its file already existed.
    pub(crate) fn is_skipped(&self) -> bool {
        matches!(self, Self::Output(unlight_output::Error::Skipped { .. }))
    }

    /// The file that was already there, for a photo left out because of it.
    pub(crate) fn skipped_path(&self) -> Option<PathBuf> {
        match self {
            Self::Output(unlight_output::Error::Skipped { path }) => Some(path.clone()),
            _ => None,
        }
    }
}
