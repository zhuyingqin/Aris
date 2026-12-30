//! Bounded OOXML reads. Relationships are ZIP keys only; never resolve them on disk or online.
use super::*;
use crate::docx::{office_archive, read_bytes, xml_part};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
};
use zip::ZipArchive;

pub(super) type Package<'a> = ZipArchive<Cursor<&'a [u8]>>;
const PPT: &str = "ppt/presentation.xml";
const DOC: &str = "word/document.xml";
pub(super) const EMBEDDED: &str = "embedded Office images";

pub(super) fn xml(text: &str) -> io::Result<roxmltree::Document<'_>> {
    roxmltree::Document::parse(text).map_err(io::Error::other)
}

pub(super) fn relations(
    zip: &mut Package<'_>,
    part: &str,
    kind: &str,
) -> io::Result<BTreeMap<String, String>> {
    let (dir, name) = part
        .rsplit_once('/')
        .ok_or_else(|| invalid_input("invalid part"))?;
    let rel = format!("{dir}/_rels/{name}.rels");
    if zip.index_for_name(&rel).is_none() {
        return Ok(BTreeMap::new());
    }
    let text = xml_part(zip, &rel)?;
    let mut links = BTreeMap::new();
    for node in xml(&text)?
        .descendants()
        .filter(|n| n.has_tag_name("Relationship"))
    {
        if node.attribute("TargetMode").unwrap_or("Internal") != "Internal"
            || !node.attribute("Type").is_some_and(|k| k.ends_with(kind))
        {
            continue;
        }
        let (Some(id), Some(target)) = (node.attribute("Id"), node.attribute("Target")) else {
            continue;
        };
        let mut components = if target.starts_with('/') {
            vec![]
        } else {
            dir.split('/').collect()
        };
        for component in target.split('/') {
            match component {
                "" | "." => (),
                ".." => {
                    components
                        .pop()
                        .ok_or_else(|| invalid_input("invalid package relationship"))?;
                }
                value => components.push(value),
            }
        }
        links.insert(id.to_owned(), components.join("/"));
    }
    Ok(links)
}

pub(super) fn slide_order(zip: &mut Package<'_>) -> io::Result<Vec<String>> {
    let links = relations(zip, PPT, "/slide")?;
    let text = xml_part(zip, PPT)?;
    let mut parts = Vec::new();
    let mut seen = BTreeSet::new();
    for node in xml(&text)?
        .descendants()
        .filter(|n| n.has_tag_name("sldId"))
    {
        let part = node
            .attributes()
            .find(|a| a.name() == "id" && a.namespace().is_some())
            .and_then(|a| links.get(a.value()))
            .filter(|p| p.starts_with("ppt/slides/") && p.ends_with(".xml"))
            .ok_or_else(|| invalid_input("missing PPTX slide relationship"))?;
        if !seen.insert(part) || parts.len() >= 5000 {
            return Err(invalid_input("duplicate or excessive PPTX slides"));
        }
        parts.push(part.clone());
    }
    Ok(parts)
}

fn paragraphs(zip: &mut Package<'_>, part: &str) -> io::Result<String> {
    let text = xml_part(zip, part)?;
    let doc = xml(&text)?;
    let mut content = String::new();
    for n in doc.descendants().filter(roxmltree::Node::is_element) {
        match n.tag_name().name() {
            "p" | "br" if !content.is_empty() => content.push('\n'),
            "t" => content.push_str(n.text().unwrap_or_default()),
            _ => (),
        }
    }
    Ok(content)
}

/// Native slide text and speaker notes use presentation order, not ZIP order or file names.
pub fn read_slides(
    path: &str,
    offset: Option<usize>,
    limit: Option<usize>,
) -> io::Result<serde_json::Value> {
    let path = crate::file_ops::normalize_read_path(path)?;
    let bytes = read_bytes(&path)?;
    let mut zip = office_archive(&bytes, PPT)?;
    let slides = slide_order(&mut zip)?;
    let start = offset.unwrap_or(0).min(slides.len());
    let mut content = String::new();
    let mut next = start;
    for (i, part) in slides
        .iter()
        .enumerate()
        .skip(start)
        .take(limit.unwrap_or(12).clamp(1, 50))
    {
        let mut block = format!("--- Slide {} ---\n{}\n", i + 1, paragraphs(&mut zip, part)?);
        if let Some(notes) = relations(&mut zip, part, "/notesSlide")?
            .values()
            .find(|p| p.starts_with("ppt/notesSlides/") && p.ends_with(".xml"))
        {
            block.push_str(&format!("Notes: {}\n", paragraphs(&mut zip, notes)?));
        }
        if content.len() + block.len() > 96 * 1024 && !content.is_empty() {
            break;
        }
        if block.len() > 96 * 1024 {
            block.truncate(block.floor_char_boundary(96 * 1024));
            block.push_str("\n[Slide truncated]\n");
        }
        content.push_str(&block);
        next = i + 1;
    }
    Ok(serde_json::json!({
        "type": "pptx",
        "revision": crate::file_ops::content_revision(&bytes),
        "file": {"filePath": path, "content": content},
        "totalSlides": slides.len(),
        "nextOffset": (next < slides.len()).then_some(next)
    }))
}

pub(super) fn embedded(
    path: &Path,
    input: &ReadPdfPagesInput,
    cancel: &dyn Fn() -> bool,
) -> io::Result<PdfPagesOutput> {
    let bytes = read_bytes(path)?;
    let slides = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pptx"));
    let mut zip = office_archive(&bytes, if slides { PPT } else { DOC })?;
    let parts = if slides {
        slide_order(&mut zip)?
    } else {
        vec![DOC.to_owned()]
    };
    let prefix = if slides { "ppt/media/" } else { "word/media/" };
    let mut images = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, part) in parts.iter().enumerate() {
        check_cancel(cancel)?;
        let links = relations(&mut zip, part, "/image")?;
        if links.is_empty() {
            continue;
        }
        let text = xml_part(&mut zip, part)?;
        for n in xml(&text)?.descendants().filter(|n| n.has_tag_name("blip")) {
            let Some(name) = n
                .attributes()
                .find(|a| a.name() == "embed")
                .and_then(|a| links.get(a.value()))
            else {
                continue;
            };
            if name.starts_with(prefix) && seen.insert(name.clone()) {
                images.push((i + 1, name.clone()));
            }
        }
    }
    let requested = input
        .pages
        .as_deref()
        .map(parse_page_spec)
        .transpose()?
        .unwrap_or_else(|| (1..=images.len().min(MAX_PDF_PAGES_PER_CALL)).collect());
    let mut output = PdfPagesOutput {
        kind: OUTPUT_KIND.into(),
        file_path: input.path.clone(),
        page_count: Some(images.len()),
        renderer: EMBEDDED.into(),
        dpi: 0,
        pages: vec![],
        ocr_engine: None,
        warnings: vec![],
        remaining_pages: None,
    };
    if let Some(region) = input.region {
        output
            .warnings
            .push(format!("Cropped view only: {region:?} per 1000."));
    }
    let work = tempfile::tempdir()?;
    for (idx, &number) in requested.iter().enumerate() {
        check_cancel(cancel)?;
        if idx >= MAX_PDF_PAGES_PER_CALL {
            output.remaining_pages = Some(format_page_list(&requested[idx..]));
            break;
        }
        let Some((slide, name)) = images.get(number - 1) else {
            output.warnings.push(format!("No image {number}"));
            continue;
        };
        let mut data = Vec::new();
        zip.by_name(name)
            .map_err(io::Error::other)?
            .take(MAX_PAGE_IMAGE_BYTES as u64 + 1)
            .read_to_end(&mut data)?;
        if data.len() > MAX_PAGE_IMAGE_BYTES {
            output.warnings.push(format!("Image {number} too large"));
            continue;
        }
        let (mime, ext) = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
            ("image/png", "png")
        } else if data.starts_with(&[255, 216, 255]) {
            ("image/jpeg", "jpg")
        } else {
            output
                .warnings
                .push(format!("Image {number} is not PNG/JPEG"));
            continue;
        };
        let (mime, ext) = if let Some(region) = input.region {
            data = crop_image(&data, region)?;
            if data.len() > MAX_PAGE_IMAGE_BYTES {
                output
                    .warnings
                    .push(format!("Image {number} crop too large"));
                continue;
            }
            ("image/png", "png")
        } else {
            (mime, ext)
        };
        if slides {
            output
                .warnings
                .push(format!("Image {number}: first used on slide {slide}"));
        }
        let mut ocr_boxes = Vec::new();
        let mut ocr_text = None;
        if input.ocr {
            let file = work.path().join(format!("image-{number}.{ext}"));
            std::fs::write(&file, &data)?;
            ocr_text = recognize_or_warn(
                &file,
                None,
                number,
                cancel,
                &mut output.ocr_engine,
                &mut ocr_boxes,
                &mut output.warnings,
            )?;
        }
        output.pages.push(RenderedPdfPage {
            page: number,
            media_type: mime.into(),
            bytes: data.len(),
            base64: BASE64_STANDARD.encode(data),
            ocr_text,
            ocr_boxes,
        });
    }
    if output.pages.is_empty() {
        return Err(invalid_input(format!(
            "No supported embedded images selected ({} referenced). {}",
            images.len(),
            output.warnings.join("; ")
        )));
    }
    Ok(output)
}

pub(super) fn preview(
    path: &Path,
    dir: &Path,
    cancel: &dyn Fn() -> bool,
) -> io::Result<(PathBuf, String)> {
    let slides = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pptx"));
    let bytes = read_bytes(path)?;
    crate::docx::ensure_office_render(&bytes, if slides { PPT } else { DOC })?;
    let source = dir.join(if slides {
        "document.pptx"
    } else {
        "document.docx"
    });
    std::fs::write(&source, bytes)?;
    let pdf = dir.join("document.pdf");
    let engine = if let Some(tool) = std::env::var_os("SOMNIQ_OFFICE2PDF")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
    {
        run_renderer(
            crate::hidden_command(tool).arg(&source).arg("-o").arg(&pdf),
            "office2pdf",
            cancel,
        )?;
        "office2pdf".to_owned()
    } else {
        crate::document_export::convert_local_pdf(dir, &source, slides, cancel).map_err(|err| {
            if cancel() { return io::Error::new(io::ErrorKind::Interrupted,"interrupted by user"); }
            io::Error::other(format!("Office preview unavailable: {err}. Use read_file for text or embedded=true for original images."))
        })?
    };
    if std::fs::metadata(&pdf)?.len() > 128 * 1024 * 1024 {
        return Err(invalid_input("Office preview exceeds 128 MiB"));
    }
    Ok((pdf, engine))
}
