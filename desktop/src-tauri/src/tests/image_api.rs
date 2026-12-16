use super::*;

#[test]
fn drawing_preferences_are_separate_from_chat_and_reviewer_models() {
    let mut obj = json!({"managed_models": ["gpt-6.1-sol", "gpt-image-2.5-flare", "gpt-image-2"],
        "newapi_executor_base_url": "https://somni.ensuanx.com/v1", "newapi_executor_api_key": "fixture-key",
        "executor_model": "gpt-6.1-sol", "reviewer_model": "gpt-6-astra"}).as_object().unwrap().clone();
    let settings = settings_from_object(&obj);
    assert_eq!(settings.models, ["gpt-image-2", "gpt-image-2.5-flare"]);
    assert_eq!(settings.model.as_deref(), Some("gpt-image-2"));
    assert!(settings.available);
    obj.insert("somni_image_enabled".into(), json!(false));
    assert!(!settings_from_object(&obj).available);
    obj.insert("somni_image_enabled".into(), json!(true));
    obj.insert("somni_image_model".into(), json!("removed-model"));
    assert!(!settings_from_object(&obj).available);
    assert_eq!(obj["executor_model"], "gpt-6.1-sol");
    assert_eq!(obj["reviewer_model"], "gpt-6-astra");
}

#[test]
fn default_resolution_is_saved_per_account_and_falls_back_for_older_models() {
    let mut obj = json!({"managed_models": ["gpt-image-1", "gpt-image-2"],
        "newapi_executor_base_url": "https://somni.ensuanx.com/v1", "newapi_executor_api_key": "fixture-key"})
        .as_object().unwrap().clone();
    // Unset keeps the prior fixed size, so existing users pay the same.
    assert_eq!(settings_from_object(&obj).size, api::DEFAULT_IMAGE_SIZE);
    obj.insert("somni_image_size".into(), json!("3840x2160"));
    assert_eq!(settings_from_object(&obj).size, "3840x2160");
    // gpt-image-1 cannot take 4K: report the size it will actually request.
    obj.insert("somni_image_model".into(), json!("gpt-image-1"));
    assert_eq!(settings_from_object(&obj).size, api::DEFAULT_IMAGE_SIZE);
    obj.insert("somni_image_model".into(), json!("gpt-image-2"));
    obj.insert("somni_image_size".into(), json!("1920x1080"));
    assert_eq!(settings_from_object(&obj).size, api::DEFAULT_IMAGE_SIZE, "invalid saved size is never sent");
}

#[test]
fn default_quality_is_omitted_on_auto_and_falls_back_for_older_models() {
    let mut obj = json!({"managed_models": ["gpt-image-2", "gpt-image-2.6-sunburst"], "somni_image_model": "gpt-image-2.6-sunburst",
        "newapi_executor_base_url": "https://somni.ensuanx.com/v1", "newapi_executor_api_key": "fixture-key"})
        .as_object().unwrap().clone();
    assert_eq!(settings_from_object(&obj).quality, "auto");
    // `auto` keeps the request body as it was before quality was configurable.
    assert_eq!(request_quality("auto"), None);
    assert_eq!(request_quality("medium").as_deref(), Some("medium"));
    obj.insert("somni_image_quality".into(), json!("max"));
    assert_eq!(settings_from_object(&obj).quality, "max");
    // gpt-image-2 rejects max with HTTP 400; never send it there.
    obj.insert("somni_image_model".into(), json!("gpt-image-2"));
    assert_eq!(settings_from_object(&obj).quality, "auto");
    obj.insert("somni_image_quality".into(), json!("high"));
    assert_eq!(settings_from_object(&obj).quality, "high");
}

#[test]
fn a_cancel_after_the_service_returned_keeps_the_paid_images() {
    let temporary = tempfile::tempdir().unwrap();
    let workspace = temporary.path().canonicalize().unwrap();
    let request = ImageGenerationRequest { model: "gpt-image-2".into(), prompt: "Late cancel".into(),
        size: "1024x1024".into(), quality: None, n: 1 };
    let result = api::ImageGenerationResult {
        images: vec![api::GeneratedImage { bytes: vec![7, 8, 9], mime_type: "image/png", extension: "png", width: 1024, height: 1024, revised_prompt: None }],
        usage: None,
    };
    let cancelled = AtomicBool::new(true);
    let error = finish_generation(&workspace, "late-cancel", &request, &[], &[], result, &cancelled).unwrap_err();
    let saved = ".somniq/artifacts/somni-images/late-cancel/image-1.png";
    assert!(error.contains(saved), "{error}");
    assert_eq!(fs::read(workspace.join(saved)).unwrap(), [7, 8, 9]);
    assert!(workspace.join(".somniq/artifacts/somni-images/late-cancel/generation.json").exists());
}

#[test]
fn oversized_references_upload_a_smaller_copy_and_record_it() {
    let temporary = tempfile::tempdir().unwrap();
    let workspace = temporary.path().canonicalize().unwrap();
    let write = |name: &str, width, height| {
        xcap::image::DynamicImage::new_rgb8(width, height).save(workspace.join(name)).unwrap();
    };
    write("wide.png", 4000, 1000);
    write("small.png", 800, 600);
    let (references, uploads) = reference_images(&workspace, &["wide.png".into(), "small.png".into()]).unwrap();
    assert_eq!((references[0].image.width, references[0].image.height), (2048, 512));
    assert_eq!((references[1].image.width, references[1].image.height), (800, 600));
    assert_eq!(uploads[0], json!({"path": "wide.png", "width": 4000, "height": 1000, "uploadWidth": 2048, "uploadHeight": 512, "resized": true}));
    assert_eq!(uploads[1]["resized"], false);
    // The project file itself is never rewritten.
    assert_eq!(xcap::image::image_dimensions(workspace.join("wide.png")).unwrap(), (4000, 1000));
}

#[test]
fn a_capped_result_is_reported_instead_of_passing_as_the_requested_size() {
    let temporary = tempfile::tempdir().unwrap();
    let workspace = temporary.path().canonicalize().unwrap();
    let request = ImageGenerationRequest { model: "gpt-image-2.6-sunburst".into(), prompt: "A 4K figure".into(),
        size: "3840x2160".into(), quality: Some("high".into()), n: 1 };
    let image = |width, height| api::GeneratedImage { bytes: vec![1, 2, 3], mime_type: "image/png", extension: "png", width, height, revised_prompt: None };
    // Measured on the Plus channel: 3840×2160 came back as 1672×941.
    let capped = save_result(&workspace, "capped", &request, &[], &[], api::ImageGenerationResult { images: vec![image(1672, 941)], usage: None }).unwrap();
    let note = capped["sizeNote"].as_str().unwrap();
    assert!(note.contains("1672×941") && note.contains("3840×2160"), "{note}");
    assert_eq!(capped["size"], "3840x2160");
    let full = save_result(&workspace, "full", &request, &[], &[], api::ImageGenerationResult { images: vec![image(3840, 2160)], usage: None }).unwrap();
    assert!(full["sizeNote"].is_null());
}

#[test]
fn credentials_never_follow_an_unapproved_gateway() {
    let obj = json!({"newapi_executor_base_url": "https://other.example/v1", "newapi_executor_api_key": "fixture-key"});
    assert!(managed_credentials(obj.as_object().unwrap()).is_err());
}

#[test]
fn references_cannot_escape_the_project_or_send_non_images() {
    let directory = tempfile::tempdir().unwrap();
    let workspace = directory.path().join("project");
    fs::create_dir(&workspace).unwrap();
    let workspace = workspace.canonicalize().unwrap();
    fs::write(directory.path().join("outside.png"), b"outside").unwrap();
    assert!(reference_images(&workspace, &["../outside.png".into()])
        .err()
        .unwrap()
        .contains("当前项目"));
    fs::write(workspace.join("notes.txt"), b"private notes").unwrap();
    assert!(reference_images(&workspace, &["notes.txt".into()]).is_err());
}

#[test]
fn saves_images_and_auditable_prompt_model_hash_without_credentials() {
    let temporary = tempfile::tempdir().unwrap();
    let workspace = temporary.path().canonicalize().unwrap();
    let request = ImageGenerationRequest {
        model: "gpt-image-2".into(),
        prompt: "A blue research diagram".into(),
        size: "1024x1024".into(),
        quality: None,
        n: 1,
    };
    let result = api::ImageGenerationResult {
        images: vec![api::GeneratedImage {
            bytes: vec![1, 2, 3],
            mime_type: "image/png",
            extension: "png",
            width: 2,
            height: 3,
            revised_prompt: None,
        }],
        usage: Some(json!({"total_tokens": 5})),
    };
    let output = save_result(&workspace, "fixture-run", &request, &[], &[], result).unwrap();
    assert_eq!(
        output["images"][0]["path"],
        ".somniq/artifacts/somni-images/fixture-run/image-1.png"
    );
    assert_eq!(output["model"], request.model);
    assert_eq!(output["prompt"], request.prompt);
    assert_eq!(output["images"][0]["sha256"].as_str().unwrap().len(), 64);
    let manifest = fs::read_to_string(
        workspace.join(".somniq/artifacts/somni-images/fixture-run/generation.json"),
    )
    .unwrap();
    assert!(!manifest.contains("api_key"));
    assert!(manifest.contains(&request.prompt));
}

#[test]
fn figure_generation_is_saved_inside_the_task_without_a_second_image_archive() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().canonicalize().unwrap();
    let id = "e".repeat(32);
    let run = serde_json::from_value(json!({
        "schemaVersion": 1, "id": id, "title": "Figure", "method": "A to B", "style": "paper", "sourceMode": "generate", "sourceMime": null, "sourceHash": null,
        "status": "ready", "outputLimit": 0, "executor": runtime::figures::ModelIdentity::default(), "reviewer": runtime::figures::ModelIdentity::default(),
        "executorVision": false, "reviewerVision": false, "revisionUsed": false, "versions": [], "requests": [], "review": null, "error": null, "createdAt": "now", "updatedAt": "now"
    })).unwrap();
    runtime::figures::create(&workspace, run, None).unwrap();
    let directory = runtime::figures::directory(&workspace, &id).unwrap();
    let request = ImageGenerationRequest { model: "fixture".into(), prompt: "A to B".into(), size: "1024x1024".into(), quality: None, n: 1 };
    let result = api::ImageGenerationResult {
        images: vec![api::GeneratedImage { bytes: vec![1, 2, 3], mime_type: "image/png", extension: "png", width: 2, height: 3, revised_prompt: None }],
        usage: None,
    };
    let output = save_result_in_directory(&workspace, &directory, &"A".repeat(24), &request, &[], &[], result).unwrap();
    assert_eq!(output["images"][0]["path"], format!(".somniq/artifacts/figures/{id}/image-1.png"));
    assert_eq!(fs::read(directory.join("image-1.png")).unwrap(), [1, 2, 3]);
    assert!(directory.join("generation.json").exists());
    assert!(!workspace.join(".somniq/artifacts/somni-images").exists());
    runtime::figures::delete(&workspace, &id).unwrap();
    assert!(!directory.exists());
}

#[tokio::test]
async fn running_image_requests_can_be_cancelled_after_the_server_accepts_them() {
    use std::{io::Read, net::TcpListener, thread};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = ImageApiClient::new(
        &format!("http://{}/v1", listener.local_addr().unwrap()),
        "fixture-key".into(),
    )
    .unwrap();
    let flag = Arc::new(AtomicBool::new(false));
    let server_flag = Arc::clone(&flag);
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut request = [0_u8; 1024];
        assert!(socket.read(&mut request).unwrap() > 0);
        server_flag.store(true, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(250));
    });
    let request = ImageGenerationRequest {
        model: "gpt-image-2".into(),
        prompt: "fixture".into(),
        size: "1024x1024".into(),
        quality: None,
        n: 1,
    };
    let outcome = tokio::time::timeout(
        Duration::from_secs(1),
        generate_with_cancel(&client, &request, vec![], &flag),
    )
    .await
    .unwrap();
    assert!(outcome.err().unwrap().contains("取消"));
    server.join().unwrap();
}
