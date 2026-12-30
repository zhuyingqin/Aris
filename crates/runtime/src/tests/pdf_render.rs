use super::*;

#[test]
fn page_specs_accept_lists_ranges_and_full_width_separators() {
    assert_eq!(parse_page_spec("3").unwrap(), vec![3]);
    assert_eq!(parse_page_spec("1-4").unwrap(), vec![1, 2, 3, 4]);
    assert_eq!(parse_page_spec("7-8, 2，5").unwrap(), vec![2, 5, 7, 8]);
    assert_eq!(parse_page_spec("2,2,1").unwrap(), vec![1, 2]);
    assert!(parse_page_spec("0").is_err());
    assert!(parse_page_spec("5-3").is_err());
    assert!(parse_page_spec("abc").is_err());
    assert!(parse_page_spec(" , ").is_err());
}

#[test]
fn page_lists_compress_to_ranges() {
    assert_eq!(format_page_list(&[1, 2, 3, 5, 7, 8]), "1-3,5,7-8");
    assert_eq!(format_page_list(&[4]), "4");
}

#[test]
fn ocr_spaces_between_cjk_characters_are_removed_but_latin_spacing_kept() {
    assert_eq!(
        collapse_cjk_spaces("大 语 言 模 型 （ LLM ） 能 否 理 解 time series ？"),
        "大语言模型（ LLM ）能否理解 time series ？"
    );
    assert_eq!(
        collapse_cjk_spaces("plain English text"),
        "plain English text"
    );
}

fn sample_output() -> PdfPagesOutput {
    PdfPagesOutput {
        kind: OUTPUT_KIND.to_string(),
        file_path: "C:/papers/review.pdf".to_string(),
        page_count: Some(9),
        renderer: "the Windows PDF renderer".to_string(),
        dpi: 130,
        pages: vec![
            RenderedPdfPage {
                page: 1,
                media_type: "image/png".to_string(),
                bytes: 3,
                base64: "AAAA".to_string(),
                ocr_boxes: vec![],
                ocr_text: Some("审稿意见一".to_string()),
            },
            RenderedPdfPage {
                page: 2,
                media_type: "image/png".to_string(),
                bytes: 3,
                base64: "BBBB".to_string(),
                ocr_boxes: vec![],
                ocr_text: None,
            },
        ],
        ocr_engine: Some("Windows OCR".to_string()),
        warnings: vec!["example warning".to_string()],
        remaining_pages: Some("5-9".to_string()),
    }
}

#[test]
fn lift_moves_page_images_into_media_and_keeps_ocr_as_text() {
    let raw = serde_json::to_string(&sample_output()).unwrap();
    let lifted = lift_pdf_page_media(READ_PDF_PAGES_TOOL, ToolOutput::text(raw));
    assert_eq!(
        lifted.media,
        vec![
            ToolMedia::Image {
                media_type: "image/png".into(),
                data: "AAAA".into()
            },
            ToolMedia::Image {
                media_type: "image/png".into(),
                data: "BBBB".into()
            },
        ]
    );
    assert!(
        !lifted.text.contains("AAAA"),
        "base64 must not stay in the text channel"
    );
    assert!(lifted.text.contains("Rendered page(s) 1-2"));
    assert!(lifted.text.contains("(9 pages)"));
    assert!(lifted.text.contains("5-9"));
    assert!(lifted.text.contains("--- Page 1 OCR ---\n审稿意见一"));
    assert!(lifted.text.contains("Warning: example warning"));
    assert_eq!(lifted.evidence_text.as_deref(), Some(lifted.text.as_str()));

    // Lifting twice (desktop executor, then conversation runtime) is a no-op.
    let again = lift_pdf_page_media(READ_PDF_PAGES_TOOL, lifted.clone());
    assert_eq!(again, lifted);
}

#[test]
fn lift_ignores_other_tools_and_unrelated_json() {
    let raw = serde_json::to_string(&sample_output()).unwrap();
    let other = lift_pdf_page_media("read_file", ToolOutput::text(raw.clone()));
    assert_eq!(other.text, raw);
    assert!(other.media.is_empty());
    let unrelated = ToolOutput::text(r#"{"base64":"x"}"#);
    assert_eq!(
        lift_pdf_page_media(READ_PDF_PAGES_TOOL, unrelated.clone()),
        unrelated
    );
}

/// A two-page PDF with a line of Helvetica text on each page.
fn two_page_pdf() -> Vec<u8> {
    let page = |text: &str| format!("BT /F1 36 Tf 72 700 Td ({text}) Tj ET").into_bytes();
    let streams = [page("SomniQ page one"), page("SomniQ page two")];
    let mut objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 6 0 R >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 7 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ];
    for content in streams {
        let mut stream = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        stream.extend_from_slice(&content);
        stream.extend_from_slice(b"\nendstream");
        objects.push(stream);
    }
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        pdf.extend_from_slice(object);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let xref = pdf.len();
    pdf.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes(),
    );
    for offset in &offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            offsets.len() + 1
        )
        .as_bytes(),
    );
    pdf
}

/// Exercises the real built-in Windows renderer and OCR engine end to end.
#[cfg(windows)]
#[test]
fn windows_renders_requested_pages_to_png_with_ocr_text() {
    let dir = std::env::temp_dir().join(format!("somniq-pdf-render-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("两页 sample.pdf");
    std::fs::write(&path, two_page_pdf()).unwrap();

    let output = read_pdf_pages(
        &ReadPdfPagesInput {
            path: path.to_string_lossy().into_owned(),
            pages: Some("2-3".to_string()),
            dpi: Some(96),
            ocr: true,
            embedded: false,
            region: None,
        },
        &|| false,
    )
    .expect("render");
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(output.page_count, Some(2));
    assert_eq!(
        output.pages.len(),
        1,
        "page 3 does not exist: {:?}",
        output.warnings
    );
    let page = &output.pages[0];
    assert_eq!(page.page, 2);
    let png = BASE64_STANDARD.decode(&page.base64).unwrap();
    assert!(png.starts_with(b"\x89PNG"), "not a PNG");
    assert!(output
        .warnings
        .iter()
        .any(|warning| warning.contains("has 2 pages")));
    // OCR needs a language pack; when present it must read the page's text.
    if let Some(text) = &page.ocr_text {
        assert!(text.to_lowercase().contains("page two"), "{text}");
    }
}

#[test]
fn non_pdf_files_are_rejected_before_any_renderer_runs() {
    let dir = std::env::temp_dir().join(format!("somniq-pdf-render-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes.pdf");
    std::fs::write(&path, b"just text").unwrap();
    let error = ensure_pdf(&path).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    std::fs::write(&path, b"%PDF-1.7\n").unwrap();
    assert!(ensure_pdf(&path).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

fn office_fixture(path: &Path, parts: &[(&str, &[u8])]) {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for &(name, content) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn pptx_text_follows_slide_order_and_notes_and_ignores_unreferenced_media() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("答辩 中文.pptx");
    office_fixture(&path, &[
        ("[Content_Types].xml", b"<Types/>"),
        ("ppt/presentation.xml", br#"<p xmlns:r="urn:rel"><sldId id="257" r:id="b"/><sldId r:id="a"/></p>"#),
        ("ppt/_rels/presentation.xml.rels", br#"<Relationships><Relationship Id="a" Type="r/slide" Target="slides/slide1.xml"/><Relationship Id="b" Type="r/slide" Target="slides/slide2.xml"/></Relationships>"#),
        ("ppt/slides/slide1.xml", b"<p><t>last</t></p>"),
        ("ppt/slides/slide2.xml", r#"<p xmlns:r="urn:rel"><t>第一页</t><blip r:embed="pic"/><blip r:embed="pic"/></p>"#.as_bytes()),
        ("ppt/slides/_rels/slide2.xml.rels", br#"<Relationships><Relationship Type="r/notesSlide" Target="../notesSlides/notesSlide2.xml" Id="n"/><Relationship Type="r/image" Target="../media/a.png" Id="pic"/></Relationships>"#),
        ("ppt/notesSlides/notesSlide2.xml", b"<p><t>speaker</t></p>"),
        ("ppt/media/z.png", b"\x89PNG\r\n\x1a\nunused"),
        ("ppt/media/a.png", b"\x89PNG\r\n\x1a\nshown"),
    ]);
    let name = path.to_str().unwrap();
    let result = read_slides(name, None, Some(1)).unwrap();
    assert_eq!(result["totalSlides"], 2);
    assert_eq!(result["nextOffset"], 1);
    assert_eq!(
        result["file"]["content"],
        "--- Slide 1 ---\n第一页\nNotes: speaker\n"
    );
    let second = read_slides(name, Some(1), None).unwrap();
    assert_eq!(second["file"]["content"], "--- Slide 2 ---\nlast\n");
    assert!(second["nextOffset"].is_null());
    let input = serde_json::from_value(serde_json::json!({"path":name,"embedded":true})).unwrap();
    let output = read_pdf_pages(&input, &|| false).unwrap();
    assert_eq!(output.page_count, Some(1));
    assert_eq!(
        BASE64_STANDARD.decode(&output.pages[0].base64).unwrap(),
        b"\x89PNG\r\n\x1a\nshown"
    );
    assert!(pdf_pages_summary(&output).contains("not rendered pages"));
}

#[test]
fn word_images_are_bounded_and_external_relationships_never_render() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.docx");
    office_fixture(&path,&[
        ("[Content_Types].xml",b"<Types/>"),
        ("word/document.xml",br#"<p xmlns:r="urn:rel"><blip r:embed="external"/><blip r:embed="pic"/></p>"#),
        ("word/_rels/document.xml.rels",br#"<Relationships><Relationship Id="external" Type="r/image" TargetMode="External" Target="https://example.invalid/no"/><Relationship Id="pic" Type="r/image" Target="media/pic.jpg"/></Relationships>"#),
        ("word/media/pic.jpg", b"\xff\xd8\xffabc"),
    ]);
    let mut input: ReadPdfPagesInput =
        serde_json::from_value(serde_json::json!({"path":path,"embedded":true})).unwrap();
    let output = read_pdf_pages(&input, &|| false).unwrap();
    assert_eq!(output.pages.len(), 1);
    assert_eq!(output.pages[0].media_type, "image/jpeg");
    input.embedded = false;
    assert!(read_pdf_pages(&input, &|| false)
        .unwrap_err()
        .to_string()
        .contains("external_resource"));
    assert_eq!(
        read_pdf_pages(&input, &|| true).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    assert_eq!(
        ocr_image_file(&path, &|| true).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
}

#[test]
fn slides_cannot_trigger_automatic_conversion_of_embedded_objects() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("active.pptx");
    office_fixture(
        &path,
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("ppt/presentation.xml", b"<p/>"),
            ("ppt/embeddings/object.bin", b"object"),
        ],
    );
    let input = serde_json::from_value(serde_json::json!({"path":path})).unwrap();
    assert!(read_pdf_pages(&input, &|| false)
        .unwrap_err()
        .to_string()
        .contains("active_content"));
}

#[test]
fn region_reencodes_only_the_requested_pixels_and_rejects_invalid_coordinates() {
    let image = image::RgbImage::from_fn(10, 8, |x, _| {
        if x < 5 {
            image::Rgb([255, 0, 0])
        } else {
            image::Rgb([0, 0, 255])
        }
    });
    let mut buf = io::Cursor::new(Vec::new());
    image.write_to(&mut buf, image::ImageFormat::Png).unwrap();
    let output = crop_image(buf.get_ref(), [500, 250, 1000, 750]).unwrap();
    let decoded = image::load_from_memory(&output).unwrap().to_rgb8();
    assert_eq!(decoded.dimensions(), (5, 4));
    assert!(decoded.pixels().all(|pixel| pixel.0 == [0, 0, 255]));
    for region in [[1, 0, 1, 100], [0, 100, 1, 0], [0, 0, 1001, 100]] {
        let input =
            serde_json::from_value(serde_json::json!({"path":"missing.pdf","region":region}))
                .unwrap();
        assert_eq!(
            read_pdf_pages(&input, &|| false).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }
}

#[test]
#[ignore = "requires npm run build:ocr and a PDF renderer"]
fn offline_reader() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../desktop/src-tauri/resources/ocr")
        .canonicalize()
        .unwrap();
    let optional = tempfile::tempdir().unwrap();
    configure_bundled_ocr(dir, optional.path().to_owned());
    let engine = rapid::selected().unwrap();
    let path = optional.path().join("两页 sample.pdf");
    std::fs::write(&path, two_page_pdf()).unwrap();
    let input = ReadPdfPagesInput {
        path: path.to_string_lossy().into_owned(),
        pages: Some("1-2".into()),
        dpi: Some(120),
        ocr: true,
        embedded: false,
        region: None,
    };
    let output = read_pdf_pages(&input, &|| false).unwrap();
    assert!(
        !output
            .warnings
            .iter()
            .any(|w| w.contains("batch unavailable")),
        "{:?}",
        output.warnings
    );
    assert_eq!(output.pages.len(), 2);
    let first = output.pages[0].ocr_text.as_deref().unwrap();
    assert!(
        first.to_lowercase().replace(' ', "").contains("pageone"),
        "{first}"
    );
    let single = read_pdf_pages(
        &ReadPdfPagesInput {
            pages: Some("2".into()),
            ..input.clone()
        },
        &|| false,
    )
    .unwrap();
    assert_eq!(output.pages[1].ocr_text, single.pages[0].ocr_text);
    assert_eq!(output.pages[1].ocr_boxes, single.pages[0].ocr_boxes);
    assert_eq!(
        output.ocr_engine.as_deref(),
        Some("RapidOCRLite Tiny"),
        "{:?}",
        output.warnings
    );
    assert!(!output.pages[0].ocr_boxes.is_empty());
    assert!(pdf_pages_summary(&output).contains("confidence/1000"));
    let text = output.pages[1].ocr_text.as_deref().unwrap();
    assert!(
        text.to_lowercase().replace(' ', "").contains("pagetwo"),
        "{text}"
    );
    // Reuse the rendered page as a real image in both Office containers. A crop
    // bypasses the previous full-page cache entry without needing an Office suite.
    let png = BASE64_STANDARD.decode(&output.pages[1].base64).unwrap();
    let word = optional.path().join("report.docx");
    let slides = optional.path().join("slides.pptx");
    let blip = br#"<p xmlns:r="urn:rel"><blip r:embed="img"/></p>"#;
    office_fixture(&word, &[
        ("[Content_Types].xml", b"<Types/>"),
        ("word/document.xml", blip),
        ("word/_rels/document.xml.rels", br#"<Relationships><Relationship Id="img" Type="r/image" Target="media/p.png"/></Relationships>"#),
        ("word/media/p.png", &png),
    ]);
    office_fixture(&slides, &[
        ("[Content_Types].xml", b"<Types/>"),
        ("ppt/presentation.xml", br#"<p xmlns:r="urn:rel"><sldId r:id="a"/></p>"#),
        ("ppt/_rels/presentation.xml.rels", br#"<Relationships><Relationship Id="a" Type="r/slide" Target="slides/slide1.xml"/></Relationships>"#),
        ("ppt/slides/slide1.xml", blip),
        ("ppt/slides/_rels/slide1.xml.rels", br#"<Relationships><Relationship Id="img" Type="r/image" Target="../media/p.png"/></Relationships>"#),
        ("ppt/media/p.png", &png),
    ]);
    for (file, bottom) in [(word, 400), (slides, 500)] {
        let input = serde_json::from_value(serde_json::json!({
            "path":file, "embedded":true, "ocr":true, "region":[0, 0, 1000, bottom]
        }))
        .unwrap();
        let office = read_pdf_pages(&input, &|| false).unwrap();
        assert_eq!(office.ocr_engine.as_deref(), Some("RapidOCRLite Tiny"));
        let text = office.pages[0].ocr_text.as_deref().unwrap();
        assert!(
            text.to_lowercase().replace(' ', "").contains("pagetwo"),
            "{text}"
        );
    }
    if let Some(image) = std::env::var_os("SOMNIQ_TEST_OCR_IMAGE") {
        let image = PathBuf::from(image);
        let text = engine.read(&image, &|| false).unwrap().text;
        assert!(
            text.contains("12345.67") && text.contains("中文办公文档"),
            "{text}"
        );
        assert_eq!(ocr_image_file(&image, &|| false).unwrap(), text);
    }
    // Simulate an enabled but incomplete optional model in our private store.
    // Batch setup must fail, then the single-page path should still reach Tiny.
    std::fs::create_dir(optional.path().join("small")).unwrap();
    std::fs::write(optional.path().join("small/enabled"), b"1").unwrap();
    let fallback = read_pdf_pages(&input, &|| false).unwrap();
    assert!(fallback
        .warnings
        .iter()
        .any(|w| w.contains("batch unavailable")));
    assert_eq!(fallback.ocr_engine, output.ocr_engine);
    assert_eq!(fallback.pages.len(), output.pages.len());
    for (page, expected) in fallback.pages.iter().zip(&output.pages) {
        assert_eq!(page.ocr_text, expected.ocr_text);
        assert_eq!(page.ocr_boxes, expected.ocr_boxes);
    }
    assert_eq!(
        engine
            .read_many(&[&path, &path], &|| true)
            .unwrap_err()
            .kind(),
        io::ErrorKind::Interrupted
    );
    assert_eq!(
        engine.read(&path, &|| true).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
}

#[test]
fn xlsx_reader_returns_bounded_values_formulas_and_merges() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("报价表.xlsx");
    office_fixture(&path, &[
        ("[Content_Types].xml", b"<Types/>"),
        ("xl/workbook.xml", r#"<workbook xmlns:r="urn:rel"><sheets><sheet name="报价" r:id="s1"/><sheet name="隐藏" state="hidden" r:id="s2"/></sheets></workbook>"#.as_bytes()),
        ("xl/_rels/workbook.xml.rels", br#"<Relationships><Relationship Id="s1" Type="r/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="s2" Type="r/worksheet" Target="worksheets/sheet2.xml"/></Relationships>"#),
        ("xl/worksheets/sheet1.xml", r#"<worksheet><mergeCells><mergeCell ref="A1:B1"/></mergeCells><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>总价</t></is></c><c r="B1"><f>SUM(B2:B3)</f><v>36000</v></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>服务器</t></is></c><c r="B2"><v>12000</v></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>数量</t></is></c><c r="B3"><v>24000</v></c></row></sheetData></worksheet>"#.as_bytes()),
        ("xl/worksheets/sheet2.xml", b"<worksheet><sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c></row></sheetData></worksheet>"),
    ]);
    let output = read_workbook(
        path.to_str().unwrap(),
        Some("报价"),
        Some("A1:B3"),
        None,
        None,
    )
    .unwrap();
    assert_eq!(output["type"], "xlsx");
    assert_eq!(output["rows"].as_array().unwrap().len(), 3);
    assert_eq!(output["rows"][0]["cells"][1]["formula"], "SUM(B2:B3)");
    assert_eq!(output["rows"][0]["cells"][1]["value"], "36000");
    assert_eq!(output["mergedRanges"][0], "A1:B1");
    assert_eq!(output["sheets"].as_array().unwrap().len(), 2);
}
