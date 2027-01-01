import { invoke } from "./transport";

export type OcrPack = "small" | "orientation";
export type OcrStatus = { bundled: boolean } & Record<OcrPack, { installed: boolean; enabled: boolean }>;

export const ocrModelsStatus = () => invoke<OcrStatus>("ocr_models_status");
export const setOcrModel = (pack: OcrPack, enabled: boolean, allowDownload: boolean) =>
  invoke<OcrStatus>("ocr_model_set", { pack, enabled, allowDownload });
