use super::*;

use std::io::{BufRead, BufReader, Write as _};
use std::net::TcpListener;

fn temp_dir(name: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("somniq-zotero-test-{name}-{stamp}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn multipart_dates_and_timestamps_become_plain_values() {
    assert_eq!(multipart_date("2020-05-00 May 2020"), "May 2020");
    assert_eq!(multipart_date("2019-00-00 2019"), "2019");
    assert_eq!(multipart_date("Spring 2019"), "Spring 2019");
    assert_eq!(sql_timestamp("2026-06-09 23:07:33"), "2026-06-09T23:07:33Z");
    assert_eq!(
        sql_timestamp("2026-06-09T23:07:33Z"),
        "2026-06-09T23:07:33Z"
    );
}

#[test]
fn prefs_values_are_read_from_prefs_js() {
    let prefs = r#"user_pref("extensions.zotero.dataDir", "D:\\Research\\Zotero");
user_pref("extensions.zotero.useDataDir", true);"#;
    assert_eq!(
        pref_value(prefs, "extensions.zotero.dataDir"),
        Some(Value::String("D:\\Research\\Zotero".into()))
    );
    assert_eq!(
        pref_value(prefs, "extensions.zotero.useDataDir"),
        Some(Value::Bool(true))
    );
    assert_eq!(pref_value(prefs, "extensions.zotero.missing"), None);
}

/// A Zotero data directory with the tables the reader touches.
struct Fixture {
    data_dir: PathBuf,
    linked_pdf: PathBuf,
}

fn build_fixture(name: &str) -> Fixture {
    let root = temp_dir(name);
    let data_dir = root.join("Zotero");
    std::fs::create_dir_all(data_dir.join("storage").join("ATTSTORE")).unwrap();
    std::fs::write(
        data_dir.join("storage").join("ATTSTORE").join("paper.pdf"),
        b"%PDF-1.4 stored",
    )
    .unwrap();
    let linked_dir = root.join("elsewhere");
    std::fs::create_dir_all(&linked_dir).unwrap();
    let linked_pdf = linked_dir.join("linked.pdf");
    std::fs::write(&linked_pdf, b"%PDF-1.4 linked").unwrap();

    let connection = Connection::open(data_dir.join("zotero.sqlite")).unwrap();
    connection
        .execute_batch(&format!(
            r#"
            CREATE TABLE libraries (libraryID INTEGER PRIMARY KEY, type TEXT);
            INSERT INTO libraries VALUES (1, 'user'), (2, 'group');
            CREATE TABLE itemTypesCombined (itemTypeID INTEGER PRIMARY KEY, typeName TEXT);
            INSERT INTO itemTypesCombined VALUES
              (1, 'journalArticle'), (2, 'attachment'), (3, 'note'), (4, 'annotation'), (5, 'conferencePaper');
            CREATE TABLE fieldsCombined (fieldID INTEGER PRIMARY KEY, fieldName TEXT);
            INSERT INTO fieldsCombined VALUES (1, 'title'), (2, 'date'), (3, 'DOI'), (4, 'publicationTitle'), (5, 'url');
            CREATE TABLE items (itemID INTEGER PRIMARY KEY, itemTypeID INT, dateAdded TEXT, dateModified TEXT,
              clientDateModified TEXT, libraryID INT, key TEXT, version INT, synced INT);
            INSERT INTO items VALUES
              (1, 1, '2024-01-02 03:04:05', '2024-02-02 03:04:05', '', 1, 'PARENT01', 41, 1),
              (2, 2, '2024-01-02 03:04:06', '2024-01-02 03:04:06', '', 1, 'ATTSTORE', 42, 1),
              (3, 2, '2024-01-02 03:04:07', '2024-01-02 03:04:07', '', 1, 'ATTLINKD', 43, 1),
              (4, 3, '2024-01-02 03:04:08', '2024-01-02 03:04:08', '', 1, 'NOTECHLD', 44, 1),
              (5, 3, '2024-01-02 03:04:09', '2024-01-02 03:04:09', '', 1, 'NOTEALON', 45, 1),
              (6, 4, '2024-01-02 03:04:10', '2024-01-02 03:04:10', '', 1, 'ANNOHIGH', 46, 1),
              (7, 4, '2024-01-02 03:04:11', '2024-01-02 03:04:11', '', 1, 'ANNOINKK', 47, 1),
              (8, 5, '2024-01-02 03:04:12', '2024-01-02 03:04:12', '', 1, 'TRASHED1', 48, 1),
              (9, 1, '2024-01-02 03:04:13', '2024-01-02 03:04:13', '', 2, 'GROUPIT1', 49, 1),
              (10, 2, '2024-01-02 03:04:14', '2024-01-02 03:04:14', '', 1, 'TRASHATT', 50, 1),
              (11, 4, '2024-01-02 03:04:15', '2024-01-02 03:04:15', '', 1, 'TRASHANN', 51, 1),
              (12, 3, '2024-01-02 03:04:16', '2024-01-02 03:04:16', '', 1, 'TRASHNOT', 52, 1),
              (13, 2, '2024-01-02 03:04:17', '2024-01-02 03:04:17', '', 1, 'LOOSEPDF', 53, 1);
            CREATE TABLE deletedItems (itemID INTEGER PRIMARY KEY, dateDeleted TEXT);
            INSERT INTO deletedItems VALUES (8, '2024-03-01 00:00:00');
            CREATE TABLE itemDataValues (valueID INTEGER PRIMARY KEY, value UNIQUE);
            INSERT INTO itemDataValues VALUES
              (1, 'Grounded agents for literature review'), (2, '2020-05-00 May 2020'), (3, '10.1234/zotero.fixture'),
              (4, 'Journal of Fixtures'), (5, 'paper.pdf'), (6, 'A trashed paper'), (7, 'A group paper'),
              (8, 'https://example.org/paper.pdf');
            CREATE TABLE itemData (itemID INT, fieldID INT, valueID, PRIMARY KEY (itemID, fieldID));
            INSERT INTO itemData VALUES
              (1, 1, 1), (1, 2, 2), (1, 3, 3), (1, 4, 4), (2, 1, 5), (2, 5, 8), (8, 1, 6), (9, 1, 7);
            CREATE TABLE creatorTypes (creatorTypeID INTEGER PRIMARY KEY, creatorType TEXT);
            INSERT INTO creatorTypes VALUES (1, 'author');
            CREATE TABLE creators (creatorID INTEGER PRIMARY KEY, firstName TEXT, lastName TEXT, fieldMode INT);
            INSERT INTO creators VALUES (1, 'Maya', 'Rivera', 0), (2, '', 'SomniQ Consortium', 1);
            CREATE TABLE itemCreators (itemID INT, creatorID INT, creatorTypeID INT, orderIndex INT);
            INSERT INTO itemCreators VALUES (1, 2, 1, 1), (1, 1, 1, 0);
            CREATE TABLE tags (tagID INTEGER PRIMARY KEY, name TEXT);
            INSERT INTO tags VALUES (1, 'agents'), (2, 'auto-tag');
            CREATE TABLE itemTags (itemID INT, tagID INT, type INT);
            INSERT INTO itemTags VALUES (1, 1, 0), (1, 2, 1);
            CREATE TABLE collections (collectionID INTEGER PRIMARY KEY, collectionName TEXT, parentCollectionID INT,
              clientDateModified TEXT, libraryID INT, key TEXT, version INT, synced INT);
            INSERT INTO collections VALUES
              (1, 'Reading', NULL, '', 1, 'COLLROOT', 5, 1),
              (2, 'Agents', 1, '', 1, 'COLLCHLD', 6, 1),
              (4, 'To read someday', NULL, '', 1, 'COLLEMPT', 8, 1),
              (3, 'Group shelf', NULL, '', 2, 'COLLGRUP', 7, 1);
            CREATE TABLE deletedCollections (collectionID INTEGER PRIMARY KEY, dateDeleted TEXT);
            CREATE TABLE collectionItems (collectionID INT, itemID INT, orderIndex INT DEFAULT 0);
            INSERT INTO collectionItems VALUES (2, 1, 0), (3, 9, 0);
            CREATE TABLE relationPredicates (predicateID INTEGER PRIMARY KEY, predicate TEXT);
            INSERT INTO relationPredicates VALUES (1, 'dc:relation');
            CREATE TABLE itemRelations (itemID INT, predicateID INT, object TEXT);
            INSERT INTO itemRelations VALUES (1, 1, 'http://zotero.org/users/local/abc/items/OTHER001');
            CREATE TABLE charsets (charsetID INTEGER PRIMARY KEY, charset TEXT);
            CREATE TABLE itemAttachments (itemID INTEGER PRIMARY KEY, parentItemID INT, linkMode INT,
              contentType TEXT, charsetID INT, path TEXT, syncState INT, storageModTime INT, storageHash TEXT);
            INSERT INTO itemAttachments VALUES
              (2, 1, 1, 'application/pdf', NULL, 'storage:paper.pdf', 0, 1700000000000, 'abc123'),
              (3, 1, 2, 'application/pdf', NULL, '{linked}', 0, NULL, NULL),
              (10, 8, 0, 'application/pdf', NULL, 'storage:gone.pdf', 0, NULL, NULL),
              (13, NULL, 0, 'application/pdf', NULL, 'storage:loose.pdf', 0, NULL, NULL);
            CREATE TABLE itemNotes (itemID INTEGER PRIMARY KEY, parentItemID INT, note TEXT, title TEXT);
            INSERT INTO itemNotes VALUES
              (4, 1, '<div data-schema-version="9"><p>Key <b>claim</b></p></div>', 'Key claim'),
              (5, NULL, '<p>Loose thought</p>', 'Loose thought'),
              (12, 8, '<p>About a trashed paper</p>', NULL);
            CREATE TABLE itemAnnotations (itemID INTEGER PRIMARY KEY, parentItemID INT, type INT, authorName TEXT,
              text TEXT, comment TEXT, color TEXT, pageLabel TEXT, sortIndex TEXT, position TEXT, isExternal INT);
            INSERT INTO itemAnnotations VALUES
              (6, 2, 1, NULL, 'agents plan before they search', 'core idea', '#ffd400', '7', '00006|000100|00200',
               '{{"pageIndex":6,"rects":[[1,2,3,4]]}}', 0),
              (7, 2, 4, NULL, NULL, NULL, '#ff6666', '8', '00007|000000|00000',
               '{{"pageIndex":7,"paths":[[1,2,3,4]],"width":2}}', 0),
              (11, 10, 1, NULL, 'quote on a trashed file', NULL, '#ffd400', '1', '00000|000000|00000', '{{"pageIndex":0}}', 0);
            "#,
            linked = linked_pdf.to_string_lossy().replace('\'', "''"),
        ))
        .unwrap();
    drop(connection);
    Fixture {
        data_dir,
        linked_pdf,
    }
}

fn location_of(fixture: &Fixture) -> ZoteroLocation {
    ZoteroLocation {
        data_dir: fixture.data_dir.clone(),
        database: fixture.data_dir.join("zotero.sqlite"),
        base_attachment_dir: None,
    }
}

fn find<'a>(snapshot: &'a ZoteroSnapshot, key: &str) -> &'a Value {
    snapshot
        .items
        .iter()
        .find(|item| item["key"] == key)
        .unwrap_or_else(|| panic!("item {key} missing"))
}

#[test]
fn database_reader_builds_web_api_items_from_a_copy() {
    let fixture = build_fixture("reader");
    let database = fixture.data_dir.join("zotero.sqlite");
    let before = std::fs::read(&database).unwrap();

    let snapshot = read_database(&location_of(&fixture)).unwrap();

    // The original file is never opened for writing.
    assert_eq!(std::fs::read(&database).unwrap(), before);
    // Personal library only; trash excluded, including children of trashed items.
    for key in ["TRASHED1", "GROUPIT1", "TRASHATT", "TRASHANN", "TRASHNOT"] {
        assert!(
            snapshot.items.iter().all(|item| item["key"] != key),
            "{key} should be left out"
        );
    }
    assert_eq!(snapshot.collections.len(), 3);

    let parent = find(&snapshot, "PARENT01");
    assert_eq!(parent["itemType"], "journalArticle");
    assert_eq!(parent["title"], "Grounded agents for literature review");
    assert_eq!(parent["date"], "May 2020");
    assert_eq!(parent["DOI"], "10.1234/zotero.fixture");
    assert_eq!(parent["dateAdded"], "2024-01-02T03:04:05Z");
    assert_eq!(parent["version"], 41);
    assert_eq!(
        parent["creators"],
        json!([
            { "creatorType": "author", "firstName": "Maya", "lastName": "Rivera" },
            { "creatorType": "author", "name": "SomniQ Consortium" },
        ])
    );
    assert_eq!(
        parent["tags"],
        json!([{ "tag": "agents" }, { "tag": "auto-tag", "type": 1 }])
    );
    assert_eq!(parent["collections"], json!(["COLLCHLD"]));
    assert_eq!(
        parent["relations"]["dc:relation"],
        json!(["http://zotero.org/users/local/abc/items/OTHER001"])
    );

    let stored = find(&snapshot, "ATTSTORE");
    assert_eq!(stored["linkMode"], "imported_url");
    assert_eq!(stored["parentItem"], "PARENT01");
    assert_eq!(stored["path"], "storage:paper.pdf");
    assert_eq!(stored["filename"], "paper.pdf");
    assert_eq!(find(&snapshot, "ATTLINKD")["linkMode"], "linked_file");

    let note = find(&snapshot, "NOTECHLD");
    assert_eq!(note["parentItem"], "PARENT01");
    assert!(note["note"].as_str().unwrap().contains("<b>claim</b>"));
    assert!(find(&snapshot, "NOTEALON")["parentItem"].is_null());

    let highlight = find(&snapshot, "ANNOHIGH");
    assert_eq!(highlight["annotationType"], "highlight");
    assert_eq!(highlight["parentItem"], "ATTSTORE");
    assert_eq!(find(&snapshot, "ANNOINKK")["annotationType"], "ink");

    let child = snapshot
        .collections
        .iter()
        .find(|entry| entry["key"] == "COLLCHLD")
        .unwrap();
    assert_eq!(child["parentCollection"], "COLLROOT");

    assert_eq!(
        snapshot_counts(&snapshot),
        ZoteroCounts {
            items: 1,
            notes: 1,
            standalone_notes: 1,
            standalone_attachments: 1,
            attachments: 2,
            annotations: 2,
            collections: 3,
        }
    );
}

fn links_by_key(base: &Path) -> BTreeMap<String, runtime::LibraryExternalLink> {
    runtime::open_literature_store_at(base)
        .unwrap()
        .external_links(PROVIDER, PERSONAL_LIBRARY)
        .unwrap()
        .into_iter()
        .map(|link| (link.remote_key.clone(), link))
        .collect()
}

#[test]
fn importing_a_library_copies_stored_files_keeps_linked_files_and_records_the_mapping() {
    let fixture = build_fixture("import");
    let base = temp_dir("import-project");
    let snapshot = read_database(&location_of(&fixture)).unwrap();

    let mut phases = Vec::new();
    let report = import_snapshot_at(
        &base,
        snapshot.clone(),
        ZoteroSource::Database,
        &fixture.data_dir,
        ZoteroAttachmentMode::Copy,
        None,
        &mut |progress| phases.push(progress.phase),
    )
    .unwrap();

    assert_eq!(report.imported, 1, "{report:?}");
    // Left-out objects are counted, not reported as failures.
    assert_eq!(report.skipped, 0, "{report:?}");
    assert_eq!(report.standalone_attachments, 1);
    assert_eq!(report.attachments, 2);
    assert_eq!(report.notes, 1);
    assert_eq!(report.annotations, 1);
    assert_eq!(report.standalone_notes, 1);
    assert_eq!(report.drawing_annotations, 1);
    // The whole tree arrives, including a collection with nothing in it.
    assert_eq!(report.collections, 3);
    assert!(!report.cancelled);
    assert!(phases.contains(&"saving"));

    let library = crate::literature::library_load_at(&base).unwrap();
    let papers = library["papers"].as_array().unwrap();
    assert_eq!(papers.len(), 1);
    let paper = &papers[0];
    let attachments = paper["attachments"].as_array().unwrap();
    let stored = attachments
        .iter()
        .find(|item| item["id"] == "zotero-attachment:ATTSTORE")
        .unwrap();
    let copied = stored["path"]
        .as_str()
        .expect("stored file copied into the project");
    assert_eq!(
        std::fs::read(base.join(copied)).unwrap(),
        b"%PDF-1.4 stored"
    );
    assert_eq!(stored["kind"], "pdf");
    let linked = attachments
        .iter()
        .find(|item| item["id"] == "zotero-attachment:ATTLINKD")
        .unwrap();
    assert_eq!(
        linked["externalPath"],
        fixture.linked_pdf.to_string_lossy().as_ref()
    );
    assert!(linked["path"].is_null());
    let note = paper["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|note| note["id"] == "zotero-note:NOTECHLD")
        .unwrap();
    assert_eq!(note["format"], "html");
    let annotation = &paper["pdfAnnotations"].as_array().unwrap()[0];
    assert_eq!(annotation["page"], 7);

    let links = links_by_key(&base);
    for key in [
        "PARENT01", "ATTSTORE", "ATTLINKD", "NOTECHLD", "ANNOHIGH", "COLLROOT", "COLLCHLD",
        "COLLEMPT",
    ] {
        assert!(
            links.contains_key(key),
            "missing mapping for {key}: {links:?}"
        );
    }
    assert_eq!(links["PARENT01"].local_id, paper["id"].as_str().unwrap());
    assert_eq!(links["PARENT01"].object_kind, "item");
    assert_eq!(links["PARENT01"].remote_version, 41);
    assert_eq!(
        links["PARENT01"].pristine["title"],
        "Grounded agents for literature review"
    );
    assert_eq!(links["COLLCHLD"].local_id, "zotero:COLLCHLD");
    assert!(!links.contains_key("NOTEALON"));
    assert!(!links.contains_key("ANNOINKK"));

    // Importing again merges into the same record and refreshes the mapping.
    let again = import_snapshot_at(
        &base,
        snapshot,
        ZoteroSource::Database,
        &fixture.data_dir,
        ZoteroAttachmentMode::Copy,
        None,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(again.imported, 0, "{again:?}");
    assert_eq!(again.merged, 1);
    let library = crate::literature::library_load_at(&base).unwrap();
    assert_eq!(library["papers"].as_array().unwrap().len(), 1);
    assert_eq!(
        library["papers"][0]["attachments"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(links_by_key(&base).len(), links.len());
}

#[test]
fn link_mode_leaves_stored_files_in_the_zotero_directory() {
    let fixture = build_fixture("link");
    let base = temp_dir("link-project");
    let snapshot = read_database(&location_of(&fixture)).unwrap();
    import_snapshot_at(
        &base,
        snapshot,
        ZoteroSource::Database,
        &fixture.data_dir,
        ZoteroAttachmentMode::Link,
        None,
        &mut |_| {},
    )
    .unwrap();
    let library = crate::literature::library_load_at(&base).unwrap();
    let attachments = library["papers"][0]["attachments"].as_array().unwrap();
    let stored = attachments
        .iter()
        .find(|item| item["id"] == "zotero-attachment:ATTSTORE")
        .unwrap();
    let expected = fixture
        .data_dir
        .join("storage")
        .join("ATTSTORE")
        .join("paper.pdf");
    assert_eq!(stored["externalPath"], expected.to_string_lossy().as_ref());
    assert!(!crate::layout::papers_dir_at(&base)
        .join("attachments")
        .exists());
}

#[test]
fn a_cancelled_import_reports_it() {
    let fixture = build_fixture("cancel");
    let base = temp_dir("cancel-project");
    let snapshot = read_database(&location_of(&fixture)).unwrap();
    let cancel = AtomicBool::new(true);
    let report = import_snapshot_at(
        &base,
        snapshot,
        ZoteroSource::Database,
        &fixture.data_dir,
        ZoteroAttachmentMode::Copy,
        Some(&cancel),
        &mut |_| {},
    )
    .unwrap();
    assert!(report.cancelled);
    assert_eq!(report.imported, 0);
}

// ── Local API against a stub server ─────────────────────────────────────────

/// Serve canned responses on a random port; `route` maps a request path to
/// (status, extra headers, body).
fn stub_server(route: fn(&str) -> (u16, Vec<(&'static str, String)>, String)) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            if reader.read_line(&mut request_line).is_err() {
                continue;
            }
            let mut header = String::new();
            while reader.read_line(&mut header).is_ok() && header.trim() != "" {
                header.clear();
            }
            let path = request_line
                .split_whitespace()
                .nth(1)
                .unwrap_or("/")
                .to_string();
            let (status, headers, body) = route(&path);
            let mut response = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (name, value) in headers {
                response.push_str(&format!("{name}: {value}\r\n"));
            }
            response.push_str("\r\n");
            response.push_str(&body);
            let _ = stream.write_all(response.as_bytes());
        }
    });
    port
}

fn zotero_route(path: &str) -> (u16, Vec<(&'static str, String)>, String) {
    if path.starts_with("/api/users/0/items/top") {
        return (200, vec![], "[]".into());
    }
    if path.starts_with("/api/users/0/collections") {
        let body = json!([
            { "key": "COLLROOT", "version": 3, "data": { "key": "COLLROOT", "version": 3, "name": "Reading", "parentCollection": false } },
            { "key": "COLLGONE", "version": 4, "data": { "key": "COLLGONE", "version": 4, "name": "Old", "parentCollection": false, "deleted": true } },
        ]);
        return (200, vec![("Total-Results", "2".into())], body.to_string());
    }
    if path.starts_with("/api/users/0/items") {
        let body = json!([
            { "key": "PARENT01", "version": 9, "data": {
                "key": "PARENT01", "version": 9, "itemType": "journalArticle",
                "title": "Grounded agents", "creators": [], "tags": [], "collections": ["COLLROOT"], "relations": {} } },
            { "key": "ATTSTORE", "version": 10, "data": {
                "key": "ATTSTORE", "version": 10, "itemType": "attachment", "parentItem": "PARENT01",
                "linkMode": "imported_file", "filename": "paper.pdf", "contentType": "application/pdf" } },
            { "key": "BINNED01", "version": 11, "data": {
                "key": "BINNED01", "version": 11, "itemType": "journalArticle", "title": "Binned", "deleted": 1 } },
        ]);
        return (200, vec![("Total-Results", "3".into())], body.to_string());
    }
    (404, vec![], "{}".into())
}

#[test]
fn local_api_items_are_unwrapped_filtered_and_given_storage_paths() {
    let port = stub_server(zotero_route);
    assert_eq!(local_api_state(port), LocalApiState::Enabled);
    let snapshot = read_local_api(port, None).unwrap();
    assert_eq!(snapshot.collections.len(), 1);
    assert_eq!(snapshot.items.len(), 2);
    let attachment = snapshot
        .items
        .iter()
        .find(|item| item["key"] == "ATTSTORE")
        .unwrap();
    assert_eq!(attachment["path"], "storage:paper.pdf");
}

#[test]
fn a_switched_off_local_api_and_a_closed_zotero_are_told_apart() {
    let port = stub_server(|_| (403, vec![], "Local API is not enabled".into()));
    assert_eq!(local_api_state(port), LocalApiState::Disabled);
    let probe = probe(port, Some(Path::new("Z:/does/not/exist")), false);
    assert_eq!(probe.source, None);
    assert!(probe.blocked_reason.unwrap().contains("local API"));

    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_port = closed.local_addr().unwrap().port();
    drop(closed);
    assert_eq!(local_api_state(closed_port), LocalApiState::NotRunning);
}

#[test]
fn probe_counts_a_closed_zoteros_database() {
    let fixture = build_fixture("probe");
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_port = closed.local_addr().unwrap().port();
    drop(closed);
    let probe = probe(closed_port, Some(&fixture.data_dir), true);
    assert_eq!(probe.source, Some(ZoteroSource::Database));
    assert!(probe.database_found);
    assert_eq!(probe.counts.unwrap().items, 1);
}

/// Import a copy of a real Zotero database: set SOMNIQ_ZOTERO_COPY to a copy
/// of `zotero.sqlite` placed inside a copy of (or next to the `storage`
/// directory of) a Zotero data directory. Never point it at the live file.
#[test]
#[ignore]
fn import_a_real_library_copy() {
    let Some(copy) = std::env::var_os("SOMNIQ_ZOTERO_COPY").map(PathBuf::from) else {
        return;
    };
    let data_dir = std::env::var_os("SOMNIQ_ZOTERO_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| copy.parent().unwrap().to_path_buf());
    let location = ZoteroLocation {
        data_dir: data_dir.clone(),
        database: copy,
        base_attachment_dir: None,
    };
    let started = std::time::Instant::now();
    let snapshot = read_database(&location).unwrap();
    let read_time = started.elapsed();
    let counts = snapshot_counts(&snapshot);
    let base = temp_dir("real-project");
    let report = import_snapshot_at(
        &base,
        snapshot,
        ZoteroSource::Database,
        &data_dir,
        ZoteroAttachmentMode::Link,
        None,
        &mut |progress| {
            if progress.done % 250 == 0 || progress.done <= 25 || progress.done == progress.total {
                eprintln!(
                    "{:>8.1?} {} {}/{}",
                    started.elapsed(),
                    progress.phase,
                    progress.done,
                    progress.total
                );
            }
        },
    )
    .unwrap();
    eprintln!("read {read_time:?}; counts {counts:?}");
    eprintln!(
        "imported {} merged {} skipped {} attachments {} notes {} annotations {} collections {} standalone {} drawing {} warnings {} total {} in {:?}",
        report.imported,
        report.merged,
        report.skipped,
        report.attachments,
        report.notes,
        report.annotations,
        report.collections,
        report.standalone_notes,
        report.drawing_annotations,
        report.warning_count,
        report.total,
        started.elapsed()
    );
    for warning in report.warnings.iter().take(10) {
        eprintln!("  {warning}");
    }
    let _ = std::fs::remove_dir_all(&base);
}
