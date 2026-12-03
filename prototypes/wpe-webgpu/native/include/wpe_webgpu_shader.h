#ifndef WPE_WEBGPU_SHADER_H
#define WPE_WEBGPU_SHADER_H

#include "wpe_webgpu_native.h"
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct wpe_webgpu_shader_module wpe_webgpu_shader_module;

enum {
    WPE_WEBGPU_SHADER_MESSAGE_ERROR = 1,
    WPE_WEBGPU_SHADER_MESSAGE_WARNING = 2,
    WPE_WEBGPU_SHADER_MESSAGE_INFO = 3
};

typedef struct wpe_webgpu_shader_message {
    const uint8_t *text;
    size_t text_length;
    uint32_t kind;
    uint64_t line_number;
    uint64_t line_position;
    uint64_t offset;
    uint64_t length;
} wpe_webgpu_shader_message;

/* Creates an owning WGSL shader module. The source is UTF-8, borrowed only
 * for this call, and need not be NUL-terminated. NULL on invalid input,
 * validation failure or device loss. */
wpe_webgpu_shader_module *wpe_webgpu_shader_module_create(const wpe_webgpu_device *, const uint8_t *source, size_t length);

/* Compiler diagnostics for an accepted module. Count is zero for NULL.
 * Message returns false for NULL or an invalid index. Text is UTF-8, not
 * necessarily NUL-terminated, and borrowed until module release. Locations
 * use UTF-16 code units: line number and position are 1-based, offset is
 * 0-based. All location fields are zero when no location is available. */
size_t wpe_webgpu_shader_module_message_count(const wpe_webgpu_shader_module *);
bool wpe_webgpu_shader_module_message(const wpe_webgpu_shader_module *, size_t index, wpe_webgpu_shader_message *out);

/* Consumes the owning handle exactly once. NULL is a no-op. Serialize
 * related operations and never pass released handles. */
void wpe_webgpu_shader_module_release(wpe_webgpu_shader_module *);

#ifdef __cplusplus
}
#endif

#endif /* WPE_WEBGPU_SHADER_H */
