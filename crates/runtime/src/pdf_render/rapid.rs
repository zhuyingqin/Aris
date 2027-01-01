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
        self.read_many(&[path], cancel)?
            .pop()
            .ok_or_else(|| invalid_input("missing OCR result"))
    }

    pub(super) fn read_many(
        self,
        paths: &[&Path],
        cancel: &dyn Fn() -> bool,
    ) -> io::Result<Vec<Recognition>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        check_cancel(cancel)?;
        let job = tempfile::tempdir()?;
        let dir = job.path();
        let batch = paths.len() > 1;
        for (index, path) in paths.iter().enumerate() {
            check_cancel(cancel)?;
            let dest = if batch {
                dir.join(format!("input-{index:03}.ppm"))
            } else {
                dir.join("input.ppm")
            };
            write_ppm(&dest, &decode_rgb(path)?)?;
        }
        check_cancel(cancel)?;
        stage_weights(self, dir)?;
        let mut command = crate::hidden_command(self.bundled.join(HELPER));
        command
            .current_dir(dir)
            .env_remove("PPOCR_CLS_MODEL")
            .env_remove("PPOCR_USE_CLS");
        if batch {
            command.arg("--batch").arg(paths.len().to_string());
        }
        if self.orientation {
            command.arg("--orientation");
        }
        let out = run_renderer(&mut command, self.name(), cancel)?;
        parse_pages(
            &String::from_utf8(out).map_err(io::Error::other)?,
            paths.len(),
        )
    }

    pub(super) fn tiny(self) -> Self {
        Self {
            small: false,
            orientation: false,
            ..self
        }
    }
}

fn decode_rgb(path: &Path) -> io::Result<image::RgbImage> {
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
    if decoded.color().has_alpha() {
        let mut rgba = decoded.into_rgba8();
        for pixel in rgba.pixels_mut() {
            let alpha = u16::from(pixel[3]);
            for channel in &mut pixel.0[..3] {
                *channel = ((u16::from(*channel) * alpha + 255 * (255 - alpha)) / 255) as u8;
            }
        }
        Ok(image::DynamicImage::ImageRgba8(rgba).into_rgb8())
    } else {
        Ok(decoded.into_rgb8())
    }
}

fn write_ppm(path: &Path, rgb: &image::RgbImage) -> io::Result<()> {
    let mut file = fs::File::create(path)?;
    write!(file, "P6\n{} {}\n255\n", rgb.width(), rgb.height())?;
    file.write_all(rgb.as_raw())
}

fn stage_weights(engine: Engine<'_>, dir: &Path) -> io::Result<()> {
    let weights = if engine.small {
        engine.optional.join("small")
    } else {
        engine.bundled.to_owned()
    };
    for file in FILES {
        stage(&weights.join(file), &dir.join(file))?;
    }
    if engine.orientation {
        stage(
            &engine.optional.join("orientation/cls.onnx"),
            &dir.join("cls.onnx"),
        )?;
    }
    Ok(())
}

// A private working directory with ASCII filenames also works with non-ASCII user names.
fn stage(source: &Path, dest: &Path) -> io::Result<()> {
    if fs::hard_link(source, dest).is_err() {
        fs::copy(source, dest)?;
    }
    Ok(())
}

fn parse_pages(raw: &str, count: usize) -> io::Result<Vec<Recognition>> {
    let mut pages = Vec::with_capacity(count);
    if count == 1 {
        pages.push(Recognition::default());
    }
    for record in raw.lines() {
        if let Some(index) = record.strip_prefix("@page ") {
            if pages.len() >= count || index.parse::<usize>().ok() != Some(pages.len()) {
                return Err(invalid_input("invalid OCR batch page order"));
            }
            pages.push(Recognition::default());
            continue;
        }
        let result = pages
            .last_mut()
            .ok_or_else(|| invalid_input("missing OCR page marker"))?;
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
    if pages.len() != count {
        return Err(invalid_input("incomplete OCR batch"));
    }
    Ok(pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_preserves_empty_pages_and_single_page_boxes() {
        let line = "1 2 30 40 750\tHello";
        let pages =
            parse_pages(&format!("@page 0\r\n@page 1\r\n{line}\r\n@page 2\r\n"), 3).unwrap();
        assert!(pages[0].text.is_empty() && pages[2].text.is_empty());
        assert_eq!(pages[1].text, "Hello");
        assert_eq!(pages[1].boxes, parse_pages(line, 1).unwrap()[0].boxes);
        assert_eq!(pages[1].boxes[0].confidence_milli, 750);
    }

    #[test]
    fn batch_rejects_missing_duplicate_and_misordered_markers() {
        for raw in [
            "@page 0",
            "@page 0\n@page 0",
            "@page 1\n@page 0",
            "@page 0\n@page 2",
            "1 2 3 4 800\tHello",
            "@page 0\n@page 1\nbad",
        ] {
            assert!(parse_pages(raw, 2).is_err(), "{raw}");
        }
    }
}
