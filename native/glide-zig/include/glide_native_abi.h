/*
 * Vouy Glide Native C ABI (Version 1)
 *
 * Ownership & Thread-Safety Contract:
 * 1. Every GlideBuffer returned with non-null `ptr` is owned by the caller and
 *    MUST be released exactly once via `glide_buffer_free(&buf)`.
 * 2. Every GlideCancelToken created by `glide_cancel_token_create()` MUST be
 *    destroyed via `glide_cancel_token_destroy(tok)`. `glide_cancel_token_cancel`
 *    and `glide_cancel_token_is_cancelled` are lock-free and thread-safe.
 * 3. Capture pool handles (`GlideCapturePool*`) are thread-confined (single
 *    owning capture worker thread) and reuse backing memory across frames.
 * 4. Input functions (`glide_input_*`) track every held button and virtual key
 *    atomically. Callers MUST invoke `glide_input_release_all()` on any error,
 *    cancellation, or user takeover to guarantee zero stuck inputs.
 * 5. All functions check `GLIDE_NATIVE_ABI_VERSION` and return explicit
 *    `GlideStatus` error codes; none panic across the FFI boundary.
 */

#ifndef GLIDE_NATIVE_ABI_H
#define GLIDE_NATIVE_ABI_H

#include <stdint.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

#define GLIDE_NATIVE_ABI_VERSION 1u

typedef enum GlideStatus {
    GLIDE_OK = 0,
    GLIDE_ERR_INVALID_ARG = 1,
    GLIDE_ERR_CANCELLED = 2,
    GLIDE_ERR_OUT_OF_MEMORY = 3,
    GLIDE_ERR_UNSUPPORTED = 4,
    GLIDE_ERR_PLATFORM = 5,
    GLIDE_ERR_STALE = 6,
    GLIDE_ERR_PRIVILEGE = 7
} GlideStatus;

typedef struct GlideBuffer {
    uint8_t *ptr;
    size_t len;
    size_t cap;
    uint32_t owner_tag;
} GlideBuffer;

typedef struct GlideRect {
    int32_t x;
    int32_t y;
    int32_t w;
    int32_t h;
} GlideRect;

typedef struct GlideDisplayInfo {
    uint64_t display_id;
    int32_t origin_x;
    int32_t origin_y;
    int32_t pixel_w;
    int32_t pixel_h;
    uint32_t dpi_x;
    uint32_t dpi_y;
    uint8_t is_primary;
    uint8_t _pad[7];
} GlideDisplayInfo;

typedef struct GlideFrameMeta {
    uint64_t frame_id;
    uint64_t timestamp_ms;
    uint64_t display_id;
    int32_t origin_x;
    int32_t origin_y;
    uint32_t pixel_w;
    uint32_t pixel_h;
    uint32_t encoded_w;
    uint32_t encoded_h;
    uint32_t dpi_x;
    uint32_t dpi_y;
    uint64_t dhash;
    float changed_ratio;
    uint32_t dirty_count;
} GlideFrameMeta;

typedef struct GlideCancelToken GlideCancelToken;
typedef struct GlideCapturePool GlideCapturePool;

/* ABI version & lifecycle */
uint32_t glide_native_abi_version(void);
void glide_buffer_free(GlideBuffer *buf);

/* Lock-free cancellation token */
GlideCancelToken *glide_cancel_token_create(void);
void glide_cancel_token_cancel(GlideCancelToken *tok);
void glide_cancel_token_reset(GlideCancelToken *tok);
int32_t glide_cancel_token_is_cancelled(const GlideCancelToken *tok);
void glide_cancel_token_destroy(GlideCancelToken *tok);

/* Pixel conversion, downscale, dHash, dirty-rect diff */
int32_t glide_bgra_to_rgb24(
    const uint8_t *src_bgra,
    uint32_t width,
    uint32_t height,
    uint8_t *dst_rgb,
    size_t dst_cap,
    const GlideCancelToken *cancel
);

int32_t glide_downscale_bgra(
    const uint8_t *src_bgra,
    uint32_t src_w,
    uint32_t src_h,
    uint8_t *dst_bgra,
    uint32_t dst_w,
    uint32_t dst_h,
    const GlideCancelToken *cancel
);

uint64_t glide_compute_dhash_bgra(
    const uint8_t *bgra,
    uint32_t width,
    uint32_t height
);

int32_t glide_diff_dirty_rects_bgra(
    const uint8_t *prev_bgra,
    const uint8_t *curr_bgra,
    uint32_t width,
    uint32_t height,
    uint32_t tile_size,
    uint8_t channel_threshold,
    GlideRect *out_rects,
    uint32_t max_rects,
    uint32_t *out_count,
    float *out_changed_ratio
);

/* Coordinate transforms (multi-monitor, negative origins, virtual desktop) */
int32_t glide_image_to_desktop_px(
    double norm_x,
    double norm_y,
    int32_t origin_x,
    int32_t origin_y,
    uint32_t pixel_w,
    uint32_t pixel_h,
    int32_t *out_x,
    int32_t *out_y
);

int32_t glide_desktop_to_vdesk_abs(
    int32_t desktop_x,
    int32_t desktop_y,
    int32_t vdesk_x,
    int32_t vdesk_y,
    int32_t vdesk_w,
    int32_t vdesk_h,
    int32_t *out_abs_x,
    int32_t *out_abs_y
);

/* Display enumeration & reusable capture pool */
int32_t glide_enum_displays(
    GlideDisplayInfo *out_displays,
    uint32_t max_displays,
    uint32_t *out_count
);

GlideCapturePool *glide_capture_pool_create(void);
void glide_capture_pool_destroy(GlideCapturePool *pool);

int32_t glide_capture_pool_grab(
    GlideCapturePool *pool,
    uint64_t display_id,
    uint32_t max_width,
    const GlideCancelToken *cancel,
    GlideFrameMeta *out_meta,
    GlideRect *out_dirty_rects,
    uint32_t max_dirty_rects,
    GlideBuffer *out_bgra_copy
);

/* Low-level input with held-input tracking & guaranteed release-all */
int32_t glide_input_move_px(int32_t desktop_x, int32_t desktop_y, const GlideCancelToken *cancel);
int32_t glide_input_mouse_button(uint32_t button, int32_t down, const GlideCancelToken *cancel);
int32_t glide_input_click_px(int32_t desktop_x, int32_t desktop_y, uint32_t button, int32_t double_click, const GlideCancelToken *cancel);
int32_t glide_input_wheel(int32_t delta_y, const GlideCancelToken *cancel);
int32_t glide_input_key(uint16_t vk, int32_t down, const GlideCancelToken *cancel);
uint32_t glide_input_held_count(void);
int32_t glide_input_release_all(void);

#ifdef __cplusplus
}
#endif

#endif /* GLIDE_NATIVE_ABI_H */
