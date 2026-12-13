//! `--screenshot`: saving the PNG (the window's [`SaveScreenshot`] port, which the window calls on its link worker
//! thread, not the UI thread), and the exit code once the window has closed.

use std::fs::{self, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Context;
use jetty_ui::SaveScreenshot;

/// Encodes `img` as an RGBA PNG into `out`, its end chunk written and `out` flushed: a failed last write is an
/// error, not lost in a drop.
fn encode_png(out: impl Write, img: &egui::ColorImage) -> anyhow::Result<()> {
    let [w, h] = img.resolution();
    let mut enc = png::Encoder::new(out, u32::try_from(w)?, u32::try_from(h)?);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header()?;
    writer.write_image_data(img.as_raw())?;
    writer.finish()?;
    Ok(())
}

/// The temporary file beside `path` that [`save_png`] writes first: `FILE.tmp-<pid>`.
fn temporary_path(path: &Path) -> anyhow::Result<PathBuf> {
    let mut name = path.file_name().context("not a file name")?.to_os_string();
    name.push(format!(".tmp-{}", std::process::id()));
    Ok(path.with_file_name(name))
}

/// Writes `img` to `path` as a PNG: into a temporary file beside it, then renamed into place, so `path` is either
/// the whole PNG or as it was. The temporary file must not exist yet (`create_new`): anything already at its name,
/// a link included, is neither written through nor removed. A process that ends mid-write leaves only the temporary
/// file; a failed write removes it (best-effort).
fn save_png(path: &Path, img: &egui::ColorImage) -> anyhow::Result<()> {
    let written = temporary_path(path).and_then(|tmp| {
        let file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        let result =
            encode_png(BufWriter::new(file), img).and_then(|()| Ok(fs::rename(&tmp, path)?));
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    });
    written.with_context(|| path.display().to_string())
}

/// The port `--screenshot` saves with: writes the PNG to `path` and records success in `taken`. A failure is
/// returned, with its cause; the window logs it.
pub(crate) fn screenshot_saver(path: PathBuf, taken: Arc<AtomicBool>) -> SaveScreenshot {
    Arc::new(move |img| {
        save_png(&path, img).map_err(|e| io::Error::other(format!("{e:#}")))?;
        taken.store(true, Ordering::SeqCst);
        tracing::info!(path = %path.display(), "screenshot saved");
        Ok(())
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
        let err = screenshot_saver(missing.clone(), taken.clone())(&image())
            .expect_err("no folder to write in");
        assert!(
            err.to_string().contains(&missing.display().to_string()),
            "the error names the file: {err}"
        );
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
        screenshot_saver(path.clone(), taken.clone())(&image()).expect("saved");
        assert!(path.exists());
        assert_eq!(screenshot_exit(true, &taken), ExitCode::SUCCESS);
        std::fs::remove_dir_all(&dir).ok();
        // Asked for one, the window closed before it was taken.
        let never = AtomicBool::new(false);
        assert_eq!(screenshot_exit(true, &never), ExitCode::FAILURE);
        // No --screenshot at all.
        assert_eq!(screenshot_exit(false, &never), ExitCode::SUCCESS);
    }

    /// A fresh, empty folder for one test.
    fn fresh_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jetty-shot-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    /// The names in `dir`, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .expect("read dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_failed_write_leaves_no_file_and_no_temporary_file() {
        let dir = fresh_dir("half");
        let path = dir.join("shot.png");
        let taken = Arc::new(AtomicBool::new(false));
        // The PNG encoder refuses a zero-width image after the file is created: a write that fails part way.
        let empty = egui::ColorImage::new([0, 2], Vec::new());
        screenshot_saver(path.clone(), taken.clone())(&empty).expect_err("a zero-width PNG");
        assert_eq!(
            names(&dir),
            Vec::<String>::new(),
            "no FILE, no temporary file"
        );
        assert!(!taken.load(Ordering::SeqCst));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_temporary_path_already_taken_is_refused_and_left_alone() {
        let dir = fresh_dir("taken");
        let path = dir.join("shot.png");
        let target = dir.join("target");
        std::fs::write(&target, b"keep").expect("target");
        // Something already at the temporary name, here a link to another file: the save neither writes through
        // it nor removes it.
        let tmp = temporary_path(&path).expect("tmp");
        std::os::unix::fs::symlink(&target, &tmp).expect("link");
        let taken = Arc::new(AtomicBool::new(false));
        screenshot_saver(path.clone(), taken.clone())(&image()).expect_err("the name is taken");
        assert_eq!(std::fs::read(&target).expect("target"), b"keep");
        assert!(
            std::fs::symlink_metadata(&tmp).is_ok(),
            "the link is left alone"
        );
        assert!(!path.exists() && !taken.load(Ordering::SeqCst));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_saved_screenshot_is_the_whole_png_and_nothing_else() {
        let dir = fresh_dir("whole");
        let path = dir.join("shot.png");
        let taken = Arc::new(AtomicBool::new(false));
        screenshot_saver(path.clone(), taken)(&image()).expect("saved");
        assert_eq!(names(&dir), ["shot.png"], "the temporary file was renamed");
        let mut reader =
            png::Decoder::new(io::BufReader::new(fs::File::open(&path).expect("open")))
                .read_info()
                .expect("a PNG");
        let mut pixels = vec![0; reader.output_buffer_size().expect("size")];
        reader.next_frame(&mut pixels).expect("its frame");
        reader.finish().expect("its end chunk");
        assert_eq!(pixels, image().as_raw());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Takes every write, and fails when flushed.
    struct FailsOnFlush;

    impl Write for FailsOnFlush {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::other("no space left"))
        }
    }

    /// Takes the header and the image data, and fails on the last bytes (the end chunk).
    struct FailsAfter(usize);

    impl Write for FailsAfter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if buf.len() > self.0 {
                return Err(io::Error::other("no space left"));
            }
            self.0 -= buf.len();
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_failed_final_write_is_an_error() {
        assert!(
            encode_png(FailsOnFlush, &image()).is_err(),
            "a failed flush is an error"
        );
        let mut whole = Vec::new();
        encode_png(&mut whole, &image()).expect("encoded");
        // IEND is the last 12 bytes: everything before it is taken.
        assert!(
            encode_png(FailsAfter(whole.len() - 12), &image()).is_err(),
            "a failed end chunk is an error"
        );
    }

    #[test]
    fn a_window_that_failed_exits_non_zero_whatever_the_screenshot() {
        assert_eq!(window_exit(true, ExitCode::SUCCESS), ExitCode::FAILURE);
        assert_eq!(window_exit(true, ExitCode::FAILURE), ExitCode::FAILURE);
        assert_eq!(window_exit(false, ExitCode::SUCCESS), ExitCode::SUCCESS);
        assert_eq!(window_exit(false, ExitCode::FAILURE), ExitCode::FAILURE);
    }
}
