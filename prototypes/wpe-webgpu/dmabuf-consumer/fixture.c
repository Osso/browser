#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES3/gl3.h>

#include <GLES2/gl2ext.h>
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

static void render_fixture(EGLDisplay display, struct gbm_bo *bo) {
  int fd = gbm_bo_get_fd_for_plane(bo, 0);
  require(fd >= 0, "fixture export failed");
  const EGLAttrib attributes[] = {
      EGL_WIDTH,
      gbm_bo_get_width(bo),
      EGL_HEIGHT,
      gbm_bo_get_height(bo),
      EGL_LINUX_DRM_FOURCC_EXT,
      gbm_bo_get_format(bo),
      EGL_DMA_BUF_PLANE0_FD_EXT,
      fd,
      EGL_DMA_BUF_PLANE0_PITCH_EXT,
      gbm_bo_get_stride_for_plane(bo, 0),
      EGL_DMA_BUF_PLANE0_OFFSET_EXT,
      gbm_bo_get_offset(bo, 0),
      EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT,
      0,
      EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT,
      0,
      EGL_NONE,
  };
  EGLImage image = eglCreateImage(display, EGL_NO_CONTEXT,
                                  EGL_LINUX_DMA_BUF_EXT, NULL, attributes);
  close(fd);
  require(image != EGL_NO_IMAGE, "fixture EGLImage import failed");
  PFNGLEGLIMAGETARGETTEXTURE2DOESPROC attach =
      (PFNGLEGLIMAGETARGETTEXTURE2DOESPROC)eglGetProcAddress(
          "glEGLImageTargetTexture2DOES");
  require(attach != NULL, "fixture texture attach unavailable");
  GLuint texture, framebuffer;
  glGenTextures(1, &texture);
  glBindTexture(GL_TEXTURE_2D, texture);
  attach(GL_TEXTURE_2D, image);
  glGenFramebuffers(1, &framebuffer);
  glBindFramebuffer(GL_FRAMEBUFFER, framebuffer);
  glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D,
                         texture, 0);
  require(glCheckFramebufferStatus(GL_FRAMEBUFFER) == GL_FRAMEBUFFER_COMPLETE,
          "fixture framebuffer incomplete");
  glDisable(GL_DITHER);
  glClearColor(0, 0, 0, 1);
  glClear(GL_COLOR_BUFFER_BIT);
  glEnable(GL_SCISSOR_TEST);
  glScissor(gbm_bo_get_width(bo) / 2, gbm_bo_get_height(bo) / 2, 1, 1);
  glClearColor(0x21 / 255.0f, 0x65 / 255.0f, 0xc3 / 255.0f, 0x87 / 255.0f);
  glClear(GL_COLOR_BUFFER_BIT);
  glDisable(GL_SCISSOR_TEST);
  glFinish();
  require(glGetError() == GL_NO_ERROR, "fixture rendering failed");
  glDeleteFramebuffers(1, &framebuffer);
  glDeleteTextures(1, &texture);
  require(eglDestroyImage(display, image), "fixture image destruction failed");
}

static void test_format(const char *consumer, int render_fd,
                        struct gbm_device *gbm, EGLDisplay display,
                        uint32_t format) {
  const uint64_t linear = DRM_FORMAT_MOD_LINEAR;
  const uint32_t width = 17, height = 11;
  struct gbm_bo *bo = gbm_bo_create_with_modifiers2(
      gbm, width, height, format, &linear, 1, GBM_BO_USE_RENDERING);
  require(bo != NULL, "linear allocation failed");
  require(gbm_bo_get_plane_count(bo) == 1 && gbm_bo_get_modifier(bo) == linear,
          "unexpected plane count or modifier");
  render_fixture(display, bo);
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
  EGLDisplay display = eglGetPlatformDisplay(EGL_PLATFORM_GBM_KHR, gbm, NULL);
  require(display != EGL_NO_DISPLAY && eglInitialize(display, NULL, NULL),
          "fixture EGL initialization failed");
  require(eglBindAPI(EGL_OPENGL_ES_API), "fixture EGL API binding failed");
  const EGLint config_attributes[] = {EGL_SURFACE_TYPE, 0, EGL_RENDERABLE_TYPE,
                                      EGL_OPENGL_ES3_BIT, EGL_NONE};
  EGLConfig config;
  EGLint count;
  require(eglChooseConfig(display, config_attributes, &config, 1, &count) &&
              count == 1,
          "fixture EGL config unavailable");
  const EGLint context_attributes[] = {EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE};
  EGLContext context =
      eglCreateContext(display, config, EGL_NO_CONTEXT, context_attributes);
  require(context != EGL_NO_CONTEXT &&
              eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, context),
          "fixture context unavailable");
  int consumer_render_fd = open(argv[2], O_RDWR | O_CLOEXEC);
  require(consumer_render_fd >= 0,
          "open independent consumer render node failed");
  test_format(argv[1], consumer_render_fd, gbm, display, DRM_FORMAT_ABGR8888);
  test_format(argv[1], consumer_render_fd, gbm, display, DRM_FORMAT_ARGB8888);
  close(consumer_render_fd);
  require(
      eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT),
      "fixture context release failed");
  require(eglDestroyContext(display, context) && eglTerminate(display),
          "fixture EGL cleanup failed");
  gbm_device_destroy(gbm);
  close(render_fd);
  return 0;
}
