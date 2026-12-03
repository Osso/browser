#include <stdint.h>

struct frame;

/* Single-plane DRM layout. The fd is borrowed from the owning frame. */
struct frame_metadata {
    int fd;
    uint32_t format, width, height, offset, stride;
    uint64_t modifier;
};

int open_render_node(const char *path, uint32_t *major_id, uint32_t *minor_id);
struct frame *allocate_frame(int render_fd, uint32_t width, uint32_t height,
                             struct frame_metadata *metadata);
void destroy_frame(struct frame *frame);

/* Consumer owns neither the render fd nor the dma-buf fd. Caller supplies
 * width * height * 4 bytes for the RGBA8 verification readback. */
int egl_read_frame(int render_fd, const struct frame_metadata *metadata,
                   uint8_t *pixels);
