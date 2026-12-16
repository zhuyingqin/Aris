//! Somni gateway image tool: agent-authored prompt, account-bound HTTP, local artifacts.
use crate::{config, newapi};
use api::{ImageApiClient, ImageGenerationRequest, ImageReference};
use rand::{distributions::Alphanumeric, Rng};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SomniImageSettings {
    pub enabled: bool,
    pub model: Option<String>,
    pub models: Vec<String>,
    pub available: bool,
    /// Resolution used when a request does not name one (Chat tool default,
    /// new figure default). Always a size the selected model accepts.
    pub size: String,
    /// Default quality tier; `auto` sends no `quality`, as before this setting.
    pub quality: String,
}

/// A saved size the current model cannot take falls back to the default, so
/// switching to an older model never turns every request into an error.
fn size_for_model(model: Option<&str>, requested: Option<&str>) -> String {
    requested
        .map(str::trim)
        .filter(|size| model.is_some_and(|model| api::validate_image_size(model, size).is_ok()))
        .unwrap_or(api::DEFAULT_IMAGE_SIZE)
        .to_string()
}

/// Same fallback for quality: `xhigh`/`max` saved under a 2.5/2.6 model
/// becomes `auto` after switching to `gpt-image-2`, never an HTTP 400.
fn quality_for_model(model: Option<&str>, requested: Option<&str>) -> String {
    requested
        .map(str::trim)
        .filter(|quality| model.is_some_and(|model| api::validate_image_quality(model, quality).is_ok()))
        .unwrap_or("auto")
        .to_string()
}

/// `auto` is the service default; omitting it keeps the request body identical
/// to the one sent before quality was configurable.
fn request_quality(quality: &str) -> Option<String> {
    (quality != "auto").then(|| quality.to_string())
}

fn settings_from_object(obj: &Map<String, Value>) -> SomniImageSettings {
    let mut models: Vec<_> = obj
        .get("managed_models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|model| api::is_image_generation_model(model))
        .map(ToString::to_string)
        .collect();
    models.sort();
    models.dedup();
    let requested = obj
        .get("somni_image_model")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let model = requested
        .clone()
        .or_else(|| {
            models
                .iter()
                .find(|model| model.as_str() == "gpt-image-2")
                .cloned()
        })
        .or_else(|| models.first().cloned());
    let enabled = obj
        .get("somni_image_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let available = enabled
        && model.as_ref().is_some_and(|model| models.contains(model))
        && managed_credentials(obj).is_ok();
    let size = size_for_model(
        model.as_deref(),
        obj.get("somni_image_size").and_then(Value::as_str),
    );
    let quality = quality_for_model(
        model.as_deref(),
        obj.get("somni_image_quality").and_then(Value::as_str),
    );
    SomniImageSettings {
        enabled,
        model,
        models,
        available,
        size,
        quality,
    }
}

fn managed_credentials(obj: &Map<String, Value>) -> Result<(String, String), String> {
    let base = config::managed_executor_base_url(obj).ok_or(runtime::ui_lang::tr_static("请先登录 Somni 账号。", "Sign in to your Somni account first.", "Primero inicia sesión en tu cuenta de Somni."))?;
    let url = reqwest::Url::parse(&base).map_err(|_| runtime::ui_lang::tr_static("Somni 网关配置无效。", "The Somni gateway configuration is invalid.", "La configuración del gateway de Somni no es válida."))?;
    if url.path().trim_end_matches('/') != "/v1"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !newapi::is_approved_managed_base(&url.origin().ascii_serialization())
    {
        return Err(runtime::ui_lang::tr_static("绘图工具只能使用当前客户端配置的 Somni 网关。", "The drawing tool can only use the Somni gateway configured in this client.", "La herramienta de dibujo solo puede usar el gateway de Somni configurado en este cliente.").into());
    }
    let key = config::managed_executor_api_key(obj).ok_or(runtime::ui_lang::tr_static("请先登录 Somni 账号。", "Sign in to your Somni account first.", "Primero inicia sesión en tu cuenta de Somni."))?;
    Ok((base, key))
}

#[tauri::command]
pub fn somni_image_settings() -> SomniImageSettings {
    settings_from_object(&config::load_object())
}

#[tauri::command]
pub fn somni_image_settings_set(
    enabled: bool,
    model: Option<String>,
    size: Option<String>,
    quality: Option<String>,
) -> Result<SomniImageSettings, String> {
    let settings = somni_image_settings();
    if let Some(model) = model.as_deref().filter(|model| !model.trim().is_empty()) {
        if !settings
            .models
            .iter()
            .any(|candidate| candidate == model.trim())
        {
            return Err(runtime::ui_lang::tr_static("所选绘图模型不在当前账号的可用模型列表中，请先同步模型。", "The selected drawing model is not available to this account. Sync your models first.", "El modelo de dibujo elegido no está disponible para esta cuenta. Sincroniza primero los modelos.").into());
        }
    }
    // Absent keeps the saved size; validate against the model being saved.
    let size = size.map(|size| size.trim().to_string()).filter(|size| !size.is_empty());
    let quality = quality.map(|quality| quality.trim().to_string()).filter(|quality| !quality.is_empty());
    let target = model.as_deref().map(str::trim).filter(|m| !m.is_empty())
        .or(settings.model.as_deref()).unwrap_or("gpt-image-2");
    if let Some(size) = &size {
        api::validate_image_size(target, size)?;
    }
    if let Some(quality) = &quality {
        api::validate_image_quality(target, quality)?;
    }
    config::set_somni_image_preferences(enabled, model, size, quality)?;
    Ok(somni_image_settings())
}

pub(crate) fn tool_available() -> bool {
    somni_image_settings().available
}

/// Resolve once before the figure's first paid request. Generation then uses
/// this same account connection even if Settings changes during vision probes.
pub(crate) struct PreparedFigureImage {
    pub identity: runtime::figures::ModelIdentity,
    client: ImageApiClient,
    request: ImageGenerationRequest,
}

/// `size`/`quality` are the task's frozen choices; `None` keeps the historical
/// 1024×1024 with no `quality` for tasks created before they were selectable.
pub(crate) fn prepare_figure_image(prompt: String, model: Option<String>, size: Option<String>, quality: Option<String>) -> Result<PreparedFigureImage, String> {
    let object = config::load_object();
    let settings = settings_from_object(&object);
    if !settings.available { return Err("SomniImage is not available; configure it in Settings or import an image".into()); }
    let model = model.or(settings.model).ok_or("SomniImage has no model")?;
    if !settings.models.contains(&model) { return Err("SomniImage model is no longer available".into()); }
    let (base, key) = managed_credentials(&object)?;
    let identity = runtime::figures::ModelIdentity {
        model: model.clone(), provider: "somni-image".into(), endpoint: base.clone(), transport: "images_generations".into(),
        signature: runtime::figures::hash(format!("image|{model}|{base}|figure-image-v1").as_bytes()),
    };
    let size = size.unwrap_or_else(|| api::DEFAULT_IMAGE_SIZE.into());
    let quality = quality.as_deref().and_then(request_quality);
    let request = ImageGenerationRequest { model, prompt, size, quality, n: 1 };
    request.validate()?;
    Ok(PreparedFigureImage { identity, client: ImageApiClient::new(&base, key)?, request })
}

impl PreparedFigureImage {
    pub fn set_prompt(&mut self, prompt: String) -> Result<(), String> {
        let mut request = self.request.clone();
        request.prompt = prompt;
        request.validate()?;
        self.request = request;
        Ok(())
    }
    pub fn edit(&self, reference: ImageReference, mask: &api::ImageEditMask, cancelled: Arc<AtomicBool>) -> Result<api::ImageGenerationResult, String> {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
        runtime.block_on(async {
            tokio::select! {
                biased;
                () = wait_for_cancel(&cancelled) => Err(runtime::ui_lang::tr_static("图片修改已取消；服务器可能仍在处理，请先核对账户用量。", "The image edit was canceled; the server may still be processing it. Check your account usage first.", "Se canceló la edición de la imagen; es posible que el servidor siga procesándola. Revisa primero el uso de tu cuenta.").into()),
                result = self.client.edit(&self.request, reference, mask) => result,
            }
        })
    }
    pub fn generate(&self, workspace: &Path, figure_id: &str, cancelled: Arc<AtomicBool>) -> Result<Value, String> {
        let workspace = workspace.canonicalize().map_err(|e| e.to_string())?;
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
        let result = runtime.block_on(generate_with_cancel(&self.client, &self.request, Vec::new(), &cancelled))?;
        let run_id: String = rand::thread_rng().sample_iter(&Alphanumeric).take(24).map(char::from).collect();
        let directory = runtime::figures::directory(&workspace, figure_id)?;
        save_result_in_directory(&workspace, &directory, &run_id, &self.request, &[], &[], result)
    }
}

pub(crate) fn prepare_figure_edit(prompt: String, model: Option<String>, quality: Option<String>) -> Result<PreparedFigureImage, String> {
    let mut prepared = prepare_figure_image(prompt, model, None, quality)?;
    prepared.request.size = "auto".into();
    prepared.identity.transport = "images_edits".into();
    Ok(prepared)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ImageToolInput {
    prompt: String,
    #[serde(default)]
    files: Vec<String>,
    model: Option<String>,
    size: Option<String>,
    quality: Option<String>,
    #[serde(default = "one")]
    n: u8,
}

fn one() -> u8 {
    1
}

pub(crate) fn execute_tool(
    workspace: &Path,
    input: &str,
    cancelled: Arc<AtomicBool>,
) -> Result<String, String> {
    let input: ImageToolInput =
        serde_json::from_str(input).map_err(|error| runtime::tr!("绘图参数无效：{error}", "Invalid drawing parameters: {error}", "Parámetros de dibujo no válidos: {error}"))?;
    let obj = config::load_object();
    let settings = settings_from_object(&obj);
    if !settings.enabled {
        return Err(runtime::ui_lang::tr_static("Somni 绘图已关闭，请在设置 > 模型中开启。", "Somni drawing is turned off. Turn it on in Settings > Models.", "El dibujo de Somni está desactivado. Actívalo en Ajustes > Modelos.").into());
    }
    let model = input
        .model
        .or(settings.model)
        .ok_or(runtime::ui_lang::tr_static("请在设置 > 模型中同步并选择绘图模型。", "Sync and choose a drawing model in Settings > Models.", "Sincroniza y elige un modelo de dibujo en Ajustes > Modelos."))?;
    if !settings.models.contains(&model) {
        return Err(runtime::ui_lang::tr_static("绘图模型不可用，请在设置 > 模型中重新同步。", "Drawing model unavailable. Sync again in Settings > Models.", "Modelo no disponible para dibujar. Vuelve a sincronizar en Ajustes > Modelos.").into());
    }
    let (base, key) = managed_credentials(&obj)?;
    let workspace = workspace
        .canonicalize()
        .map_err(|_| runtime::ui_lang::tr_static("当前项目目录不可用。", "The current project folder is unavailable.", "La carpeta del proyecto actual no está disponible."))?;
    if !workspace.is_dir() {
        return Err(runtime::ui_lang::tr_static("绘图需要有效的当前项目目录。", "Drawing needs a valid current project folder.", "Para dibujar hace falta una carpeta de proyecto actual válida.").into());
    }
    // The model names a size only when the user asked; otherwise the user's
    // Settings choice applies (checked again below against this model).
    let size = input
        .size
        .map(|size| size.trim().to_string())
        .filter(|size| !size.is_empty())
        .unwrap_or_else(|| size_for_model(Some(&model), Some(&settings.size)));
    // Same rule for quality: the Settings default unless the user asked.
    let quality = input
        .quality
        .map(|quality| quality.trim().to_string())
        .filter(|quality| !quality.is_empty())
        .or_else(|| request_quality(&quality_for_model(Some(&model), Some(&settings.quality))));
    let request = ImageGenerationRequest {
        model,
        prompt: input.prompt.trim().into(),
        size,
        quality,
        n: input.n,
    };
    request.validate()?;
    let (references, uploads) = reference_images(&workspace, &input.files)?;
    let client = ImageApiClient::new(&base, key)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| runtime::tr!("无法启动绘图请求：{error}", "Could not start the drawing request: {error}", "No se pudo iniciar la solicitud de dibujo: {error}"))?;
    let result = runtime.block_on(generate_with_cancel(
        &client, &request, references, &cancelled,
    ))?;
    let run_id: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(24)
        .map(char::from)
        .collect();
    finish_generation(&workspace, &run_id, &request, &input.files, &uploads, result, &cancelled)
}

/// The service has returned (and billed) these images. A cancel that lands
/// after that point must not discard them: save first, then report the cancel
/// with the saved paths so the user can still find what they paid for.
fn finish_generation(
    workspace: &Path,
    run_id: &str,
    request: &ImageGenerationRequest,
    files: &[String],
    uploads: &[Value],
    result: api::ImageGenerationResult,
    cancelled: &AtomicBool,
) -> Result<String, String> {
    let output = save_result(workspace, run_id, request, files, uploads, result)?;
    if cancelled.load(Ordering::SeqCst) {
        let paths = output["images"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|image| image["path"].as_str())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(runtime::tr!(
            "绘图任务已取消，但服务器已返回图片，已保存到：{paths}",
            "The drawing task was canceled after the service returned images; they were saved to: {paths}",
            "La tarea de dibujo se canceló después de que el servicio devolviera las imágenes; se guardaron en: {paths}"
        ));
    }
    serde_json::to_string_pretty(&output).map_err(|error| error.to_string())
}

async fn generate_with_cancel(
    client: &ImageApiClient,
    request: &ImageGenerationRequest,
    references: Vec<ImageReference>,
    cancelled: &AtomicBool,
) -> Result<api::ImageGenerationResult, String> {
    tokio::select! {
        biased;
        () = wait_for_cancel(cancelled) => Err(runtime::ui_lang::tr_static("绘图请求已取消；服务器可能仍在生成，请先核对账户用量再重新提交。", "The drawing request was canceled; the server may still be generating. Check your account usage before submitting again.", "Se canceló la solicitud de dibujo; es posible que el servidor siga generando. Revisa el uso de tu cuenta antes de volver a enviarla.").into()),
        result = client.generate(request, references) => result,
    }
}

async fn wait_for_cancel(cancelled: &AtomicBool) {
    while !cancelled.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Project references, downscaled to `api::REFERENCE_MAX_EDGE` before upload.
/// The second value records each upload for `generation.json`, so the audit
/// shows when the service saw a smaller copy than the project file.
fn reference_images(workspace: &Path, files: &[String]) -> Result<(Vec<ImageReference>, Vec<Value>), String> {
    if files.len() > 16 {
        return Err(runtime::ui_lang::tr_static("每次最多使用 16 张项目内参考图片。", "Use at most 16 reference images from the project at a time.", "Usa como máximo 16 imágenes de referencia del proyecto cada vez.").into());
    }
    let mut total = 0_u64;
    let mut uploads = Vec::with_capacity(files.len());
    let references = files
        .iter()
        .enumerate()
        .map(|(index, file)| {
            let path = workspace
                .join(file)
                .canonicalize()
                .map_err(|_| runtime::tr!("参考图片不存在：{file}", "Reference image not found: {file}", "No se encontró la imagen de referencia: {file}"))?;
            if !path.starts_with(workspace) || !path.is_file() {
                return Err(runtime::ui_lang::tr_static("参考图片必须位于当前项目内。", "Reference images must be inside the current project.", "Las imágenes de referencia deben estar dentro del proyecto actual.").into());
            }
            let size = fs::metadata(&path)
                .map_err(|error| error.to_string())?
                .len();
            total = total.saturating_add(size);
            if size > api::MAX_IMAGE_BYTES as u64 || total > 64 * 1024 * 1024 {
                return Err(runtime::ui_lang::tr_static("参考图片过大；单张最多 32 MB，总计最多 64 MB。", "Reference images are too large: at most 32 MB each and 64 MB in total.", "Las imágenes de referencia son demasiado grandes: como máximo 32 MB cada una y 64 MB en total.").into());
            }
            let original =
                api::validate_image_bytes(fs::read(&path).map_err(|error| error.to_string())?)?;
            let (width, height) = (original.width, original.height);
            let (image, resized) = api::downscale_reference(original, api::REFERENCE_MAX_EDGE)?;
            uploads.push(json!({ "path": file, "width": width, "height": height,
                "uploadWidth": image.width, "uploadHeight": image.height, "resized": resized }));
            Ok(ImageReference {
                name: format!("reference-{}.{}", index + 1, image.extension),
                image,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok((references, uploads))
}

fn artifact_directory(workspace: &Path, run_id: &str) -> Result<PathBuf, String> {
    let mut directory = workspace.to_path_buf();
    for component in [".somniq", "artifacts", "somni-images", run_id] {
        directory.push(component);
        if !directory.exists() {
            fs::create_dir(&directory).map_err(|error| error.to_string())?;
        }
        let canonical = directory
            .canonicalize()
            .map_err(|error| error.to_string())?;
        if !canonical.starts_with(workspace) {
            return Err(runtime::ui_lang::tr_static("图片保存目录不能指向项目外部。", "The image save folder must not point outside the project.", "La carpeta donde se guardan las imágenes no puede estar fuera del proyecto.").into());
        }
        directory = canonical;
    }
    Ok(directory)
}

fn save_result(
    workspace: &Path,
    run_id: &str,
    request: &ImageGenerationRequest,
    files: &[String],
    uploads: &[Value],
    result: api::ImageGenerationResult,
) -> Result<Value, String> {
    let directory = artifact_directory(workspace, run_id)?;
    save_result_in_directory(workspace, &directory, run_id, request, files, uploads, result)
}

fn save_result_in_directory(
    workspace: &Path,
    directory: &Path,
    run_id: &str,
    request: &ImageGenerationRequest,
    files: &[String],
    uploads: &[Value],
    result: api::ImageGenerationResult,
) -> Result<Value, String> {
    let mut images = Vec::new();
    let mut shortfall = None;
    for (index, image) in result.images.into_iter().enumerate() {
        let path = directory.join(format!("image-{}.{}", index + 1, image.extension));
        fs::write(&path, &image.bytes).map_err(|error| runtime::tr!("保存生成图片失败：{error}", "Saving the generated image failed: {error}", "No se pudo guardar la imagen generada: {error}"))?;
        if shortfall.is_none() && api::resolution_shortfall(&request.size, (image.width, image.height)) {
            shortfall = Some((image.width, image.height));
        }
        images.push(json!({ "path": path.strip_prefix(workspace).map_err(|error| error.to_string())?.to_string_lossy().replace('\\', "/"),
            "width": image.width, "height": image.height, "sizeBytes": image.bytes.len(),
            "mimeType": image.mime_type, "sha256": format!("{:x}", Sha256::digest(&image.bytes)),
            "revisedPrompt": image.revised_prompt }));
    }
    // The gateway may silently cap resolution (the Plus channel returned
    // ~1.57 MP for every size). Say so instead of letting a 4K request pass
    // as a 4K result; the chat model reads this field from the tool output.
    let size_note = shortfall.map(|(width, height)| runtime::tr!(
        "请求尺寸为 {}，绘图服务实际返回 {width}×{height}；当前通道可能限制了输出分辨率，请如实告知用户实际尺寸。",
        "Requested {} but the drawing service returned {width}×{height}; the current channel may cap output resolution. Tell the user the actual size.",
        "Se pidió {} pero el servicio de dibujo devolvió {width}×{height}; el canal actual puede limitar la resolución. Indica al usuario el tamaño real.",
        request.size.replace('x', "×")
    ));
    let output = json!({ "provider": "somni", "status": "completed", "requestId": run_id,
        "model": request.model, "prompt": request.prompt, "size": request.size, "quality": request.quality,
        "referenceFiles": files, "referenceUploads": uploads, "images": images, "sizeNote": size_note, "usage": result.usage,
        "createdAt": runtime::now_iso8601() });
    runtime::write_file_atomically(
        &directory.join("generation.json"),
        &serde_json::to_vec_pretty(&output).map_err(|error| error.to_string())?,
    )
    .map_err(|error| runtime::tr!("图片已保存，但生成记录保存失败：{error}", "The image was saved, but saving its generation record failed: {error}", "La imagen se guardó, pero no se pudo guardar su registro de generación: {error}"))?;
    Ok(output)
}

#[cfg(test)]
#[path = "tests/image_api.rs"]
mod tests;
