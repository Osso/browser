#include <drm_fourcc.h>
#include <wpe/wayland/wpe-wayland.h>
#include <xf86drm.h>

#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>

struct frame {
  int render_fd, dma_fds[2];
  uint32_t fourcc, width, height, stride, offset;
  uint64_t modifier;
};

struct presentation {
  GMainLoop *loop;
  WPEBuffer *expected;
  gboolean rendered;
};

static void fail(const char *message) {
  fprintf(stderr, "ERROR: %s\n", message);
  exit(3);
}

static void fail_errno(const char *operation) {
  fprintf(stderr, "ERROR: %s: %s\n", operation, strerror(errno));
  exit(3);
}

static void fail_wpe(const char *operation, GError *error) {
  fprintf(stderr, "ERROR: %s: %s\n", operation,
          error ? error->message : "unknown WPE error");
  exit(3);
}

static void usage(void) {
  fprintf(stderr,
          "usage: present RENDER_FD FIRST_DMA_FD SECOND_DMA_FD FOURCC WIDTH "
          "HEIGHT STRIDE OFFSET MODIFIER\n"
          "requires a private WAYLAND_DISPLAY and WPE_PRESENT_SOCKET\n");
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

static struct frame parse(int argc, char **argv) {
  if (argc != 10)
    usage();
  struct frame frame = {
      .render_fd = number(argv[1], INT_MAX),
      .dma_fds = {number(argv[2], INT_MAX), number(argv[3], INT_MAX)},
      .fourcc = number(argv[4], UINT32_MAX),
      .width = number(argv[5], 8192),
      .height = number(argv[6], 8192),
      .stride = number(argv[7], INT_MAX),
      .offset = number(argv[8], INT_MAX),
      .modifier = number(argv[9], UINT64_MAX),
  };
  if (!frame.width || !frame.height || !frame.stride ||
      frame.modifier == DRM_FORMAT_MOD_INVALID ||
      (frame.fourcc != DRM_FORMAT_ABGR8888 &&
       frame.fourcc != DRM_FORMAT_ARGB8888) ||
      (frame.modifier == DRM_FORMAT_MOD_LINEAR &&
       frame.stride < frame.width * 4) ||
      frame.render_fd < 3 ||
      drmGetNodeTypeFromFd(frame.render_fd) != DRM_NODE_RENDER ||
      frame.dma_fds[0] == frame.dma_fds[1])
    usage();
  for (size_t i = 0; i < G_N_ELEMENTS(frame.dma_fds); i++) {
    int fd = frame.dma_fds[i];
    if (fd < 3 || fd == frame.render_fd || fcntl(fd, F_GETFD) < 0)
      usage();
  }
  return frame;
}

static gboolean is_owned_socket(const char *path) {
  struct stat info;
  return path && g_path_is_absolute(path) && stat(path, &info) == 0 &&
         S_ISSOCK(info.st_mode) && info.st_uid == getuid();
}

static char *private_display_path(void) {
  const char *name = g_getenv("WAYLAND_DISPLAY");
  if (!name || !*name || g_getenv("WAYLAND_SOCKET"))
    usage();
  if (g_path_is_absolute(name))
    return g_strdup(name);
  const char *runtime = g_getenv("XDG_RUNTIME_DIR");
  if (!runtime || !g_path_is_absolute(runtime) || strchr(name, '/'))
    usage();
  return g_build_filename(runtime, name, NULL);
}

static void timed_out(int signum) {
  (void)signum;
  static const char message[] = "ERROR: presenter deadline exceeded\n";
  ssize_t written = write(STDERR_FILENO, message, sizeof(message) - 1);
  (void)written;
  _exit(124);
}

static void configure_view(WPEView *view, WPEToplevel *toplevel,
                           const struct frame *frame) {
  wpe_view_set_toplevel(view, toplevel);
  wpe_view_set_visible(view, TRUE);
  if (wpe_view_get_scale(view) != 1)
    fail("private Wayland output must have scale 1");
  WPEToplevelState fixed =
      WPE_TOPLEVEL_STATE_FULLSCREEN | WPE_TOPLEVEL_STATE_MAXIMIZED;
  if (!(wpe_toplevel_get_state(toplevel) & fixed) &&
      !wpe_toplevel_resize(toplevel, frame->width, frame->height))
    fail("Wayland toplevel resize failed");
  // WPE can signal buffer-rendered without attaching a mismatched maximized
  // frame. Never override the compositor's configured size in that case.
  if (wpe_view_get_width(view) != (int)frame->width ||
      wpe_view_get_height(view) != (int)frame->height) {
    fprintf(stderr, "ERROR: configured view %dx%d differs from buffer %ux%u\n",
            wpe_view_get_width(view), wpe_view_get_height(view), frame->width,
            frame->height);
    exit(3);
  }
  if (!wpe_view_get_mapped(view))
    fail("Wayland view is not mapped");
  wpe_view_set_opaque_rectangles(view, NULL, 0);
}

static WPEBuffer *create_buffer(WPEDisplay *display, struct frame frame,
                                int dma_fd) {
  int owned_fd = fcntl(dma_fd, F_DUPFD_CLOEXEC, 3);
  if (owned_fd < 0)
    fail_errno("duplicate dma-buf fd");
  WPEBufferDMABuf *buffer = wpe_buffer_dma_buf_new(
      display, frame.width, frame.height, frame.fourcc, 1, &owned_fd,
      &frame.offset, &frame.stride, frame.modifier);
  if (!buffer) {
    close(owned_fd);
    fail("create WPE DMA-BUF buffer");
  }
  return WPE_BUFFER(buffer);
}

static void send_ready(int fd) {
  const char message[] = "READY\n";
  size_t sent = 0;
  while (sent < sizeof(message) - 1) {
    ssize_t n =
        send(fd, message + sent, sizeof(message) - 1 - sent, MSG_NOSIGNAL);
    if (n < 0 && errno == EINTR)
      continue;
    if (n <= 0)
      fail_errno("send READY to harness");
    sent += n;
  }
}

static void await_ack(const char *path) {
  struct sockaddr_un addr = {.sun_family = AF_UNIX};
  memcpy(addr.sun_path, path, strlen(path) + 1);
  int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
  if (fd < 0)
    fail_errno("create harness socket");
  if (connect(fd, (struct sockaddr *)&addr, sizeof(addr)) < 0)
    fail_errno("connect harness socket");
  puts("READY");
  fflush(stdout);
  send_ready(fd);
  char ack[3];
  size_t received = 0;
  while (received < sizeof(ack)) {
    ssize_t n = recv(fd, ack + received, sizeof(ack) - received, 0);
    if (n < 0 && errno == EINTR)
      continue;
    if (n < 0)
      fail_errno("receive harness acknowledgment");
    if (!n)
      fail("harness closed socket before acknowledgment");
    received += n;
  }
  if (memcmp(ack, "OK\n", sizeof(ack)))
    fail("invalid harness acknowledgment");
  close(fd);
}

static void buffer_rendered(WPEView *view, WPEBuffer *buffer, gpointer data) {
  (void)view;
  struct presentation *p = data;
  if (p->expected != buffer || p->rendered)
    fail("unexpected WPE buffer-rendered signal");
  p->rendered = TRUE;
  g_main_loop_quit(p->loop);
}

static void present_frame(WPEView *view, struct presentation *p,
                          WPEBuffer *buffer, const char *socket_path) {
  p->expected = buffer;
  p->rendered = FALSE;
  alarm(15);
  g_autoptr(GError) error = NULL;
  if (!wpe_view_render_buffer(view, buffer, NULL, 0, &error))
    fail_wpe("render WPE DMA-BUF", error);
  // A synchronous signal can arrive before render_buffer returns. Wait only
  // if necessary, and never submit another buffer from inside that signal.
  if (!p->rendered)
    g_main_loop_run(p->loop);
  if (!p->rendered)
    fail("presenter stopped without buffer-rendered signal");

  alarm(15);
  await_ack(socket_path);
}

static void view_closed(WPEView *view, gpointer data) {
  (void)view;
  (void)data;
  fail("Wayland view closed before harness acknowledgment");
}

static void display_disconnected(WPEDisplay *display, GError *error,
                                 gpointer data) {
  (void)display;
  (void)data;
  fail_wpe("Wayland display disconnected", error);
}

int main(int argc, char **argv) {
  struct frame frame = parse(argc, argv);
  g_autofree char *display_path = private_display_path();
  const char *socket_path = g_getenv("WPE_PRESENT_SOCKET");
  if (!is_owned_socket(socket_path) ||
      strlen(socket_path) >= sizeof(((struct sockaddr_un *)0)->sun_path) ||
      !is_owned_socket(display_path) || !strcmp(display_path, socket_path))
    usage();

  if (signal(SIGALRM, timed_out) == SIG_ERR)
    fail_errno("install deadline handler");
  alarm(15);
  g_autoptr(GError) error = NULL;
  WPEDisplay *display = wpe_display_wayland_new();
  if (!wpe_display_wayland_connect(WPE_DISPLAY_WAYLAND(display), display_path,
                                   &error))
    fail_wpe("connect private Wayland display", error);
  g_signal_connect(display, "disconnected", G_CALLBACK(display_disconnected),
                   NULL);

  WPEToplevel *toplevel = wpe_display_create_toplevel(display, 1);
  WPEView *view = wpe_view_new(display);
  if (!WPE_IS_TOPLEVEL_WAYLAND(toplevel) || !WPE_IS_VIEW_WAYLAND(view))
    fail("create Wayland view and toplevel");
  wpe_toplevel_set_title(toplevel, "WPE DMA-BUF presenter");
  configure_view(view, toplevel, &frame);

  WPEBuffer *buffers[] = {
      create_buffer(display, frame, frame.dma_fds[0]),
      create_buffer(display, frame, frame.dma_fds[1]),
  };
  struct presentation p = {.loop = g_main_loop_new(NULL, FALSE)};
  g_signal_connect(view, "buffer-rendered", G_CALLBACK(buffer_rendered), &p);
  g_signal_connect(view, "closed", G_CALLBACK(view_closed), &p);
  for (size_t i = 0; i < G_N_ELEMENTS(buffers); i++)
    present_frame(view, &p, buffers[i], socket_path);

  g_signal_handlers_disconnect_by_data(view, &p);
  g_signal_handlers_disconnect_by_func(display,
                                       G_CALLBACK(display_disconnected), NULL);
  g_object_unref(view);
  g_object_unref(toplevel);
  for (size_t i = 0; i < G_N_ELEMENTS(buffers); i++)
    g_object_unref(buffers[i]);
  g_object_unref(display);
  g_main_loop_unref(p.loop);
  alarm(0);
  return 0;
}
