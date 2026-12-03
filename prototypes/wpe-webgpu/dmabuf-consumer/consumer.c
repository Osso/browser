#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES3/gl3.h>

#include <GLES2/gl2ext.h>
#include <drm_fourcc.h>
#include <gbm.h>
#include <xf86drm.h>

#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <limits.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

struct fixture {
  int render_fd, dma_fd;
  uint32_t fourcc, width, height, stride, offset;
  uint64_t modifier;
  uint32_t rgba;
};

static void fail(const char *message) {
  fprintf(stderr, "ERROR: %s\n", message);
  exit(3);
}

static void egl_check(int success, const char *operation) {
  if (!success) {
    fprintf(stderr, "ERROR: %s: EGL 0x%04x\n", operation, eglGetError());
    exit(3);
  }
}

static void gl_check(const char *operation) {
  GLenum error = glGetError();
  if (error != GL_NO_ERROR) {
    fprintf(stderr, "ERROR: %s: GL 0x%04x\n", operation, error);
    exit(3);
  }
}

static void usage(void) {
  fprintf(stderr, "usage: consumer RENDER_FD DMA_FD FOURCC WIDTH HEIGHT STRIDE "
                  "OFFSET MODIFIER RRGGBBAA\n"
                  "numeric arguments are decimal or 0x-prefixed hex; FourCC "
                  "must be AB24 or AR24 (numeric)\n");
  exit(2);
}

static uint64_t number(const char *text, uint64_t max) {
  char *end;
  if (*text < '0' || *text > '9')
    usage();
  int base = strncmp(text, "0x", 2) == 0 ? 16 : 10;
  errno = 0;
  uint64_t value = strtoull(text, &end, base);
  if (errno || *end || value > max)
    usage();
  return value;
}

static struct fixture parse(int argc, char **argv) {
  if (argc != 10)
    usage();
  struct fixture fixture = {
      .render_fd = number(argv[1], INT_MAX),
      .dma_fd = number(argv[2], INT_MAX),
      .fourcc = number(argv[3], UINT32_MAX),
      .width = number(argv[4], 8192),
      .height = number(argv[5], 8192),
      .stride = number(argv[6], INT_MAX),
      .offset = number(argv[7], INT_MAX),
      .modifier = number(argv[8], UINT64_MAX),
      .rgba = number(argv[9], UINT32_MAX),
  };
  if (!fixture.width || !fixture.height || !fixture.stride ||
      fixture.modifier == DRM_FORMAT_MOD_INVALID ||
      (fixture.fourcc != DRM_FORMAT_ABGR8888 &&
       fixture.fourcc != DRM_FORMAT_ARGB8888) ||
      (fixture.modifier == DRM_FORMAT_MOD_LINEAR &&
       fixture.stride < fixture.width * 4) ||
      fixture.render_fd < 3 || fixture.dma_fd < 3 ||
      fixture.render_fd == fixture.dma_fd ||
      fcntl(fixture.dma_fd, F_GETFD) < 0 ||
      drmGetNodeTypeFromFd(fixture.render_fd) != DRM_NODE_RENDER)
    usage();
  return fixture;
}

static int has_extension(const char *list, const char *name) {
  size_t length = strlen(name);
  if (!list)
    return 0;
  for (const char *p = list; (p = strstr(p, name)); p += length) {
    if ((p == list || p[-1] == ' ') && (p[length] == ' ' || !p[length]))
      return 1;
  }
  return 0;
}

static EGLImage create_image(EGLDisplay display, struct fixture f) {
  const char *extensions = eglQueryString(display, EGL_EXTENSIONS);
  if (!has_extension(extensions, "EGL_EXT_image_dma_buf_import") ||
      !has_extension(extensions, "EGL_EXT_image_dma_buf_import_modifiers"))
    fail("required dma-buf import extensions unavailable");
  // The EXT attributes are 32-bit words, including both halves of the modifier.
  const EGLAttrib attributes[] = {
      EGL_WIDTH,
      f.width,
      EGL_HEIGHT,
      f.height,
      EGL_LINUX_DRM_FOURCC_EXT,
      f.fourcc,
      EGL_DMA_BUF_PLANE0_FD_EXT,
      f.dma_fd,
      EGL_DMA_BUF_PLANE0_PITCH_EXT,
      f.stride,
      EGL_DMA_BUF_PLANE0_OFFSET_EXT,
      f.offset,
      EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT,
      (EGLint)(uint32_t)f.modifier,
      EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT,
      (EGLint)(uint32_t)(f.modifier >> 32),
      EGL_NONE,
  };
  EGLImage image = eglCreateImage(display, EGL_NO_CONTEXT,
                                  EGL_LINUX_DMA_BUF_EXT, NULL, attributes);
  egl_check(image != EGL_NO_IMAGE, "eglCreateImage dma-buf import");
  return image;
}

static GLuint compile_shader(GLenum type, const char *source) {
  GLuint shader = glCreateShader(type);
  glShaderSource(shader, 1, &source, NULL);
  glCompileShader(shader);
  GLint success;
  glGetShaderiv(shader, GL_COMPILE_STATUS, &success);
  if (!success) {
    char log[1024];
    glGetShaderInfoLog(shader, sizeof(log), NULL, log);
    fail(log);
  }
  return shader;
}

static GLuint sampling_program(void) {
  GLuint vertex = compile_shader(
      GL_VERTEX_SHADER, "#version 300 es\n"
                        "void main() {\n"
                        "  vec2 p = vec2(float((gl_VertexID << 1) & 2), "
                        "float(gl_VertexID & 2));\n"
                        "  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);\n"
                        "}\n");
  GLuint fragment = compile_shader(
      GL_FRAGMENT_SHADER,
      "#version 300 es\n"
      "precision highp float;\n"
      "uniform highp sampler2D source;\n"
      "uniform ivec2 center;\n"
      "out vec4 color;\n"
      "void main() { color = texelFetch(source, center, 0); }\n");
  GLuint program = glCreateProgram();
  glAttachShader(program, vertex);
  glAttachShader(program, fragment);
  glLinkProgram(program);
  GLint success;
  glGetProgramiv(program, GL_LINK_STATUS, &success);
  if (!success) {
    char log[1024];
    glGetProgramInfoLog(program, sizeof(log), NULL, log);
    fail(log);
  }
  glDeleteShader(vertex);
  glDeleteShader(fragment);
  return program;
}

static uint32_t sample_image(EGLImage image, struct fixture f) {
  if (!has_extension((const char *)glGetString(GL_EXTENSIONS),
                     "GL_OES_EGL_image"))
    fail("GL_OES_EGL_image unavailable");
  PFNGLEGLIMAGETARGETTEXTURE2DOESPROC attach =
      (PFNGLEGLIMAGETARGETTEXTURE2DOESPROC)eglGetProcAddress(
          "glEGLImageTargetTexture2DOES");
  if (!attach)
    fail("glEGLImageTargetTexture2DOES unavailable");

  GLuint textures[2], framebuffer;
  glGenTextures(2, textures);
  glActiveTexture(GL_TEXTURE0);
  glBindTexture(GL_TEXTURE_2D, textures[0]);
  attach(GL_TEXTURE_2D, image);
  glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
  glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
  gl_check("attach imported texture");

  glBindTexture(GL_TEXTURE_2D, textures[1]);
  glTexStorage2D(GL_TEXTURE_2D, 1, GL_RGBA8, 1, 1);
  glGenFramebuffers(1, &framebuffer);
  glBindFramebuffer(GL_FRAMEBUFFER, framebuffer);
  glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D,
                         textures[1], 0);
  gl_check("create readback framebuffer");
  if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE)
    fail("incomplete readback framebuffer");

  GLuint program = sampling_program();
  glUseProgram(program);
  glUniform1i(glGetUniformLocation(program, "source"), 0);
  glUniform2i(glGetUniformLocation(program, "center"), f.width / 2,
              f.height / 2);
  glBindTexture(GL_TEXTURE_2D, textures[0]);
  glViewport(0, 0, 1, 1);
  glDisable(GL_DITHER);
  glDrawArrays(GL_TRIANGLES, 0, 3);
  uint8_t pixel[4];
  glReadPixels(0, 0, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, pixel);
  gl_check("draw and read center pixel");
  glDeleteProgram(program);
  glDeleteFramebuffers(1, &framebuffer);
  glDeleteTextures(2, textures);
  return ((uint32_t)pixel[0] << 24) | ((uint32_t)pixel[1] << 16) |
         ((uint32_t)pixel[2] << 8) | pixel[3];
}

static void timed_out(int signal_number) {
  (void)signal_number;
  _exit(124);
}

int main(int argc, char **argv) {
  signal(SIGALRM, timed_out);
  alarm(10);
  struct fixture f = parse(argc, argv);
  struct gbm_device *gbm = gbm_create_device(f.render_fd);
  if (!gbm)
    fail("gbm_create_device failed");
  EGLDisplay display = eglGetPlatformDisplay(EGL_PLATFORM_GBM_KHR, gbm, NULL);
  egl_check(display != EGL_NO_DISPLAY, "eglGetPlatformDisplay GBM");
  EGLint major, minor;
  egl_check(eglInitialize(display, &major, &minor), "eglInitialize");
  if (major < 1 || (major == 1 && minor < 5))
    fail("EGL 1.5 required");
  egl_check(eglBindAPI(EGL_OPENGL_ES_API), "eglBindAPI");
  const EGLint config_attributes[] = {EGL_SURFACE_TYPE, 0, EGL_RENDERABLE_TYPE,
                                      EGL_OPENGL_ES3_BIT, EGL_NONE};
  EGLConfig config;
  EGLint count;
  egl_check(eglChooseConfig(display, config_attributes, &config, 1, &count) &&
                count == 1,
            "eglChooseConfig");
  const EGLint context_attributes[] = {EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE};
  EGLContext context =
      eglCreateContext(display, config, EGL_NO_CONTEXT, context_attributes);
  egl_check(context != EGL_NO_CONTEXT, "eglCreateContext");
  egl_check(eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, context),
            "eglMakeCurrent surfaceless");
  fprintf(stderr, "renderer: %s\n", (const char *)glGetString(GL_RENDERER));
  EGLImage image = create_image(display, f);
  uint32_t actual = sample_image(image, f);
  egl_check(eglDestroyImage(display, image), "eglDestroyImage");
  egl_check(
      eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT),
      "release context");
  egl_check(eglDestroyContext(display, context), "eglDestroyContext");
  egl_check(eglTerminate(display), "eglTerminate");
  gbm_device_destroy(gbm);
  printf("%s rgba=0x%08" PRIx32 " expected=0x%08" PRIx32 "\n",
         actual == f.rgba ? "PASS" : "FAIL", actual, f.rgba);
  return actual == f.rgba ? 0 : 1;
}
