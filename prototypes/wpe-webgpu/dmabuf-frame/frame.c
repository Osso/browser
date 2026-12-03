#include "frame.h"
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES2/gl2.h>
#include <GLES2/gl2ext.h>
#include <fcntl.h>
#include <gbm.h>
#include <libdrm/drm_fourcc.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/sysmacros.h>
#include <unistd.h>

struct frame {
    struct gbm_device *device;
    struct gbm_bo *bo;
    int fd;
};

static int is_render_node(const struct stat *state)
{
    return S_ISCHR(state->st_mode) && major(state->st_rdev) == 226 &&
        minor(state->st_rdev) >= 128 && minor(state->st_rdev) < 192;
}

int open_render_node(const char *path, uint32_t *major_id, uint32_t *minor_id)
{
    struct stat state;
    if (stat(path, &state) || !is_render_node(&state)) {
        fprintf(stderr, "%s is not a DRM render node\n", path);
        return -1;
    }
    int fd = open(path, O_RDWR | O_CLOEXEC);
    if (fd < 0) {
        perror(path);
        return -1;
    }
    if (fstat(fd, &state) || !is_render_node(&state)) {
        fprintf(stderr, "%s is not a DRM render node\n", path);
        close(fd);
        return -1;
    }
    *major_id = major(state.st_rdev);
    *minor_id = minor(state.st_rdev);
    return fd;
}

void destroy_frame(struct frame *frame)
{
    if (frame->fd >= 0)
        close(frame->fd);
    if (frame->bo)
        gbm_bo_destroy(frame->bo);
    if (frame->device)
        gbm_device_destroy(frame->device);
    free(frame);
}

struct frame *allocate_frame(int render_fd, uint32_t width, uint32_t height,
                             struct frame_metadata *metadata)
{
    struct frame *frame = calloc(1, sizeof(*frame));
    if (!frame)
        return NULL;
    frame->fd = -1;
    frame->device = gbm_create_device(render_fd);
    if (!frame->device)
        goto fail;
    const uint64_t modifier = DRM_FORMAT_MOD_LINEAR;
    frame->bo = gbm_bo_create_with_modifiers2(frame->device, width, height,
        GBM_FORMAT_ABGR8888, &modifier, 1, GBM_BO_USE_RENDERING);
    if (!frame->bo || gbm_bo_get_plane_count(frame->bo) != 1 ||
        gbm_bo_get_modifier(frame->bo) != modifier ||
        gbm_bo_get_format(frame->bo) != DRM_FORMAT_ABGR8888)
        goto fail;
    frame->fd = gbm_bo_get_fd_for_plane(frame->bo, 0);
    if (frame->fd < 0 || fcntl(frame->fd, F_SETFD, FD_CLOEXEC) < 0)
        goto fail;
    *metadata = (struct frame_metadata) {
        .fd = frame->fd,
        .format = gbm_bo_get_format(frame->bo),
        .width = gbm_bo_get_width(frame->bo),
        .height = gbm_bo_get_height(frame->bo),
        .offset = gbm_bo_get_offset(frame->bo, 0),
        .stride = gbm_bo_get_stride_for_plane(frame->bo, 0),
        .modifier = gbm_bo_get_modifier(frame->bo),
    };
    return frame;
fail:
    fprintf(stderr, "GBM single-plane linear ABGR8888 allocation/export failed\n");
    destroy_frame(frame);
    return NULL;
}

static int has_extension(const char *extensions, const char *name)
{
    if (!extensions)
        return 0;
    size_t length = strlen(name);
    for (const char *p = extensions; (p = strstr(p, name)); p += length) {
        if ((p == extensions || p[-1] == ' ') &&
            (p[length] == '\0' || p[length] == ' '))
            return 1;
    }
    return 0;
}

/* Require EGL's actual device to report the same hardware render node. */
static int matches_render_node(EGLDisplay display, int render_fd)
{
    PFNEGLQUERYDISPLAYATTRIBEXTPROC query_display =
        (PFNEGLQUERYDISPLAYATTRIBEXTPROC)eglGetProcAddress("eglQueryDisplayAttribEXT");
    PFNEGLQUERYDEVICESTRINGEXTPROC query_device =
        (PFNEGLQUERYDEVICESTRINGEXTPROC)eglGetProcAddress("eglQueryDeviceStringEXT");
    EGLAttrib device;
    if (!query_display || !query_device ||
        !query_display(display, EGL_DEVICE_EXT, &device))
        return 0;
    const char *extensions = query_device((EGLDeviceEXT)device, EGL_EXTENSIONS);
    if (!has_extension(extensions, "EGL_EXT_device_drm_render_node") ||
        has_extension(extensions, "EGL_MESA_device_software"))
        return 0;
    const char *path = query_device((EGLDeviceEXT)device, EGL_DRM_RENDER_NODE_FILE_EXT);
    struct stat egl_node, original;
    return path && !stat(path, &egl_node) && !fstat(render_fd, &original) &&
        is_render_node(&egl_node) && egl_node.st_rdev == original.st_rdev;
}

static EGLContext create_context(EGLDisplay display)
{
    const EGLint config_attrs[] = {EGL_SURFACE_TYPE, EGL_DONT_CARE,
        EGL_RENDERABLE_TYPE, EGL_OPENGL_ES2_BIT, EGL_NONE};
    EGLConfig config;
    EGLint count;
    if (!eglBindAPI(EGL_OPENGL_ES_API) ||
        !eglChooseConfig(display, config_attrs, &config, 1, &count) || count != 1) {
        fprintf(stderr, "EGL GLES config selection failed: 0x%x\n", eglGetError());
        return EGL_NO_CONTEXT;
    }
    const EGLint attrs[] = {EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE};
    return eglCreateContext(display, config, EGL_NO_CONTEXT, attrs);
}

static EGLImage import_frame(EGLDisplay display, const struct frame_metadata *m)
{
    const EGLAttrib attrs[] = {
        EGL_WIDTH, m->width, EGL_HEIGHT, m->height,
        EGL_LINUX_DRM_FOURCC_EXT, m->format,
        EGL_DMA_BUF_PLANE0_FD_EXT, m->fd,
        EGL_DMA_BUF_PLANE0_OFFSET_EXT, m->offset,
        EGL_DMA_BUF_PLANE0_PITCH_EXT, m->stride,
        EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT, (uint32_t)m->modifier,
        EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT, (uint32_t)(m->modifier >> 32),
        EGL_NONE,
    };
    return eglCreateImage(display, EGL_NO_CONTEXT, EGL_LINUX_DMA_BUF_EXT, NULL, attrs);
}

static int read_image(EGLImage image, const struct frame_metadata *m, uint8_t *pixels)
{
    const char *renderer = (const char *)glGetString(GL_RENDERER);
    const char *extensions = (const char *)glGetString(GL_EXTENSIONS);
    if (!renderer || strstr(renderer, "llvmpipe") || strstr(renderer, "softpipe") ||
        strstr(renderer, "Software") || !has_extension(extensions, "GL_OES_EGL_image")) {
        fprintf(stderr, "GLES hardware renderer or EGL image support unavailable: %s\n",
            renderer ? renderer : "(null)");
        return -1;
    }
    printf("EGL GLES renderer: %s\n", renderer);
    PFNGLEGLIMAGETARGETTEXTURE2DOESPROC bind_image =
        (PFNGLEGLIMAGETARGETTEXTURE2DOESPROC)eglGetProcAddress("glEGLImageTargetTexture2DOES");
    if (!bind_image)
        return -1;
    GLuint texture, framebuffer;
    glGenTextures(1, &texture);
    glBindTexture(GL_TEXTURE_2D, texture);
    bind_image(GL_TEXTURE_2D, image);
    glGenFramebuffers(1, &framebuffer);
    glBindFramebuffer(GL_FRAMEBUFFER, framebuffer);
    glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, texture, 0);
    GLenum status = glCheckFramebufferStatus(GL_FRAMEBUFFER);
    if (status == GL_FRAMEBUFFER_COMPLETE)
        glReadPixels(0, 0, m->width, m->height, GL_RGBA, GL_UNSIGNED_BYTE, pixels);
    GLenum error = glGetError();
    glDeleteFramebuffers(1, &framebuffer);
    glDeleteTextures(1, &texture);
    if (status != GL_FRAMEBUFFER_COMPLETE || error != GL_NO_ERROR) {
        fprintf(stderr, "EGL image readback: framebuffer=0x%x GL error=0x%x\n", status, error);
        return -1;
    }
    return 0;
}

int egl_read_frame(int render_fd, const struct frame_metadata *metadata, uint8_t *pixels)
{
    int result = -1;
    struct gbm_device *gbm = gbm_create_device(render_fd);
    if (!gbm)
        return -1;
    EGLDisplay display = eglGetPlatformDisplay(EGL_PLATFORM_GBM_KHR, gbm, NULL);
    if (display == EGL_NO_DISPLAY || !eglInitialize(display, NULL, NULL)) {
        fprintf(stderr, "EGL GBM display initialization failed: 0x%x\n", eglGetError());
        goto done;
    }
    if (!matches_render_node(display, render_fd)) {
        fprintf(stderr, "EGL did not report the selected hardware render node\n");
        goto terminate;
    }
    const char *extensions = eglQueryString(display, EGL_EXTENSIONS);
    if (!has_extension(extensions, "EGL_EXT_image_dma_buf_import_modifiers") ||
        !has_extension(extensions, "EGL_KHR_surfaceless_context")) {
        fprintf(stderr, "EGL missing dma-buf modifiers or surfaceless context extension\n");
        goto terminate;
    }
    EGLContext context = create_context(display);
    if (context == EGL_NO_CONTEXT) {
        fprintf(stderr, "EGL context creation failed: 0x%x\n", eglGetError());
        goto terminate;
    }
    if (!eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, context)) {
        fprintf(stderr, "EGL make-current failed: 0x%x\n", eglGetError());
        goto destroy_context;
    }
    EGLImage image = import_frame(display, metadata);
    if (image != EGL_NO_IMAGE) {
        result = read_image(image, metadata, pixels);
        eglDestroyImage(display, image);
    } else {
        fprintf(stderr, "EGL dma-buf image import failed: 0x%x\n", eglGetError());
    }
    eglMakeCurrent(display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
destroy_context:
    eglDestroyContext(display, context);
terminate:
    eglTerminate(display);
done:
    if (result)
        fprintf(stderr, "EGL dma-buf consumer failed\n");
    gbm_device_destroy(gbm);
    return result;
}
