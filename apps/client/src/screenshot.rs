//! `--screenshot`: saving the PNG, and the exit code once the window has closed.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Context;

fn save_png(path: &Path, img: &egui::ColorImage) -> anyhow::Result<()> {
    let [w, h] = img.resolution();
    let file = BufWriter::new(File::create(path).with_context(|| path.display().to_string())?);
    let mut enc = png::Encoder::new(file, u32::try_from(w)?, u32::try_from(h)?);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header()?;
    writer.write_image_data(img.as_raw())?;
    Ok(())
}

/// The closure `--screenshot` saves with: writes the PNG and records success.
pub(crate) fn screenshot_saver(
    path: PathBuf,
    taken: Arc<AtomicBool>,
) -> Box<dyn FnOnce(&egui::ColorImage) + Send> {
    Box::new(move |img| match save_png(&path, img) {
        Ok(()) => {
            taken.store(true, Ordering::SeqCst);
            tracing::info!(path = %path.display(), "screenshot saved");
        }
        Err(e) => tracing::error!(error = %e, "screenshot failed"),
    })
}

/// A `--screenshot` run fails when no screenshot was saved: the save failed,
/// or the window closed before it was taken.
pub(crate) fn screenshot_exit(asked: bool, taken: &AtomicBool) -> ExitCode {
    if asked && !taken.load(Ordering::SeqCst) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// The exit code once the window has closed: a failure when the window failed (its GPU device was
/// lost, see `WindowFailure`), else the `--screenshot` result.
pub(crate) fn window_exit(window_failed: bool, screenshot: ExitCode) -> ExitCode {
    if window_failed {
        ExitCode::FAILURE
    } else {
        screenshot
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> egui::ColorImage {
        egui::ColorImage::new([2, 2], vec![egui::Color32::RED; 4])
    }

    #[test]
    fn a_failed_screenshot_is_a_failure() {
        let dir = std::env::temp_dir().join(format!("jetty-shot-{}", std::process::id()));
        let missing = dir.join("no-such-dir").join("shot.png");
        let taken = Arc::new(AtomicBool::new(false));
        screenshot_saver(missing, taken.clone())(&image());
        assert!(
            !taken.load(Ordering::SeqCst),
            "a failed save is not a success"
        );
        assert_eq!(screenshot_exit(true, &taken), ExitCode::FAILURE);
    }

    #[test]
    fn a_saved_screenshot_succeeds_and_none_asked_is_not_a_failure() {
        let dir = std::env::temp_dir().join(format!("jetty-shot-ok-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("shot.png");
        let taken = Arc::new(AtomicBool::new(false));
        screenshot_saver(path.clone(), taken.clone())(&image());
        assert!(path.exists());
        assert_eq!(screenshot_exit(true, &taken), ExitCode::SUCCESS);
        std::fs::remove_dir_all(&dir).ok();
        // Asked for one, the window closed before it was taken.
        let never = AtomicBool::new(false);
        assert_eq!(screenshot_exit(true, &never), ExitCode::FAILURE);
        // No --screenshot at all.
        assert_eq!(screenshot_exit(false, &never), ExitCode::SUCCESS);
    }

    #[test]
    fn a_window_that_failed_exits_non_zero_whatever_the_screenshot() {
        assert_eq!(window_exit(true, ExitCode::SUCCESS), ExitCode::FAILURE);
        assert_eq!(window_exit(true, ExitCode::FAILURE), ExitCode::FAILURE);
        assert_eq!(window_exit(false, ExitCode::SUCCESS), ExitCode::SUCCESS);
        assert_eq!(window_exit(false, ExitCode::FAILURE), ExitCode::FAILURE);
    }
}
