use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use encoding_rs::{GB18030, GBK};
use flate2::{write::ZlibEncoder, Compression};

use super::{
    abort_large_write, append_file, append_write_chunk, begin_large_write,
    cleanup_stale_large_writes_at, collect_search_files_walk, commit_large_write, content_revision,
    display_path, edit_file, edit_file_with_context_expected, glob_search, grep_search,
    multi_edit_file, multi_edit_file_with_context_expected, read_file, read_file_with_images,
    read_grep_candidate, recover_pending_batch_writes_at, write_file,
    write_files_with_context_expected, BatchWriteJournal, BatchWriteJournalEntry,
    BatchWriteRequest, FileChange, FileRevisionConflictError, GrepSearchInput, MultiEditOperation,
    MultiEditValidationError, ReadFileResult, SearchBudget, BATCH_WRITE_JOURNAL_DIR_NAME,
    GREP_MAX_FILE_BYTES, MAX_READ_FILE_CONTENT_CHARS, MAX_READ_IMAGE_BYTES, READONLY_ROOTS_ENV,
};
use crate::FileMutationContext;

struct EnvGuard {
    key: &'static str,
    previous: Option<OsString>,
}

impl EnvGuard {
    fn unset(key: &'static str) -> Self {
        let previous = std::env::var_os(key);
        std::env::remove_var(key);
        Self { key, previous }
    }

    fn set(key: &'static str, value: impl AsRef<OsStr>) -> Self {
        let previous = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, previous }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.as_ref() {
            std::env::set_var(self.key, previous);
        } else {
            std::env::remove_var(self.key);
        }
    }
}

fn temp_path(name: &str) -> std::path::PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time should move forward")
        .as_nanos();
    std::env::temp_dir().join(format!("clawd-native-{name}-{unique}"))
}

fn zlib_bytes(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).expect("write compressed stream");
    encoder.finish().expect("finish compressed stream")
}

fn pdf_with_streams(streams: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut pdf = b"%PDF-1.4\n".to_vec();
    for (index, (dict_extra, data)) in streams.iter().enumerate() {
        pdf.extend_from_slice(
            format!(
                "{} 0 obj\n<< /Length {}{} >>\nstream\n",
                index + 1,
                data.len(),
                dict_extra
            )
            .as_bytes(),
        );
        pdf.extend_from_slice(data);
        pdf.extend_from_slice(b"\nendstream\nendobj\n");
    }
    pdf.extend_from_slice(b"%%EOF\n");
    pdf
}

/// Builds a PDF from whole object bodies, so a test can lay out the
/// resource → font → `/ToUnicode` chain that [`pdf_with_streams`] cannot express.
fn pdf_with_objects(objects: &[String]) -> Vec<u8> {
    let mut pdf = b"%PDF-1.4\n".to_vec();
    for (index, body) in objects.iter().enumerate() {
        pdf.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", index + 1).as_bytes());
    }
    pdf.extend_from_slice(b"%%EOF\n");
    pdf
}

fn pdf_stream_object(data: &str) -> String {
    format!("<< /Length {} >>\nstream\n{data}\nendstream", data.len())
}

#[test]
fn reads_and_writes_files() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("read-write.txt");
    let write_output = write_file(path.to_string_lossy().as_ref(), "one\ntwo\nthree")
        .expect("write should succeed");
    assert_eq!(write_output.kind, "create");
    assert!(matches!(
        write_output.changes.get(&write_output.file_path),
        Some(FileChange::Add { content }) if content == "one\ntwo\nthree"
    ));

    let read_output =
        read_file(path.to_string_lossy().as_ref(), Some(1), Some(1)).expect("read should succeed");
    assert_eq!(read_output.file.content, "two");
}

#[test]
fn reads_gbk_text_files() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("gbk.txt");
    let expected = "中文 research notes";
    let (bytes, _, had_errors) = GBK.encode(expected);
    assert!(!had_errors);
    std::fs::write(&path, bytes).expect("write GBK text");

    let output = read_file(path.to_string_lossy().as_ref(), None, None).expect("read GBK text");
    assert_eq!(output.file.content, expected);
}

#[test]
fn reads_gb18030_text_files() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("gb18030.txt");
    let expected = "𠀀 research notes";
    let (bytes, _, had_errors) = GB18030.encode(expected);
    assert!(!had_errors);
    std::fs::write(&path, bytes).expect("write GB18030 text");

    let output = read_file(path.to_string_lossy().as_ref(), None, None).expect("read GB18030 text");
    assert_eq!(output.file.content, expected);
}

#[test]
fn decode_process_text_falls_back_to_gbk_for_cp936_subprocess_output() {
    let expected = "中文 REPL 输出";
    let (bytes, _, had_errors) = GBK.encode(expected);
    assert!(!had_errors);
    assert_eq!(super::decode_process_text(&bytes), expected);
}

#[test]
fn decode_process_text_never_errors_on_arbitrary_bytes() {
    let garbage = [0xff_u8, 0xfe, 0x00, 0x01, 0x80, 0x81];
    // Must not panic; a lossy decode is an acceptable last resort for bytes
    // that are neither UTF-8 nor a recognized Windows codepage.
    let _ = super::decode_process_text(&garbage);
}

#[test]
fn rejects_binary_files_with_an_actionable_error() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("binary.txt");
    std::fs::write(&path, b"\0\x01\x02").expect("write binary content");

    let error = read_file(path.to_string_lossy().as_ref(), None, None)
        .expect_err("binary content should not be decoded as text");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("NUL bytes"));
}

#[test]
fn append_file_returns_summary_without_full_content() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("append.txt");
    write_file(path.to_string_lossy().as_ref(), "one\n").expect("initial write should succeed");

    let output = append_file(path.to_string_lossy().as_ref(), "two\nthree\n", false)
        .expect("append should succeed");

    assert_eq!(output.kind, "append");
    assert!(!output.created);
    assert_eq!(output.appended_chars, "two\nthree\n".chars().count());
    assert_eq!(output.total_lines, 3);
    assert_eq!(
        std::fs::read_to_string(&path).expect("read appended file"),
        "one\ntwo\nthree\n"
    );
}

#[test]
fn append_file_can_create_missing_file_when_allowed() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("append-create.txt");

    let missing_error = append_file(path.to_string_lossy().as_ref(), "first\n", false)
        .expect_err("missing append without create should fail");
    assert_eq!(missing_error.kind(), std::io::ErrorKind::NotFound);

    let output = append_file(path.to_string_lossy().as_ref(), "first\n", true)
        .expect("append should create file");
    assert!(output.created);
    assert_eq!(output.total_lines, 1);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "first\n");
}

#[test]
fn reads_large_file_with_line_window() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("large-window.txt");
    let content = (1..=6_000)
        .map(|line| format!("line-{line}"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&path, content).expect("large file should be written");

    let output = read_file(path.to_string_lossy().as_ref(), Some(4_999), Some(3))
        .expect("large file window should read");

    assert_eq!(output.file.content, "line-5000\nline-5001\nline-5002");
    assert_eq!(output.file.start_line, 5_000);
    assert_eq!(output.file.total_lines, 6_000);
    assert!(!output.file.truncated);
}

#[test]
fn streams_a_large_utf8_window_with_exact_revision_and_no_replacement_chars() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("streaming-large-utf8.txt");
    let content = (1..=30_000)
        .map(|line| format!("第{line}行：研究方法与证据约束"))
        .collect::<Vec<_>>()
        .join("\r\n");
    assert!(content.len() > super::STREAMING_TEXT_READ_THRESHOLD_BYTES as usize);
    std::fs::write(&path, content.as_bytes()).expect("write large UTF-8 file");

    let output = read_file(path.to_string_lossy().as_ref(), Some(19_999), Some(3))
        .expect("stream large file window");
    assert_eq!(
        output.file.content,
        "第20000行：研究方法与证据约束\n第20001行：研究方法与证据约束\n第20002行：研究方法与证据约束"
    );
    assert!(!output.file.content.contains('\u{fffd}'));
    assert_eq!(output.file.total_lines, 30_000);
    assert_eq!(output.file.total_chars, content.chars().count());
    assert_eq!(output.file.revision, content_revision(content.as_bytes()));
    assert!(!output.file.truncated);

    let from_offset_to_eof = read_file(path.to_string_lossy().as_ref(), Some(29_998), None)
        .expect("stream from offset to EOF");
    assert_eq!(
        from_offset_to_eof.file.content,
        "第29999行：研究方法与证据约束\n第30000行：研究方法与证据约束"
    );
    assert_eq!(from_offset_to_eof.file.num_lines, 2);
}

#[test]
fn streaming_preview_bounds_a_megabyte_single_line() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("streaming-single-line.json");
    let content = format!("{{\"text\":\"{}\"}}", "界".repeat(400_000));
    std::fs::write(&path, content.as_bytes()).expect("write large line");

    let output = read_file(path.to_string_lossy().as_ref(), None, Some(1))
        .expect("stream large single line");
    assert_eq!(output.file.total_lines, 1);
    assert_eq!(output.file.total_chars, content.chars().count());
    assert!(output.file.truncated);
    assert!(output.file.content.chars().count() <= MAX_READ_FILE_CONTENT_CHARS + 200);
    assert!(output.file.content.contains("line preview truncated"));
    assert_eq!(output.file.revision, content_revision(content.as_bytes()));
}

#[test]
fn implicit_read_of_long_markdown_returns_outline_preview() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("long-book-chapter.md");
    let mut lines = vec!["# Chapter 2".to_string()];
    for index in 1..=1_000 {
        if index == 500 {
            lines.push("## Section 2.3 Important Topic".to_string());
        } else {
            lines.push(format!("body line {index} {}", "x".repeat(80)));
        }
    }
    std::fs::write(&path, lines.join("\n")).expect("long markdown file should be written");

    let output = read_file(path.to_string_lossy().as_ref(), None, None)
        .expect("long markdown file should read as preview");

    assert!(output.file.truncated);
    assert_eq!(output.file.total_lines, 1_001);
    assert!(output
        .file
        .content
        .contains("[read_file long-file preview:"));
    assert!(output.file.content.contains("L1: # Chapter 2"));
    assert!(output
        .file
        .content
        .contains("L501: ## Section 2.3 Important Topic"));
    assert!(output.file.content.contains("[head: lines 1-120]"));
    assert!(output.file.content.contains("[tail: lines 962-1001]"));
    assert!(!output.file.content.contains("L300: body line 300"));
}

#[test]
fn repeated_implicit_reads_of_long_markdown_return_stable_preview() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("repeat-long-book-chapter.md");
    let mut lines = vec!["# Repeated Chapter".to_string()];
    for index in 1..=1_500 {
        if index % 300 == 0 {
            lines.push(format!("## Section {}", index / 300));
        } else {
            lines.push(format!("paragraph {index} {}", "x".repeat(90)));
        }
    }
    std::fs::write(&path, lines.join("\n")).expect("long markdown file should be written");

    let first = read_file(path.to_string_lossy().as_ref(), None, None)
        .expect("first implicit long read should return a preview");
    let second = read_file(path.to_string_lossy().as_ref(), None, None)
        .expect("second implicit long read should return a preview");
    let third = read_file(path.to_string_lossy().as_ref(), None, None)
        .expect("third implicit long read should return a preview");

    for output in [&first, &second, &third] {
        assert!(output.file.truncated);
        assert_eq!(output.file.total_lines, 1_501);
        assert!(output
            .file
            .content
            .contains("[read_file long-file preview:"));
        assert!(output.file.content.contains("L1: # Repeated Chapter"));
        assert!(output.file.content.contains("L301: ## Section 1"));
        assert!(output.file.content.chars().count() <= MAX_READ_FILE_CONTENT_CHARS);
        assert!(!output.file.content.contains("L200: paragraph 200"));
    }
    assert_eq!(first, second);
    assert_eq!(second, third);
}

#[test]
fn read_file_truncates_very_long_single_line() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("long-single-line.json");
    let content = "x".repeat(MAX_READ_FILE_CONTENT_CHARS + 128);
    std::fs::write(&path, &content).expect("long line file should be written");

    let output = read_file(path.to_string_lossy().as_ref(), None, Some(1))
        .expect("long single-line file should read with truncation");

    assert_eq!(output.file.total_lines, 1);
    assert_eq!(output.file.total_chars, MAX_READ_FILE_CONTENT_CHARS + 128);
    assert!(output.file.truncated);
    assert!(output.file.content.len() < content.len());
    assert!(output.file.content.contains("[read_file truncated:"));
}

#[test]
fn reads_pdf_text_from_flate_stream() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("paper").with_extension("pdf");
    let content_stream = b"BT /F1 12 Tf 72 720 Td (Hello PDF) Tj T* (Second line) Tj ET";
    let pdf = pdf_with_streams(&[(" /Filter /FlateDecode", zlib_bytes(content_stream))]);
    std::fs::write(&path, pdf).expect("pdf should be written");

    let output =
        read_file(path.to_string_lossy().as_ref(), None, None).expect("pdf read should succeed");

    assert_eq!(output.file.content, "Hello PDF\nSecond line");
}

#[test]
fn reads_pdf_text_with_to_unicode_cmap() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("unicode-paper").with_extension("pdf");
    let cmap = br#"
/CIDInit /ProcSet findresource begin
12 dict begin
begincmap
1 beginbfchar
<0001> <0041>
<0002> <0042>
<0003> <0020>
<0004> <03A9>
endbfchar
endcmap
CMapName currentdict /CMap defineresource pop
end
end
"#;
    let content_stream = b"BT /F1 12 Tf 72 720 Td <0001000200030004> Tj ET";
    let pdf = pdf_with_streams(&[("", cmap.to_vec()), ("", content_stream.to_vec())]);
    std::fs::write(&path, pdf).expect("pdf should be written");

    let output =
        read_file(path.to_string_lossy().as_ref(), None, None).expect("pdf read should succeed");

    assert_eq!(output.file.content, "AB \u{03A9}");
}

#[test]
fn reads_pdf_kerned_ascii_fragments_without_fusing_them_into_cjk() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("kerned-header").with_extension("pdf");
    // Kerning splits a running header into short even-length operands. Pairing
    // their bytes as UTF-16BE turns `ICLR` into `䥃䱒` and `2023` into `㈰㈳`,
    // which is how the venue line of every arXiv PDF was being destroyed.
    let content_stream =
        b"BT /F1 12 Tf 72 720 Td [(Published as a conference paper at )-20(ICLR)-15( )-15(2023)] TJ ET";
    let pdf = pdf_with_streams(&[("", content_stream.to_vec())]);
    std::fs::write(&path, pdf).expect("pdf should be written");

    let output =
        read_file(path.to_string_lossy().as_ref(), None, None).expect("pdf read should succeed");

    assert_eq!(
        output.file.content,
        "Published as a conference paper at ICLR 2023"
    );
}

#[test]
fn reads_pdf_bom_less_utf16be_text() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("utf16-body").with_extension("pdf");
    // The counterpart of the case above: genuine BOM-less UTF-16BE is almost
    // entirely `00 xx` units and must still decode through the pairing path.
    let content_stream = b"BT /F1 12 Tf 72 720 Td <00480065006C006C006F> Tj ET";
    let pdf = pdf_with_streams(&[("", content_stream.to_vec())]);
    std::fs::write(&path, pdf).expect("pdf should be written");

    let output =
        read_file(path.to_string_lossy().as_ref(), None, None).expect("pdf read should succeed");

    assert_eq!(output.file.content, "Hello");
}

#[test]
fn reads_pdf_text_through_the_font_its_own_to_unicode_map() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("two-font-paper").with_extension("pdf");
    // Two subset fonts assign different glyphs to the same code. Merging their
    // maps document-wide makes the later one win for both, which is how
    // `Mnemonics Training` was read back as `Mnemonics T∇aining`.
    let body_cmap = "begincmap\n1 beginbfchar\n<0041> <0072>\nendbfchar\nendcmap\n";
    let math_cmap = "begincmap\n1 beginbfchar\n<0041> <2207>\nendbfchar\nendcmap\n";
    let pdf = pdf_with_objects(&[
        pdf_stream_object(body_cmap),
        pdf_stream_object(math_cmap),
        "<< /Type /Font /BaseFont /BodyFont /ToUnicode 1 0 R >>".to_string(),
        "<< /Type /Font /BaseFont /MathFont /ToUnicode 2 0 R >>".to_string(),
        "<< /Type /Page /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents 6 0 R >>"
            .to_string(),
        pdf_stream_object("BT /F1 12 Tf 72 720 Td <0041> Tj /F2 12 Tf <0041> Tj ET"),
    ]);
    std::fs::write(&path, pdf).expect("pdf should be written");

    let output =
        read_file(path.to_string_lossy().as_ref(), None, None).expect("pdf read should succeed");

    assert_eq!(output.file.content, "r\u{2207}");
}

#[test]
fn reads_a_small_image_as_base64_instead_of_erroring() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("photo").with_extension("jpg");
    let bytes = b"\xFF\xD8\xFFnot a real jpeg but that's fine, read_file never decodes it";
    std::fs::write(&path, bytes).expect("image should be written");

    let result = read_file_with_images(path.to_string_lossy().as_ref(), None, None)
        .expect("image read should succeed instead of hitting the binary-file error");

    let ReadFileResult::Image(image) = result else {
        panic!("expected an image result, got {result:?}");
    };
    assert_eq!(image.kind, "image");
    assert_eq!(image.media_type, "image/jpeg");
    assert_eq!(image.bytes, bytes.len());
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    assert_eq!(STANDARD.decode(&image.base64).expect("valid base64"), bytes);
}

#[test]
fn rejects_an_oversized_image_with_a_clear_message_instead_of_inlining_it() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("huge-photo").with_extension("png");
    std::fs::write(&path, vec![0u8; MAX_READ_IMAGE_BYTES + 1])
        .expect("huge image should be written");

    let error = read_file_with_images(path.to_string_lossy().as_ref(), None, None)
        .expect_err("oversized image should be rejected, not truncated or panicking");

    assert!(error.to_string().contains("MB read_file limit"));
}

#[test]
fn read_file_with_images_still_delegates_plain_text_to_read_file() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("notes").with_extension("txt");
    std::fs::write(&path, "just some notes").expect("text file should be written");

    let result = read_file_with_images(path.to_string_lossy().as_ref(), None, None)
        .expect("text read should succeed");

    let ReadFileResult::Text(output) = result else {
        panic!("expected a text result, got {result:?}");
    };
    assert_eq!(output.file.content, "just some notes");
}

#[test]
fn edits_file_contents() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("edit.txt");
    write_file(path.to_string_lossy().as_ref(), "alpha beta alpha")
        .expect("initial write should succeed");
    let output = edit_file(path.to_string_lossy().as_ref(), "alpha", "omega", true)
        .expect("edit should succeed");
    assert!(output.replace_all);
}

#[test]
fn edit_file_reports_only_changed_patch_window() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("compact-patch.txt");
    write_file(
        path.to_string_lossy().as_ref(),
        "one\ntwo\nthree\nfour\nfive\nsix\n",
    )
    .expect("initial write should succeed");

    let output = edit_file(path.to_string_lossy().as_ref(), "three", "THREE", false)
        .expect("edit should succeed");

    assert_eq!(output.structured_patch.len(), 1);
    assert_eq!(output.structured_patch[0].old_start, 3);
    assert_eq!(output.structured_patch[0].old_lines, 1);
    assert_eq!(output.structured_patch[0].new_start, 3);
    assert_eq!(output.structured_patch[0].new_lines, 1);
    assert_eq!(output.structured_patch[0].lines, vec!["-three", "+THREE"]);
    assert!(matches!(
        output.changes.get(&output.file_path),
        Some(FileChange::Update { unified_diff, move_path: None })
            if unified_diff.contains("@@ -3 +3 @@")
                && unified_diff.contains("-three")
                && unified_diff.contains("+THREE")
    ));
}

#[test]
fn edit_file_serializes_a_compact_diff_and_bounded_context() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("compact-edit-output.txt");
    let original = (1..=1_000)
        .map(|line| format!("line {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    write_file(path.to_string_lossy().as_ref(), &original).expect("initial write");

    let output = edit_file(
        path.to_string_lossy().as_ref(),
        "line 500",
        "line five hundred",
        false,
    )
    .expect("edit should succeed");
    let serialized = serde_json::to_value(&output).expect("serialize output");

    assert!(serialized.get("originalFile").is_none());
    assert!(serialized.get("oldString").is_none());
    assert!(serialized.get("newString").is_none());
    assert!(serialized.get("structuredPatch").is_none());
    assert_eq!(serialized["replacements"], 1);
    assert_eq!(serialized["context"][0]["startLine"], 495);
    assert_eq!(serialized["context"][0]["endLine"], 505);
    let context = serialized["context"][0]["content"]
        .as_str()
        .expect("context text");
    assert!(context.contains("L500: line five hundred"));
    assert!(!context.contains("line 1\n"));
}

#[test]
fn multi_edit_validates_the_whole_batch_before_one_write() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("multi-edit.txt");
    write_file(path.to_string_lossy().as_ref(), "alpha\nbeta\ngamma\n").expect("initial write");

    let output = multi_edit_file(
        path.to_string_lossy().as_ref(),
        &[
            MultiEditOperation {
                old_string: "alpha".to_string(),
                new_string: "one".to_string(),
                replace_all: false,
            },
            MultiEditOperation {
                old_string: "beta".to_string(),
                new_string: "two".to_string(),
                replace_all: false,
            },
            MultiEditOperation {
                old_string: "one".to_string(),
                new_string: "ONE".to_string(),
                replace_all: false,
            },
        ],
    )
    .expect("batch edit should succeed");

    assert_eq!(output.edits_applied, 3);
    assert_eq!(output.replacements, 3);
    assert_eq!(
        std::fs::read_to_string(&path).expect("read edited file"),
        "ONE\ntwo\ngamma\n"
    );

    let before_failed_batch = std::fs::read_to_string(&path).expect("read before failure");
    let error = multi_edit_file(
        path.to_string_lossy().as_ref(),
        &[
            MultiEditOperation {
                old_string: "ONE".to_string(),
                new_string: "changed".to_string(),
                replace_all: false,
            },
            MultiEditOperation {
                old_string: "not present".to_string(),
                new_string: "never written".to_string(),
                replace_all: false,
            },
        ],
    )
    .expect_err("a later validation failure should reject the batch");

    assert!(error.to_string().contains("edit 2"));
    assert_eq!(
        std::fs::read_to_string(&path).expect("read unchanged file"),
        before_failed_batch
    );
}

#[test]
fn multi_edit_audit_failure_keeps_published_update_and_reports_the_failed_stage() {
    let _lock = crate::test_env_lock();
    let root = tempfile::tempdir().expect("temporary workspace");
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", root.path());
    let path = root.path().join("main.tex");
    let original = "old text\r\n";
    let updated = "new text\r\n";
    fs::write(&path, original).expect("seed source");
    let ledger_path = root
        .path()
        .join(".somniq/changes/audit-session/ledger.jsonl");
    // A directory at the append destination reliably rejects the audit write
    // on every platform, after the target replacement has already succeeded.
    fs::create_dir_all(&ledger_path).expect("block ledger append");
    let context = FileMutationContext {
        session_id: Some("audit-session".to_string()),
        tool_name: "multi_edit".to_string(),
        ..FileMutationContext::default()
    };
    let error = multi_edit_file_with_context_expected(
        path.to_str().expect("UTF-8 source path"),
        &[MultiEditOperation {
            old_string: "old text".to_string(),
            new_string: "new text".to_string(),
            replace_all: false,
        }],
        Some(&content_revision(original.as_bytes())),
        &context,
    )
    .expect_err("audit append must fail");

    assert_eq!(
        fs::read(&path).expect("read published source"),
        updated.as_bytes()
    );
    let report: serde_json::Value = serde_json::from_str(&error.to_string())
        .expect("audit failure must identify its stage and resulting source state");
    assert_eq!(report["code"], "multi_edit_audit_failed");
    assert_eq!(report["stage"], "audit");
    assert_eq!(
        report["filePath"],
        display_path(&crate::canonicalize(&path).unwrap())
    );
    assert_eq!(report["published"], true);
    assert_eq!(report["auditState"], "unconfirmed");
    assert_eq!(report["fileState"], "attempted_update");
    assert_eq!(
        report["currentRevision"],
        content_revision(updated.as_bytes())
    );
    assert!(report["auditError"]["message"]
        .as_str()
        .is_some_and(|message| !message.is_empty()));
}

#[test]
fn multi_edit_audit_failure_does_not_clobber_a_later_file_update() {
    let _lock = crate::test_env_lock();
    let root = tempfile::tempdir().expect("temporary workspace");
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", root.path());
    let path = root.path().join("main.tex");
    let original = "original text\n";
    let attempted = "attempted edit\n";
    fs::write(&path, attempted).expect("publish attempted edit");
    // The later writer may even publish non-UTF-8 bytes. The audit error must
    // describe their exact revision without replacing them with an old snapshot.
    let later = b"later external update \xff\n";
    fs::write(&path, later).expect("publish later external edit");

    let error = super::multi_edit_audit_failure(
        &path,
        original,
        attempted,
        std::io::Error::new(std::io::ErrorKind::PermissionDenied, "ledger append denied"),
    );

    assert_eq!(fs::read(&path).expect("read later bytes"), later);
    let report: serde_json::Value = serde_json::from_str(&error.to_string()).expect("audit report");
    assert_eq!(report["code"], "multi_edit_audit_failed");
    assert_eq!(report["published"], true);
    assert_eq!(report["auditState"], "unconfirmed");
    assert_eq!(report["fileState"], "changed_since_write");
    assert_eq!(report["currentRevision"], content_revision(later));
    assert_eq!(report["auditError"]["message"], "ledger append denied");
}

#[test]
fn multi_edit_rejects_lossy_unicode_without_touching_the_file() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("multi-edit-lossy-unicode.txt");
    write_file(path.to_string_lossy().as_ref(), "6.6 & 区域内与跨区划分\n").expect("initial write");

    let error = multi_edit_file(
        path.to_string_lossy().as_ref(),
        &[MultiEditOperation {
            old_string: "6.6 & 区域���与跨区划分".to_string(),
            new_string: "6.6 & 区域内和跨区划分".to_string(),
            replace_all: false,
        }],
    )
    .expect_err("lossy old_string should be rejected explicitly");
    let message = error.to_string();
    assert!(message.contains("edit 1"));
    assert!(message.contains("old_string"));
    assert!(message.contains("U+FFFD"));
    assert!(message.contains("No changes were written"));
    assert_eq!(
        std::fs::read_to_string(&path).expect("read unchanged file"),
        "6.6 & 区域内与跨区划分\n"
    );

    let error = multi_edit_file(
        path.to_string_lossy().as_ref(),
        &[MultiEditOperation {
            old_string: "区域内".to_string(),
            new_string: "区域���".to_string(),
            replace_all: false,
        }],
    )
    .expect_err("lossy new_string should be rejected before write");
    assert!(error.to_string().contains("new_string"));
    assert!(error.to_string().contains("U+FFFD"));
    assert_eq!(
        std::fs::read_to_string(&path).expect("read unchanged file"),
        "6.6 & 区域内与跨区划分\n"
    );
}

#[test]
fn multi_edit_reports_every_lossy_new_string_and_keeps_batch_atomic() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("multi-edit-aggregate-lossy.tex");
    let original = concat!(
        "\\begin{document}\n\\maketitle\n\\tableofcontents\n\n",
        "\\chapter{研究方法：问题形式化、证据约束与动态增强}\n",
        "其中，$V$ 是实体节点集合，$E\\subseteq V\\times\\mathcal{R}\\times V$ 是带方向的关系边集合。\n",
        "对查询 $p$，系统需要区分三类信息：\n",
        "其中 $\\mathcal{K}_{\\mathrm{opt}}(p)$ 是任务相关但可能未知的关系。\n",
    );
    write_file(path.to_string_lossy().as_ref(), original).expect("initial write");

    let error = multi_edit_file(
        path.to_string_lossy().as_ref(),
        &[
            MultiEditOperation {
                old_string: "\\tableofcontents\n\n\\chapter".to_string(),
                new_string: "\\tableofcontents\n\\setcounter{chapter}{1}\n\n\\chapter".to_string(),
                replace_all: false,
            },
            MultiEditOperation {
                old_string: "V\\times\\mathcal{R}\\times V".to_string(),
                new_string: "V\\times\\rho\\times V".to_string(),
                replace_all: false,
            },
            MultiEditOperation {
                old_string: "对查询 $p$，系统需要区分三类信息：".to_string(),
                new_string: "对��询 $p$，系统需要区分两类信息：".to_string(),
                replace_all: false,
            },
            MultiEditOperation {
                old_string: "是任务相关但可能未知的关系".to_string(),
                new_string: "是任务相关��可能未知的关系".to_string(),
                replace_all: false,
            },
        ],
    )
    .expect_err("both damaged new_string fields must be reported together");

    let report: MultiEditValidationError =
        serde_json::from_str(&error.to_string()).expect("structured validation error");
    assert!(report.atomic);
    assert_eq!(report.applied, 0);
    assert_eq!(report.total_edits, 4);
    assert_eq!(
        report
            .issues
            .iter()
            .map(|issue| (issue.edit_index, issue.field.as_str()))
            .collect::<Vec<_>>(),
        vec![(3, "new_string"), (4, "new_string")]
    );
    assert_eq!(report.parameter_valid_but_not_applied, vec![1, 2]);
    assert_eq!(
        std::fs::read_to_string(&path).expect("read unchanged file"),
        original
    );
}

#[test]
fn stale_revision_cannot_overwrite_a_newer_file() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("revision-conflict.txt");
    write_file(path.to_string_lossy().as_ref(), "alpha\n").expect("initial write");
    let stale_revision = read_file(path.to_string_lossy().as_ref(), None, None)
        .expect("read revision")
        .file
        .revision;
    std::fs::write(&path, "newer external content\n").expect("external update");

    let error = edit_file_with_context_expected(
        path.to_string_lossy().as_ref(),
        "alpha",
        "omega",
        false,
        Some(&stale_revision),
        &FileMutationContext::from_env("edit_file"),
    )
    .expect_err("stale edit must be rejected");
    let conflict: FileRevisionConflictError =
        serde_json::from_str(&error.to_string()).expect("structured revision conflict");
    assert_eq!(conflict.code, "revision_conflict");
    assert_eq!(conflict.expected_revision, stale_revision);
    assert_ne!(conflict.current_revision, conflict.expected_revision);
    assert_eq!(
        std::fs::read_to_string(&path).expect("read current file"),
        "newer external content\n"
    );
}

#[test]
fn staged_large_write_is_invisible_until_one_atomic_commit() {
    let _lock = crate::test_env_lock();
    let root = temp_path("staged-large-write");
    std::fs::create_dir_all(&root).expect("workspace root");
    let _env = EnvGuard::set("ARIS_WORKSPACE_ROOT", &root);
    let context = FileMutationContext {
        session_id: Some("stage-test".to_string()),
        tool_name: "begin_large_write".to_string(),
        ..FileMutationContext::default()
    };
    let target = root.join("papers").join("chapter.tex");
    let begun =
        begin_large_write("papers/chapter.tex", "absent", &context).expect("begin staged write");
    let first = append_write_chunk(&begun.write_id, 0, "第一段：研究方法。\n", &context)
        .expect("first chunk");
    assert!(!first.already_accepted);
    let retried = append_write_chunk(&begun.write_id, 0, "第一段：研究方法。\n", &context)
        .expect("idempotent retry");
    assert!(retried.already_accepted);
    append_write_chunk(&begun.write_id, 1, "第二段：实验结果。\n", &context).expect("second chunk");
    assert!(
        !target.exists(),
        "destination must remain untouched before commit"
    );

    let committed = commit_large_write(&begun.write_id, &context).expect("commit staged write");
    assert_eq!(committed.kind, "create");
    assert!(committed.change_id.is_some());
    assert_eq!(
        std::fs::read_to_string(&target).expect("read committed file"),
        "第一段：研究方法。\n第二段：实验结果。\n"
    );
}

#[test]
fn staged_commit_rechecks_revision_and_preserves_newer_content() {
    let _lock = crate::test_env_lock();
    let root = temp_path("staged-revision-conflict");
    std::fs::create_dir_all(&root).expect("workspace root");
    let _env = EnvGuard::set("ARIS_WORKSPACE_ROOT", &root);
    write_file("report.md", "base\n").expect("base file");
    let revision = read_file("report.md", None, None)
        .expect("read base")
        .file
        .revision;
    let context = FileMutationContext {
        session_id: Some("stage-conflict".to_string()),
        tool_name: "begin_large_write".to_string(),
        ..FileMutationContext::default()
    };
    let begun = begin_large_write("report.md", &revision, &context).expect("begin");
    append_write_chunk(&begun.write_id, 0, "staged replacement\n", &context).expect("append chunk");
    std::fs::write(root.join("report.md"), "newer\n").expect("concurrent update");

    let error = commit_large_write(&begun.write_id, &context)
        .expect_err("commit must reject stale revision");
    assert!(error.to_string().contains("revision_conflict"));
    assert_eq!(
        std::fs::read_to_string(root.join("report.md")).expect("read current"),
        "newer\n"
    );
    assert!(
        abort_large_write(&begun.write_id, &context)
            .expect("abort staged write")
            .aborted
    );
}

#[test]
fn stale_open_staged_write_is_cleaned_without_touching_destination() {
    let _guard = crate::test_env_lock();
    let root = temp_path("staged-cleanup");
    fs::create_dir_all(&root).expect("create root");
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", &root);
    let original = std::env::current_dir().expect("cwd");
    std::env::set_current_dir(&root).expect("set cwd");
    let context = FileMutationContext {
        session_id: Some("cleanup-session".to_string()),
        tool_name: "begin_large_write".to_string(),
        ..FileMutationContext::default()
    };
    let begun = begin_large_write("draft.md", "absent", &context).expect("begin");
    append_write_chunk(&begun.write_id, 0, "partial", &context).expect("append");

    let stage_root = crate::somniq_project_tmp_dir(&root).join("file-writes");
    let metadata_path = stage_root.join(format!("{}.json", begun.write_id));
    let part_path = stage_root.join(format!("{}.part", begun.write_id));
    let mut metadata: serde_json::Value =
        serde_json::from_slice(&fs::read(&metadata_path).expect("metadata")).expect("json");
    metadata["lastActivityEpochSecs"] = serde_json::json!(1);
    fs::write(&metadata_path, serde_json::to_vec(&metadata).unwrap()).expect("age metadata");

    let report = cleanup_stale_large_writes_at(&root, Duration::from_secs(1)).expect("cleanup");
    assert_eq!(report.removed, 1);
    assert!(!metadata_path.exists());
    assert!(!part_path.exists());
    assert!(!root.join("draft.md").exists());

    std::env::set_current_dir(original).expect("restore cwd");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn batch_write_audits_sources_whose_lock_stripes_collide_with_the_ledger() {
    let _guard = crate::test_env_lock();
    let root = tempfile::tempdir().expect("temporary workspace");
    let canonical_root = crate::canonicalize(root.path()).expect("canonical workspace");
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", &canonical_root);
    let ledger = canonical_root.join(".somniq/changes/batch-collision/ledger.jsonl");
    let colliding = (0..20_000)
        .map(|index| canonical_root.join(format!("collision-{index}.txt")))
        .filter(|path| crate::atomic_file::path_locks_collide(path, &ledger))
        .take(2)
        .collect::<Vec<_>>();
    assert_eq!(
        colliding.len(),
        2,
        "construct both source/ledger collisions"
    );
    fs::write(&colliding[0], "old first\n").expect("seed existing source");
    let context = FileMutationContext {
        session_id: Some("batch-collision".to_string()),
        tool_name: "write_files".to_string(),
        ..FileMutationContext::default()
    };
    // This regression must only run after releasing source locks around the
    // audit phase; the former nested stripe acquisition would deadlock here.
    let output = write_files_with_context_expected(
        &[
            BatchWriteRequest {
                path: display_path(&colliding[0]),
                content: "new first\n".to_string(),
                expected_revision: content_revision(b"old first\n"),
            },
            BatchWriteRequest {
                path: display_path(&colliding[1]),
                content: "new second\n".to_string(),
                expected_revision: "absent".to_string(),
            },
        ],
        &context,
    )
    .expect("colliding source/ledger stripes must not deadlock auditing");
    assert_eq!(output.files.len(), 2);
    assert!(output.files.iter().all(|file| file.change_id.is_some()));
    assert_eq!(fs::read_to_string(&colliding[0]).unwrap(), "new first\n");
    assert_eq!(fs::read_to_string(&colliding[1]).unwrap(), "new second\n");
    assert_eq!(fs::read_to_string(&ledger).unwrap().lines().count(), 2);
    assert_eq!(
        recover_pending_batch_writes_at(&canonical_root)
            .unwrap()
            .scanned,
        0
    );
}

#[test]
fn batch_write_audit_failure_keeps_all_published_files_without_a_recovery_journal() {
    let _guard = crate::test_env_lock();
    let root = tempfile::tempdir().expect("temporary workspace");
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", root.path());
    let first = root.path().join("first.txt");
    let second = root.path().join("second.txt");
    fs::write(&first, "original\n").expect("seed source");
    fs::create_dir_all(root.path().join(".somniq/changes/batch-audit/ledger.jsonl"))
        .expect("block audit append");
    let error = write_files_with_context_expected(
        &[
            BatchWriteRequest {
                path: display_path(&first),
                content: "updated\n".to_string(),
                expected_revision: content_revision(b"original\n"),
            },
            BatchWriteRequest {
                path: display_path(&second),
                content: "created\n".to_string(),
                expected_revision: "absent".to_string(),
            },
        ],
        &FileMutationContext {
            session_id: Some("batch-audit".to_string()),
            tool_name: "write_files".to_string(),
            ..FileMutationContext::default()
        },
    )
    .expect_err("audit must fail after all source publications");
    let report: serde_json::Value =
        serde_json::from_str(&error.to_string()).expect("batch diagnostic");
    assert_eq!(report["code"], "batch_write_audit_failed");
    assert_eq!(report["published"], 2);
    assert_eq!(report["audited"], 0);
    assert_eq!(report["auditState"], "unconfirmed");
    assert_eq!(report["journalState"], "removed");
    assert_eq!(fs::read_to_string(&first).unwrap(), "updated\n");
    assert_eq!(fs::read_to_string(&second).unwrap(), "created\n");
    assert_eq!(
        recover_pending_batch_writes_at(root.path())
            .unwrap()
            .scanned,
        0
    );
    assert_eq!(fs::read_to_string(&first).unwrap(), "updated\n");
    assert_eq!(fs::read_to_string(&second).unwrap(), "created\n");
}

#[cfg(windows)]
#[test]
fn batch_write_preserves_external_saves_during_a_locked_publication_and_rollback() {
    use std::os::windows::fs::OpenOptionsExt;

    let _guard = crate::test_env_lock();
    let root = tempfile::tempdir().expect("temporary workspace");
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", root.path());
    let first_dir = root.path().join("first");
    let second_dir = root.path().join("second");
    fs::create_dir_all(&first_dir).expect("first source directory");
    fs::create_dir_all(&second_dir).expect("second source directory");
    let first = first_dir.join("main.tex");
    let second = second_dir.join("main.tex");
    fs::write(&first, "old first\n").expect("seed first");
    fs::write(&second, "old second\n").expect("seed second");
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2) // readers and external saves allowed, DELETE denied
        .open(&second)
        .expect("block only second source replacement");
    let requests = vec![
        BatchWriteRequest {
            path: display_path(&first),
            content: "batch first\n".to_string(),
            expected_revision: content_revision(b"old first\n"),
        },
        BatchWriteRequest {
            path: display_path(&second),
            content: "batch second\n".to_string(),
            expected_revision: content_revision(b"old second\n"),
        },
    ];
    let writer = std::thread::spawn(move || {
        write_files_with_context_expected(
            &requests,
            &FileMutationContext {
                session_id: Some("batch-external-save".to_string()),
                tool_name: "write_files".to_string(),
                ..FileMutationContext::default()
            },
        )
    });

    // A sibling temporary in the separate second directory means preflight and
    // the first publication completed; the second publish is now blocked by held.
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let observed_second_temporary = loop {
        let has_temporary = fs::read_dir(&second_dir)
            .expect("list second source directory")
            .filter_map(Result::ok)
            .any(|entry| entry.path() != second);
        if has_temporary {
            break true;
        }
        if std::time::Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let first_published = fs::read(&first).expect("read first publication");
    if observed_second_temporary {
        fs::write(&first, "later first\n").expect("external save of published first");
        fs::write(&second, "later second\n").expect("external save while second is locked");
    }
    // Keep replacement blocked until the retry has observed the external save.
    // Dropping held first lets a check of the old bytes race with the rename.
    let result = writer.join().expect("batch writer thread");
    drop(held);
    assert!(
        observed_second_temporary,
        "observe second publication before external saves"
    );
    assert_eq!(first_published, b"batch first\n");
    let error = result.expect_err("second revision drift must reject the batch");
    assert!(error.to_string().contains("revision_conflict"), "{error}");
    assert!(error.to_string().contains("rollback errors"), "{error}");
    assert_eq!(fs::read_to_string(&first).unwrap(), "later first\n");
    assert_eq!(fs::read_to_string(&second).unwrap(), "later second\n");
    let recovery = recover_pending_batch_writes_at(root.path()).expect("inspect pending journal");
    assert_eq!(recovery.scanned, 1);
    assert_eq!(recovery.conflicts, 1);
    assert_eq!(recovery.recovered, 0);
    assert!(recovery.errors.is_empty());
    assert_eq!(fs::read_to_string(&first).unwrap(), "later first\n");
    assert_eq!(fs::read_to_string(&second).unwrap(), "later second\n");
    let journal_root =
        crate::somniq_project_tmp_dir(root.path()).join(BATCH_WRITE_JOURNAL_DIR_NAME);
    assert_eq!(fs::read_dir(journal_root).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&first_dir).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&second_dir).unwrap().count(), 1);
}

#[test]
fn interrupted_batch_journal_rolls_back_only_recorded_after_revisions() {
    let _guard = crate::test_env_lock();
    let root = temp_path("batch-journal-recovery");
    fs::create_dir_all(&root).expect("create root");
    let first = root.join("first.txt");
    let second = root.join("second.txt");
    fs::write(&first, "new first\n").expect("published first");
    fs::write(&second, "old second\n").expect("unpublished second");
    let journal_root = crate::somniq_project_tmp_dir(&root).join(BATCH_WRITE_JOURNAL_DIR_NAME);
    fs::create_dir_all(&journal_root).expect("journal root");
    let journal = BatchWriteJournal {
        version: 1,
        batch_id: "bat_test".to_string(),
        entries: vec![
            BatchWriteJournalEntry {
                path: display_path(&first),
                original: Some("old first\n".to_string()),
                before_revision: content_revision(b"old first\n"),
                after_revision: content_revision(b"new first\n"),
            },
            BatchWriteJournalEntry {
                path: display_path(&second),
                original: Some("old second\n".to_string()),
                before_revision: content_revision(b"old second\n"),
                after_revision: content_revision(b"new second\n"),
            },
        ],
    };
    fs::write(
        journal_root.join("bat_test.json"),
        serde_json::to_vec(&journal).unwrap(),
    )
    .expect("journal");

    let report = recover_pending_batch_writes_at(&root).expect("recover");
    assert_eq!(report.recovered, 1);
    assert_eq!(fs::read_to_string(first).unwrap(), "old first\n");
    assert_eq!(fs::read_to_string(second).unwrap(), "old second\n");
    assert!(!journal_root.join("bat_test.json").exists());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn edit_file_reports_the_first_drifted_line_in_a_long_block() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("edit-block-drift.txt");
    write_file(
        path.to_string_lossy().as_ref(),
        "\\caption{Chapter 6：章节引言}\n\\toprule\n6.1 & actual current row\n\\end{longtable}\n",
    )
    .expect("initial write");

    let error = edit_file(
        path.to_string_lossy().as_ref(),
        "\\caption{Chapter 6：章节引言}\n\\toprule\n6.1 & stale expected row\n\\end{longtable}",
        "replacement",
        false,
    )
    .expect_err("drifted block should fail with line diagnostics");
    let message = error.to_string();
    assert!(message.contains("starts at file line 1"));
    assert!(message.contains("first differs at file line 3"));
    assert!(message.contains("expected `6.1 & stale expected row`"));
    assert!(message.contains("found `6.1 & actual current row`"));
    assert!(message.contains("shorter unique replacements"));
}

#[test]
fn edit_file_can_repair_a_replacement_character_that_is_really_in_the_file() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("edit-existing-replacement-char.txt");
    write_file(path.to_string_lossy().as_ref(), "bad � text\n").expect("initial write");

    edit_file(path.to_string_lossy().as_ref(), "�", "decoded", false)
        .expect("an existing replacement character should remain repairable");
    assert_eq!(
        std::fs::read_to_string(&path).expect("read repaired file"),
        "bad decoded text\n"
    );
}

#[test]
fn globs_and_greps_directory() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let dir = temp_path("search-dir");
    std::fs::create_dir_all(&dir).expect("directory should be created");
    let file = dir.join("demo.rs");
    write_file(
        file.to_string_lossy().as_ref(),
        "fn main() {\n println!(\"hello\");\n}\n",
    )
    .expect("file write should succeed");

    let globbed =
        glob_search("**/*.rs", Some(dir.to_string_lossy().as_ref())).expect("glob should succeed");
    assert_eq!(globbed.num_files, 1);

    let grep_output = grep_search(&GrepSearchInput {
        pattern: String::from("hello"),
        path: Some(dir.to_string_lossy().into_owned()),
        glob: Some(String::from("**/*.rs")),
        output_mode: Some(String::from("content")),
        before: None,
        after: None,
        context_short: None,
        context: None,
        line_numbers: Some(true),
        case_insensitive: Some(false),
        file_type: None,
        head_limit: Some(10),
        offset: Some(0),
        multiline: Some(false),
    })
    .expect("grep should succeed");
    assert!(grep_output.content.unwrap_or_default().contains("hello"));
}

#[test]
fn glob_and_grep_fast_paths_respect_gitignore() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let dir = temp_path("search-gitignore");
    std::fs::create_dir_all(dir.join("src")).expect("src dir");
    std::fs::create_dir_all(dir.join("ignored")).expect("ignored dir");
    std::fs::write(dir.join(".gitignore"), "ignored/\n").expect("gitignore");
    std::fs::write(dir.join("src").join("lib.rs"), "fn visible() {}\n").expect("visible file");
    std::fs::write(dir.join("ignored").join("skip.rs"), "fn hidden() {}\n").expect("ignored file");

    let init = Command::new("git")
        .arg("init")
        .arg("--quiet")
        .current_dir(&dir)
        .status();
    if !init.is_ok_and(|status| status.success()) {
        std::fs::remove_dir_all(dir).expect("cleanup temp dir");
        return;
    }

    let globbed =
        glob_search("**/*.rs", Some(dir.to_string_lossy().as_ref())).expect("glob should succeed");
    assert_eq!(globbed.num_files, 1);
    assert!(globbed.filenames[0].ends_with("src/lib.rs"));

    let grep_output = grep_search(&GrepSearchInput {
        pattern: String::from("fn "),
        path: Some(dir.to_string_lossy().into_owned()),
        glob: Some(String::from("**/*.rs")),
        output_mode: Some(String::from("files_with_matches")),
        before: None,
        after: None,
        context_short: None,
        context: None,
        line_numbers: Some(true),
        case_insensitive: Some(false),
        file_type: None,
        head_limit: None,
        offset: None,
        multiline: Some(false),
    })
    .expect("grep should succeed");
    assert_eq!(grep_output.num_files, 1);
    assert!(grep_output.filenames[0].ends_with("src/lib.rs"));

    std::fs::remove_dir_all(dir).expect("cleanup temp dir");
}

fn no_stop() -> SearchBudget<'static> {
    SearchBudget {
        started: std::time::Instant::now(),
        should_cancel: &|| false,
    }
}

#[test]
fn grep_walk_skips_dependency_folders_below_the_root_only() {
    let dir = temp_path("grep-walk-skip");
    std::fs::create_dir_all(dir.join("src")).expect("src dir");
    std::fs::create_dir_all(dir.join("node_modules").join("pkg")).expect("node_modules dir");
    std::fs::create_dir_all(dir.join("__pycache__")).expect("pycache dir");
    std::fs::write(dir.join("src").join("a.txt"), "needle\n").expect("source file");
    std::fs::write(
        dir.join("node_modules").join("pkg").join("b.txt"),
        "needle\n",
    )
    .expect("dep");
    std::fs::write(dir.join("__pycache__").join("c.txt"), "needle\n").expect("cache");

    let files = collect_search_files_walk(&dir, &no_stop(), None).0;
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].ends_with("src/a.txt") || files[0].ends_with("src\\a.txt"));

    // Searching inside a skipped folder on purpose still works.
    let inside = collect_search_files_walk(&dir.join("node_modules"), &no_stop(), None).0;
    assert_eq!(inside.len(), 1, "{inside:?}");

    std::fs::remove_dir_all(dir).expect("cleanup temp dir");
}

#[test]
fn grep_candidates_skip_binary_and_oversized_files_without_reading_them_whole() {
    let dir = temp_path("grep-candidates");
    std::fs::create_dir_all(&dir).expect("dir");
    let text = dir.join("notes.md");
    std::fs::write(&text, "plain text\n").expect("text");
    let binary = dir.join("blob.bin");
    std::fs::write(&binary, b"PK\x03\x04\x00\x00needle").expect("binary");
    let large = dir.join("train.parquet");
    std::fs::File::create(&large)
        .and_then(|file| file.set_len(GREP_MAX_FILE_BYTES + 1))
        .expect("large file");

    let mut skipped_large = 0;
    assert_eq!(
        read_grep_candidate(&text, &mut skipped_large).as_deref(),
        Some("plain text\n")
    );
    assert_eq!(read_grep_candidate(&binary, &mut skipped_large), None);
    assert_eq!(
        skipped_large, 0,
        "binary files are not counted as oversized"
    );
    assert_eq!(read_grep_candidate(&large, &mut skipped_large), None);
    assert_eq!(skipped_large, 1);

    std::fs::remove_dir_all(dir).expect("cleanup temp dir");
}

#[test]
fn grep_reports_oversized_files_it_skipped_and_stops_at_head_limit() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let dir = temp_path("grep-note");
    std::fs::create_dir_all(&dir).expect("dir");
    for index in 0..5 {
        std::fs::write(dir.join(format!("f{index}.txt")), "needle\n").expect("match file");
    }
    std::fs::File::create(dir.join("huge.log"))
        .and_then(|file| file.set_len(GREP_MAX_FILE_BYTES + 1))
        .expect("large file");

    let input = |head_limit| GrepSearchInput {
        pattern: String::from("needle"),
        path: Some(dir.to_string_lossy().into_owned()),
        glob: None,
        output_mode: Some(String::from("files_with_matches")),
        before: None,
        after: None,
        context_short: None,
        context: None,
        line_numbers: None,
        case_insensitive: None,
        file_type: None,
        head_limit,
        offset: None,
        multiline: None,
    };

    let all = grep_search(&input(None)).expect("grep");
    assert_eq!(all.num_files, 5);
    assert_eq!(all.applied_limit, None);
    let note = all.note.expect("oversized file is reported");
    assert!(
        note.contains("Skipped 1 file(s) larger than 16 MiB"),
        "{note}"
    );

    let limited = grep_search(&input(Some(2))).expect("grep");
    assert_eq!(limited.num_files, 2);
    assert_eq!(limited.applied_limit, Some(2), "truncation stays visible");

    std::fs::remove_dir_all(dir).expect("cleanup temp dir");
}

#[test]
fn workspace_root_allows_relative_paths_inside_root() {
    let _lock = crate::test_env_lock();
    let root = temp_path("workspace-root");
    std::fs::create_dir_all(&root).expect("workspace should be created");
    let _env = EnvGuard::set("ARIS_WORKSPACE_ROOT", &root);

    write_file("notes/demo.txt", "inside").expect("write inside workspace should succeed");
    let output =
        read_file("notes/demo.txt", None, None).expect("read inside workspace should succeed");

    assert_eq!(output.file.content, "inside");
    let canonical_root = display_path(&root.canonicalize().unwrap());
    assert!(output.file.file_path.starts_with(&canonical_root));
}

#[test]
fn workspace_root_blocks_absolute_reads_outside_root() {
    let _lock = crate::test_env_lock();
    let root = temp_path("workspace-root");
    let outside = temp_path("outside.txt");
    std::fs::create_dir_all(&root).expect("workspace should be created");
    std::fs::write(&outside, "outside").expect("outside file should be created");
    let _env = EnvGuard::set("ARIS_WORKSPACE_ROOT", &root);

    let err = read_file(outside.to_string_lossy().as_ref(), None, None)
        .expect_err("outside read should be blocked");

    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
}

#[test]
fn workspace_root_allows_readonly_root_reads_but_not_writes() {
    let _lock = crate::test_env_lock();
    let root = temp_path("workspace-root");
    let readonly = temp_path("readonly-root");
    let helper = readonly.join("skills").join("demo").join("helper.py");
    std::fs::create_dir_all(&root).expect("workspace should be created");
    std::fs::create_dir_all(helper.parent().unwrap()).expect("readonly helper dir");
    std::fs::write(&helper, "print('ok')").expect("helper should be created");
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", &root);
    let _readonly = EnvGuard::set(READONLY_ROOTS_ENV, readonly.join("skills"));

    let output = read_file(helper.to_string_lossy().as_ref(), None, None)
        .expect("readonly root read should succeed");
    assert_eq!(output.file.content, "print('ok')");

    let err = write_file(helper.to_string_lossy().as_ref(), "print('edit')")
        .expect_err("readonly root write should be blocked");
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
}

#[test]
fn workspace_root_blocks_parent_traversal_writes() {
    let _lock = crate::test_env_lock();
    let root = temp_path("workspace-root");
    std::fs::create_dir_all(&root).expect("workspace should be created");
    let _env = EnvGuard::set("ARIS_WORKSPACE_ROOT", &root);

    let err = write_file("../outside.txt", "outside")
        .expect_err("parent traversal write should be blocked");

    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
}

#[test]
fn workspace_root_blocks_absolute_globs_outside_root() {
    let _lock = crate::test_env_lock();
    let root = temp_path("workspace-root");
    let outside = temp_path("outside-dir");
    std::fs::create_dir_all(&root).expect("workspace should be created");
    std::fs::create_dir_all(&outside).expect("outside dir should be created");
    std::fs::write(outside.join("secret.rs"), "fn main() {}")
        .expect("outside file should be created");
    let _env = EnvGuard::set("ARIS_WORKSPACE_ROOT", &root);

    let err = glob_search(&format!("{}/*.rs", outside.display()), None)
        .expect_err("outside glob should be blocked");

    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
}

#[test]
fn workspace_root_allows_glob_from_readonly_root_ancestor() {
    let _lock = crate::test_env_lock();
    let root = temp_path("workspace-root");
    let config_root = temp_path("aris-config");
    let skills_root = config_root.join("skills");
    let script = skills_root
        .join("scopus-search")
        .join("scripts")
        .join("scopus_search.py");
    std::fs::create_dir_all(&root).expect("workspace should be created");
    std::fs::create_dir_all(script.parent().unwrap()).expect("script dir");
    std::fs::write(&script, "print('ok')").expect("script should be created");
    std::fs::write(config_root.join("config.json"), "{\"secret\":true}")
        .expect("config file should be created");
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", &root);
    let _readonly = EnvGuard::set(READONLY_ROOTS_ENV, &skills_root);

    let globbed = glob_search(
        "**/scopus_search.py",
        Some(config_root.to_string_lossy().as_ref()),
    )
    .expect("glob from readonly ancestor should succeed");

    assert_eq!(globbed.num_files, 1);
    assert!(globbed.filenames[0].ends_with("skills/scopus-search/scripts/scopus_search.py"));
}

fn assert_uniform_crlf(text: &str) {
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count();
    assert_eq!(crlf, lf, "file should contain no bare LF endings: {text:?}");
}

#[test]
fn edit_file_matches_lf_old_string_in_crlf_file() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("edit-crlf.css");
    std::fs::write(
        &path,
        b".a {\r\n  color: red;\r\n}\r\n\r\n.b {\r\n  color: blue;\r\n}\r\n",
    )
    .expect("write CRLF file");

    edit_file(
        path.to_string_lossy().as_ref(),
        ".a {\n  color: red;\n}",
        ".a {\n  color: green;\n}",
        false,
    )
    .expect("LF old_string should match the CRLF file");

    let text = std::fs::read_to_string(&path).expect("read back");
    assert!(text.contains(".a {\r\n  color: green;\r\n}"));
    assert!(text.contains(".b {\r\n  color: blue;\r\n}"));
    assert_uniform_crlf(&text);
}

#[test]
fn edit_file_converts_multiline_new_string_to_region_eol() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("edit-crlf-island.txt");
    std::fs::write(&path, b"alpha\r\nbeta\r\ngamma\r\n").expect("write CRLF file");

    edit_file(
        path.to_string_lossy().as_ref(),
        "beta",
        "beta\nbeta-extra",
        false,
    )
    .expect("single-line anchor should still match");

    let text = std::fs::read_to_string(&path).expect("read back");
    assert_eq!(text, "alpha\r\nbeta\r\nbeta-extra\r\ngamma\r\n");
    assert_uniform_crlf(&text);
}

#[test]
fn edit_file_keeps_lf_island_style_in_mixed_file() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("edit-mixed.txt");
    std::fs::write(
        &path,
        b"one\r\ntwo\r\nisland-a\nisland-b\nisland-c\nthree\r\n",
    )
    .expect("write mixed file");

    edit_file(
        path.to_string_lossy().as_ref(),
        "island-a\nisland-b",
        "island-a\nISLAND-B",
        false,
    )
    .expect("edit inside the LF island should match");

    let text = std::fs::read_to_string(&path).expect("read back");
    assert_eq!(
        text,
        "one\r\ntwo\r\nisland-a\nISLAND-B\nisland-c\nthree\r\n"
    );
}

#[test]
fn edit_file_replace_all_preserves_crlf() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("edit-crlf-all.txt");
    std::fs::write(&path, b"item\r\nkeep\r\nitem\r\n").expect("write CRLF file");

    edit_file(path.to_string_lossy().as_ref(), "item", "entry", true)
        .expect("replace_all should succeed");

    let text = std::fs::read_to_string(&path).expect("read back");
    assert_eq!(text, "entry\r\nkeep\r\nentry\r\n");
}

#[test]
fn edit_file_rejects_ambiguous_old_string() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("edit-ambiguous.txt");
    std::fs::write(&path, "alpha\nbeta\nalpha\n").expect("write file");

    let error = edit_file(path.to_string_lossy().as_ref(), "alpha", "omega", false)
        .expect_err("ambiguous old_string should fail");

    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    let message = error.to_string();
    assert!(message.contains("matches 2 locations"), "{message}");
    assert!(message.contains("replace_all"), "{message}");
    assert_eq!(
        std::fs::read_to_string(&path).expect("read back"),
        "alpha\nbeta\nalpha\n",
        "file should be untouched"
    );
}

#[test]
fn edit_file_rejects_empty_old_string() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("edit-empty-old.txt");
    std::fs::write(&path, "alpha\n").expect("write file");

    let error = edit_file(path.to_string_lossy().as_ref(), "", "omega", false)
        .expect_err("empty old_string should fail");

    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(error.to_string().contains("must not be empty"));
}

#[test]
fn edit_file_not_found_reports_whitespace_near_miss() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("edit-near-miss.rs");
    std::fs::write(&path, "fn main() {\n    let value = 1;\n}\n").expect("write file");

    let error = edit_file(
        path.to_string_lossy().as_ref(),
        "fn main() {\n  let value = 1;\n}",
        "fn main() {\n  let value = 2;\n}",
        false,
    )
    .expect_err("indentation drift should not match");

    let message = error.to_string();
    assert!(message.contains("lines 1-3"), "{message}");
    assert!(message.contains("re-read the file"), "{message}");
}

#[test]
fn edit_file_matches_through_leading_bom() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("edit-bom.txt");
    std::fs::write(&path, b"\xEF\xBB\xBFalpha\r\nbeta\r\n").expect("write BOM file");

    edit_file(
        path.to_string_lossy().as_ref(),
        "alpha\nbeta",
        "ALPHA\nbeta",
        false,
    )
    .expect("match should skip the BOM");

    let text = std::fs::read_to_string(&path).expect("read back");
    assert!(text.starts_with('\u{feff}'), "BOM should be preserved");
    assert!(text.contains("ALPHA\r\nbeta"));
}

#[test]
fn write_file_preserves_existing_crlf_style() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("write-crlf.txt");
    std::fs::write(&path, b"old\r\ncontent\r\n").expect("write CRLF file");

    write_file(path.to_string_lossy().as_ref(), "new\ncontent\nhere\n")
        .expect("overwrite should succeed");

    let text = std::fs::read_to_string(&path).expect("read back");
    assert_eq!(text, "new\r\ncontent\r\nhere\r\n");
}

#[test]
fn append_file_matches_existing_eol() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("append-crlf.txt");
    std::fs::write(&path, b"head\r\n").expect("write CRLF file");

    append_file(path.to_string_lossy().as_ref(), "tail\nmore\n", false)
        .expect("append should succeed");

    let text = std::fs::read_to_string(&path).expect("read back");
    assert_eq!(text, "head\r\ntail\r\nmore\r\n");
}

/// The destination must never hold a partial file.
///
/// `fs::write` truncates to zero and then writes, so a reader — or a crash —
/// landing inside that window sees a file that is neither the old contents nor
/// the new ones. On a multi-megabyte source file that window is milliseconds
/// wide and observable, which is what this test exploits: a poller samples the
/// path throughout and asserts every observation is one of the two complete
/// states.
///
/// Verified to have teeth: against `fs::write` this fails with an observed size
/// of 0. The edit is repeated because a single write offers one narrow window,
/// and catching it once was luck rather than a guarantee.
///
/// The test stays one-directional by construction. Missing the window entirely
/// makes it pass trivially; it can only *fail* on a real regression.
#[test]
fn replacing_a_large_file_never_exposes_a_truncated_intermediate_state() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("atomic-replace.rs");

    let old_body = "// old\n".repeat(300_000);
    let original = format!("fn marker() {{}}\n{old_body}");
    let updated_expected = original.replace("fn marker() {}", "fn renamed_marker() {}");
    std::fs::write(&path, &original).expect("seed the large file");

    let poll_path = path.clone();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let poll_stop = std::sync::Arc::clone(&stop);
    let poller = std::thread::spawn(move || {
        let mut observations = Vec::new();
        while !poll_stop.load(std::sync::atomic::Ordering::Relaxed) {
            // Sample the size, not the contents. Reading the whole multi-megabyte
            // file takes longer than the write it is trying to catch, so a
            // content poller samples too slowly to ever land inside the window —
            // it reports success against a truncating implementation. A metadata
            // stat is cheap enough to sample through it.
            //
            // A missing path is fine: rename is not instantaneous to an observer,
            // and "not there yet" is not a truncated file.
            if let Ok(metadata) = std::fs::metadata(&poll_path) {
                observations.push(metadata.len() as usize);
            }
        }
        observations
    });

    // Alternate the edit back and forth so the file only ever holds one of two
    // sizes, while giving the poller several windows instead of one.
    const EDIT_ROUNDS: usize = 6;
    for round in 0..EDIT_ROUNDS {
        let (from, to) = if round % 2 == 0 {
            ("fn marker() {}", "fn renamed_marker() {}")
        } else {
            ("fn renamed_marker() {}", "fn marker() {}")
        };
        let output = edit_file(path.to_string_lossy().as_ref(), from, to, false)
            .expect("edit should succeed");
        assert_eq!(output.replacements, 1);
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let observations = poller.join().expect("poller should not panic");

    // An even number of alternating edits lands back on the original text.
    assert_eq!(std::fs::read_to_string(&path).expect("read back"), original);

    let valid = [original.len(), updated_expected.len()];
    let partial: Vec<usize> = observations
        .iter()
        .copied()
        .filter(|len| !valid.contains(len))
        .collect();
    assert!(
        partial.is_empty(),
        "readers observed {} truncated states (sizes {:?}); the destination must only ever hold {} or {} bytes",
        partial.len(),
        &partial[..partial.len().min(5)],
        original.len(),
        updated_expected.len()
    );
    assert!(
        !observations.is_empty(),
        "the poller never read the file, so this run proved nothing"
    );

    let _ = std::fs::remove_file(&path);
}

/// Replacing by rename means the destination inherits the temporary file's
/// mode, so an existing file's permissions are captured and restored. Without
/// that, editing a `chmod +x` script silently drops its executable bit.
#[test]
fn replacing_a_file_preserves_its_existing_permissions() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("preserve-mode.sh");
    std::fs::write(&path, "#!/bin/sh\necho old\n").expect("seed script");

    #[cfg(unix)]
    let before = {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(&path).expect("metadata").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).expect("chmod +x");
        0o755
    };

    edit_file(
        path.to_string_lossy().as_ref(),
        "echo old",
        "echo new",
        false,
    )
    .expect("edit should succeed");

    assert_eq!(
        std::fs::read_to_string(&path).expect("read back"),
        "#!/bin/sh\necho new\n"
    );
    assert!(
        !std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .readonly(),
        "an edited file must stay writable"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let after = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(after, before, "the executable bit must survive an edit");
    }

    let _ = std::fs::remove_file(&path);
}

#[test]
fn missing_read_path_error_names_the_broken_component_and_siblings() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let root = temp_path("missing-path-hint");
    std::fs::create_dir_all(root.join("Final/Ch3")).expect("create fixture tree");
    std::fs::create_dir_all(root.join("Final/Ch1")).expect("create fixture tree");
    std::fs::write(root.join("Final/Ch3/ch3_missing_data.tex"), "x").expect("write fixture file");

    let requested = root.join("Final/chapters/ch3_missing_data.tex");
    let error = read_file(requested.to_string_lossy().as_ref(), None, None)
        .expect_err("missing path should fail");
    let message = error.to_string();

    assert!(message.contains("failed to resolve"), "{message}");
    assert!(
        message.contains("exists but `chapters` does not"),
        "{message}"
    );
    assert!(
        message.contains("Ch1/") && message.contains("Ch3/"),
        "{message}"
    );
    assert!(
        message.contains("Found `ch3_missing_data.tex` at: Ch3/ch3_missing_data.tex"),
        "{message}"
    );

    std::fs::remove_dir_all(&root).ok();
}

/// The model's file tools never write the project's plugin store: the
/// install list and the official-plugin request belong to the app. Plugin
/// drafts and the rest of `.somniq` stay writable.
#[test]
fn file_tools_refuse_the_project_plugin_store() {
    let _lock = crate::test_env_lock();
    let root = tempfile::tempdir().expect("temporary workspace");
    let _workspace = EnvGuard::set("ARIS_WORKSPACE_ROOT", root.path());
    let store = root.path().join(".somniq/plugins");
    fs::create_dir_all(&store).expect("plugin store");
    fs::write(store.join("registry.json"), "{}").expect("seed registry");

    for target in [
        ".somniq/plugins/official.json",
        ".somniq/plugins/registry.json",
        ".somniq/plugins/new/deep.txt",
    ] {
        let error = write_file(
            &root.path().join(target).to_string_lossy(),
            "{\"disable\":[\"literature\"]}",
        )
        .expect_err(target);
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::PermissionDenied,
            "{target}"
        );
        assert!(
            error.to_string().contains("plugin store"),
            "{target}: {error}"
        );
    }
    let edit = edit_file(
        &store.join("registry.json").to_string_lossy(),
        "{}",
        "{\"x\":1}",
        false,
    )
    .expect_err("edit inside the store");
    assert_eq!(edit.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(!store.join("official.json").exists());
    assert_eq!(
        fs::read_to_string(store.join("registry.json")).unwrap(),
        "{}"
    );

    write_file(
        &root
            .path()
            .join(".somniq/plugin-drafts/demo/package.json")
            .to_string_lossy(),
        "{}",
    )
    .expect("drafts stay writable");
    write_file(
        &root.path().join(".somniq/notes.md").to_string_lossy(),
        "ok",
    )
    .expect("the rest of .somniq stays writable");
}

#[test]
fn multi_edit_skips_only_valid_identity_operations() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("ordered-identity.txt");
    let file = path.to_str().unwrap();
    fs::write(&path, "a b b").unwrap();
    let op = |old: &str, new: &str| MultiEditOperation {
        old_string: old.into(),
        new_string: new.into(),
        replace_all: false,
    };
    for bad in [op("missing", "missing"), op("b", "b"), op("x", "a")] {
        assert!(multi_edit_file(file, &[op("a", "x"), bad]).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "a b b");
    }
    let stale = content_revision(b"outdated");
    let conflict = multi_edit_file_with_context_expected(
        file,
        &[op("a", "a")],
        Some(&stale),
        &FileMutationContext::default(),
    )
    .unwrap_err();
    assert!(conflict.to_string().contains("revision_conflict"));
    let unchanged = multi_edit_file(file, &[op("a", "a")]).unwrap();
    assert_eq!(unchanged.edits_applied, 0);
    assert_eq!(unchanged.skipped_unchanged, [1]);
    assert!(unchanged.changes.is_empty() && unchanged.change_id.is_none());
    let changed = multi_edit_file(file, &[op("a", "x"), op("x", "x"), op("x", "y")]).unwrap();
    assert_eq!(changed.skipped_unchanged, [2]);
    assert_eq!((changed.edits_applied, changed.replacements), (2, 2));
    assert_eq!(fs::read_to_string(path).unwrap(), "y b b");
}

#[test]
fn grep_recursive_exclusion_keeps_other_files_and_type_filter() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let dir = temp_path("grep-exclusion");
    fs::create_dir_all(dir.join("nested/excluded")).unwrap();
    for name in ["ok.rs", "ok.txt", "nested/excluded/skip.rs"] {
        fs::write(dir.join(name), "needle").unwrap();
    }
    let mut input: GrepSearchInput = serde_json::from_value(serde_json::json!({
        "path": dir, "pattern": "needle", "glob": "!**/excluded/**"
    }))
    .unwrap();
    input.file_type = Some("rs".into());
    let found = grep_search(&input).unwrap();
    assert_eq!(found.num_files, 1);
    assert!(found.filenames[0].ends_with("ok.rs"));
    input.glob = Some("!**/excluded/skip.rs".into());
    assert_eq!(grep_search(&input).unwrap().num_files, 1);
    input.glob = Some("!**/[".into());
    assert!(grep_search(&input).is_err());
}

#[test]
fn edit_hints_locate_unique_whitespace_or_typographic_quote_drift_without_writing() {
    let _lock = crate::test_env_lock();
    let _env = EnvGuard::unset("ARIS_WORKSPACE_ROOT");
    let path = temp_path("anchor-candidates.txt");
    let text = "params\n  rate  = 0.001\nname = “样本”\n";
    fs::write(&path, text).unwrap();
    for (needle, location) in [("rate = 0.001", "line 2"), ("name = \"样本\"", "line 3")] {
        let err = edit_file(path.to_str().unwrap(), needle, "replacement", false).unwrap_err();
        assert!(err.to_string().contains(location), "{err}");
    }
    assert_eq!(fs::read_to_string(path).unwrap(), text);
    assert!(!super::edit_not_found_message("x  = y\nx\t= y", "x = y").contains("possible spacing"));
}

#[test]
fn search_prunes_only_unambiguous_directory_exclusions() {
    assert_eq!(super::excluded_directory("!**/skip/**"), Some("skip"));
    for pattern in [
        "!**/sample.rs",
        "!**/src/nested/**",
        "!**/data*/**",
        "**/src/**",
    ] {
        assert!(super::excluded_directory(pattern).is_none());
    }
    let dir = temp_path("grep-early-exclusion");
    fs::create_dir_all(dir.join("src/skip/nested")).unwrap();
    fs::write(dir.join("src/skip/nested/a.rs"), "hidden").unwrap();
    fs::write(dir.join("skip"), "not a directory").unwrap();
    let files = collect_search_files_walk(&dir, &no_stop(), Some("skip")).0;
    assert_eq!(files, [dir.join("skip")]);
}
