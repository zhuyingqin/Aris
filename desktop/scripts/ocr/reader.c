// A disposable process keeps native inference out of the desktop address space.
// All inputs are local files staged under fixed ASCII names by the Rust host.
#include <rapidocrlite/rapidocrlite.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int recognize_page(rpocr_ocr *engine, int index) {
    char filename[32] = "input.ppm";
    if (index >= 0) snprintf(filename, sizeof(filename), "input-%03d.ppm", index);
    rpocr_image_buffer pixels = {0};
    int status = rpocr_load_ppm(filename, &pixels);
    if (status != RPOCR_OK) {
        fprintf(stderr, "%s\n", rpocr_last_error());
        rpocr_image_free(&pixels);
        return status;
    }
    rpocr_image image = {pixels.width, pixels.height, pixels.rgb};
    rpocr_result result = {0};
    status = rpocr_recognize(engine, &image, &result);
    if (status == RPOCR_OK) {
        if (index >= 0) printf("@page %d\n", index);
        for (size_t i = 0; i < result.count; i++) {
            const rpocr_text_box *box = &result.items[i];
            if (!box->text || !(box->confidence >= 0.5f && box->confidence <= 1.0f)) continue;
            /* Fixed numeric prefix; text cannot inject another record. */
            printf("%d %d %d %d %d\t", box->bbox_x, box->bbox_y, box->bbox_w, box->bbox_h,
                   (int)(box->confidence * 1000.0f + 0.5f));
            for (const unsigned char *p = (const unsigned char *)box->text; *p; ++p)
                putchar(*p < 32 ? ' ' : *p);
            putchar('\n');
        }
    } else {
        fprintf(stderr, "%s\n", rpocr_last_error());
    }
    rpocr_result_free(&result);
    rpocr_image_free(&pixels);
    return status;
}

int main(int argc, char **argv) {
    rpocr_options options;
    rpocr_options_init(&options);
    options.model_type = RPOCR_MODEL_PPOCR;
    options.backend = RPOCR_BACKEND_CPU;
    options.use_cls = 0;
    int count = 1;
    for (int i = 1; i < argc; ++i) {
        if (strcmp(argv[i], "--orientation") == 0) {
            options.use_cls = 1;
        } else if (strcmp(argv[i], "--batch") == 0 && i + 1 < argc) {
            char *end;
            long n = strtol(argv[++i], &end, 10);
            if (*end || n < 2 || n > 999) return 1;
            count = (int)n;
        } else {
            return 1;
        }
    }
    if (options.use_cls) {
        options.cls_model = "cls.onnx";
        options.cls_height = 80;
        options.cls_width = 160;
        options.cls_crop_long_lines = 0;
    }
    rpocr_ocr *engine = rpocr_create("det.onnx", "rec.onnx", "dict.txt", &options);
    if (!engine) {
        fprintf(stderr, "%s\n", rpocr_last_error());
        return 2;
    }
    int status = RPOCR_OK;
    for (int i = 0; i < count && status == RPOCR_OK; ++i) {
        status = recognize_page(engine, count == 1 ? -1 : i);
    }
    rpocr_destroy(engine);
    return status == RPOCR_OK ? 0 : 3;
}
