//! Bundled CPU OCR. Only the desktop bootstrap supplies a trusted executable directory.
//! The optional store contains weights, never executables; inference never uses the network.
use super::*;
use std::{fs, io::Write, sync::OnceLock};

static ROOTS: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
const FILES: [&str; 3] = ["det.onnx", "rec.onnx", "dict.txt"];
const HELPER: &str = if cfg!(windows) {
    "somniq-ocr.exe"
} else {
    "somniq-ocr"
};

pub fn configure_bundled_ocr(resources: PathBuf, optional: PathBuf) {
    if resources.is_absolute() && optional.is_absolute() {
        let _ = ROOTS.set((resources, optional));
    }
}

pub fn bundled_ocr_available() -> bool {
    ROOTS.get().is_some_and(|(dir, _)| {
        dir.join(HELPER).is_file()
            && (!cfg!(windows) || dir.join("rapidocrlite.dll").is_file())
            && FILES.iter().all(|name| dir.join(name).is_file())
    })
}

#[derive(Clone, Copy)]
pub(super) struct Engine<'a> {
    bundled: &'a Path,
    optional: &'a Path,
    small: bool,
    orientation: bool,
}

pub(super) fn selected() -> Option<Engine<'static>> {
    let (bundled, optional) = ROOTS.get()?;
    if !bundled_ocr_available() {
        return None;
    }
    Some(Engine {
        bundled,
        optional,
        small: optional.join("small/enabled").is_file(),
        orientation: optional.join("orientation/enabled").is_file(),
    })
}

impl Engine<'_> {
    pub(super) fn name(self) -> &'static str {
        match (self.small, self.orientation) {
            (true, true) => "RapidOCRLite Small + orientation",
            (true, false) => "RapidOCRLite Small",
            (false, true) => "RapidOCRLite Tiny + orientation",
            (false, false) => "RapidOCRLite Tiny",
        }
    }

    pub(super) fn read(self, path: &Path, cancel: &dyn Fn() -> bool) -> io::Result<Recognition> {
        check_cancel(cancel)?;
        let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
        if !matches!(
            reader.format(),
            Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)
        ) {
            return Err(invalid_input("OCR needs a PNG or JPEG"));
        }
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        let decoded = reader.decode().map_err(io::Error::other)?;
        if u64::from(decoded.width()) * u64::from(decoded.height()) > 32_000_000 {
            return Err(invalid_input("OCR page too large"));
        }
        let rgb = if decoded.color().has_alpha() {
            let mut rgba = decoded.into_rgba8();
            for pixel in rgba.pixels_mut() {
                let alpha = u16::from(pixel[3]);
                for channel in &mut pixel.0[..3] {
                    *channel = ((u16::from(*channel) * alpha + 255 * (255 - alpha)) / 255) as u8;
                }
            }
            image::DynamicImage::ImageRgba8(rgba).into_rgb8()
        } else {
            decoded.into_rgb8()
        };
        let job = tempfile::tempdir()?;
        let dir = job.path();
        {
            let mut file = fs::File::create(dir.join("input.ppm"))?;
            write!(file, "P6\n{} {}\n255\n", rgb.width(), rgb.height())?;
            file.write_all(rgb.as_raw())?;
        }
        drop(rgb);
        check_cancel(cancel)?;
        let mut command = crate::hidden_command(self.bundled.join(HELPER));
        command
            .current_dir(dir)
            .env_remove("PPOCR_CLS_MODEL")
            .env_remove("PPOCR_USE_CLS");
        let weights = if self.small {
            self.optional.join("small")
        } else {
            self.bundled.to_owned()
        };
        for file in FILES {
            stage(&weights.join(file), &dir.join(file))?;
        }
        if self.orientation {
            stage(
                &self.optional.join("orientation/cls.onnx"),
                &dir.join("cls.onnx"),
            )?;
            command.arg("--orientation");
        }
        let out = run_renderer(&mut command, self.name(), cancel)?;
        parse_boxes(&String::from_utf8(out).map_err(io::Error::other)?)
    }

    pub(super) fn tiny(self) -> Self {
        Self {
            small: false,
            orientation: false,
            ..self
        }
    }
}

// A private working directory with ASCII filenames also works with non-ASCII user names.
fn stage(source: &Path, dest: &Path) -> io::Result<()> {
    if fs::hard_link(source, dest).is_err() {
        fs::copy(source, dest)?;
    }
    Ok(())
}

fn parse_boxes(raw: &str) -> io::Result<Recognition> {
    let mut result = Recognition::default();
    for record in raw.lines() {
        let (prefix, text) = record
            .split_once('\t')
            .ok_or_else(|| invalid_input("missing OCR box"))?;
        let numbers = prefix
            .split_whitespace()
            .map(str::parse::<i32>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(io::Error::other)?;
        let &[x, y, w, h, score] = numbers.as_slice() else {
            return Err(invalid_input("invalid OCR box"));
        };
        if !(0..=1000).contains(&score) || w < 0 || h < 0 {
            return Err(invalid_input("invalid OCR dimensions or score"));
        }
        if text.trim().is_empty() {
            continue;
        }
        if !result.text.is_empty() {
            result.text.push('\n');
        }
        result.text.push_str(text.trim());
        result.boxes.push(OcrBox {
            xywh: [x, y, w, h],
            confidence_milli: score as u16,
        });
    }
    Ok(result)
}
