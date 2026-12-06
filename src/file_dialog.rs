//! Native file dialogs via rfd (feature `file-dialog`).

use crate::core::FileDialog;
use std::path::PathBuf;

pub struct RfdFileDialog;

impl FileDialog for RfdFileDialog {
    fn open_file(&self, title: &str) -> Option<PathBuf> {
        rfd::FileDialog::new().set_title(title).pick_file()
    }
    fn save_file(&self, title: &str) -> Option<PathBuf> {
        rfd::FileDialog::new().set_title(title).save_file()
    }
    fn open_folder(&self, title: &str) -> Option<PathBuf> {
        rfd::FileDialog::new().set_title(title).pick_folder()
    }
}
