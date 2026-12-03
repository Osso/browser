#include <drm_fourcc.h>
#include <gbm.h>

#include <fcntl.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>

static void require(int condition, const char *message) {
  if (!condition) {
    fprintf(stderr, "fixture: %s\n", message);
    exit(1);
  }
}

static void check_consumer(const char *consumer, int render_fd,
                           struct gbm_bo *bo, const char *expected,
                           int expected_exit) {
  int dma_fd = gbm_bo_get_fd_for_plane(bo, 0);
  require(dma_fd >= 0, "export failed");
  char render[16], dma[16], format[16], width[16], height[16], stride[16],
      offset[16], modifier[32];
  snprintf(render, sizeof(render), "%d", render_fd);
  snprintf(dma, sizeof(dma), "%d", dma_fd);
  snprintf(format, sizeof(format), "0x%08" PRIx32, gbm_bo_get_format(bo));
  snprintf(width, sizeof(width), "%u", gbm_bo_get_width(bo));
  snprintf(height, sizeof(height), "%u", gbm_bo_get_height(bo));
  snprintf(stride, sizeof(stride), "%u", gbm_bo_get_stride_for_plane(bo, 0));
  snprintf(offset, sizeof(offset), "%u", gbm_bo_get_offset(bo, 0));
  snprintf(modifier, sizeof(modifier), "0x%016" PRIx64,
           gbm_bo_get_modifier(bo));
  pid_t child = fork();
  require(child >= 0, "fork failed");
  if (child == 0) {
    if (fcntl(render_fd, F_SETFD, 0) < 0 || fcntl(dma_fd, F_SETFD, 0) < 0)
      _exit(125);
    execl(consumer, consumer, render, dma, format, width, height, stride,
          offset, modifier, expected, (char *)NULL);
    _exit(125);
  }
  close(dma_fd);
  int status;
  require(waitpid(child, &status, 0) == child, "waitpid failed");
  require(WIFEXITED(status) && WEXITSTATUS(status) == expected_exit,
          "unexpected consumer exit status");
}

static void test_format(const char *consumer, int render_fd,
                        struct gbm_device *gbm, uint32_t format) {
  const uint64_t linear = DRM_FORMAT_MOD_LINEAR;
  const uint32_t width = 17, height = 11;
  struct gbm_bo *bo = gbm_bo_create_with_modifiers2(
      gbm, width, height, format, &linear, 1, GBM_BO_USE_RENDERING);
  require(bo != NULL, "linear allocation failed");
  require(gbm_bo_get_plane_count(bo) == 1 && gbm_bo_get_modifier(bo) == linear,
          "unexpected plane count or modifier");
  uint32_t map_stride;
  void *map_data;
  uint8_t *pixels = gbm_bo_map(bo, 0, 0, width, height, GBM_BO_TRANSFER_WRITE,
                               &map_stride, &map_data);
  require(pixels != NULL, "map failed");
  for (uint32_t y = 0; y < height; ++y) {
    for (uint32_t x = 0; x < width; ++x) {
      uint8_t *p = pixels + y * map_stride + x * 4;
      int center = x == width / 2 && y == height / 2;
      p[0] = center ? (format == DRM_FORMAT_ABGR8888 ? 0x21 : 0xc3) : 0;
      p[1] = center ? 0x65 : 0;
      p[2] = center ? (format == DRM_FORMAT_ABGR8888 ? 0xc3 : 0x21) : 0;
      p[3] = center ? 0x87 : 0xff;
    }
  }
  gbm_bo_unmap(bo, map_data);
  printf("fixture FourCC=0x%08" PRIx32 "\n", format);
  fflush(stdout);
  check_consumer(consumer, render_fd, bo, "0x2165c387", 0);
  check_consumer(consumer, render_fd, bo, "0xc3652187", 1);
  gbm_bo_destroy(bo);
}

int main(int argc, char **argv) {
  require(argc == 3, "usage: fixture CONSUMER RENDER_NODE");
  int render_fd = open(argv[2], O_RDWR | O_CLOEXEC);
  require(render_fd >= 0, "open render node failed");
  struct gbm_device *gbm = gbm_create_device(render_fd);
  require(gbm != NULL, "gbm_create_device failed");
  test_format(argv[1], render_fd, gbm, DRM_FORMAT_ABGR8888);
  test_format(argv[1], render_fd, gbm, DRM_FORMAT_ARGB8888);
  gbm_device_destroy(gbm);
  close(render_fd);
  return 0;
}
