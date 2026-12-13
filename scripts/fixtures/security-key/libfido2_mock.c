#define _GNU_SOURCE
#include <dlfcn.h>
#include <fido.h>
#include <openssl/evp.h>
#include <openssl/pem.h>
#include <openssl/sha.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static const char *const device_path = "test-only://controlled-security-key";
static const unsigned char credential_id[] = "controlled-test-security-key";
static _Atomic int allow_request_seen;
static _Atomic int up_required;
static _Atomic int uv_required;
static _Atomic int response_ready;

static void record_call(const char *name) {
  const char *path = getenv("BROWSER_SECURITY_KEY_FIXTURE_LOG");
  if (path == NULL)
    return;
  FILE *file = fopen(path, "a");
  if (file == NULL)
    return;
  fprintf(file, "%s\n", name);
  fclose(file);
}

static void *fake_io_open(const char *path) {
  (void)path;
  return (void *)device_path;
}

static void fake_io_close(void *handle) { (void)handle; }

static int fake_io_read(void *handle, unsigned char *buffer, size_t length,
                        int timeout) {
  (void)handle;
  (void)buffer;
  (void)length;
  (void)timeout;
  return -1;
}

static int fake_io_write(void *handle, const unsigned char *buffer,
                         size_t length) {
  (void)handle;
  (void)buffer;
  (void)length;
  return -1;
}

static int fake_rx(fido_dev_t *device, uint8_t command, unsigned char *buffer,
                   size_t length, int timeout) {
  (void)device;
  (void)command;
  (void)buffer;
  (void)length;
  (void)timeout;
  return -1;
}

static int fake_tx(fido_dev_t *device, uint8_t command,
                   const unsigned char *buffer, size_t length) {
  (void)device;
  (void)command;
  (void)buffer;
  (void)length;
  return -1;
}

int fido_assert_set_up(fido_assert_t *assertion, fido_opt_t up) {
  typedef int (*set_option_fn)(fido_assert_t *, fido_opt_t);
  static set_option_fn real_set_up;
  if (real_set_up == NULL) {
    real_set_up = (set_option_fn)dlsym(RTLD_NEXT, "fido_assert_set_up");
  }
  record_call("set_up");
  if (assertion == NULL || real_set_up == NULL || up != FIDO_OPT_TRUE) {
    return FIDO_ERR_INVALID_ARGUMENT;
  }
  atomic_store(&up_required, 1);
  return real_set_up(assertion, up);
}

int fido_assert_set_uv(fido_assert_t *assertion, fido_opt_t uv) {
  typedef int (*set_option_fn)(fido_assert_t *, fido_opt_t);
  static set_option_fn real_set_uv;
  if (real_set_uv == NULL) {
    real_set_uv = (set_option_fn)dlsym(RTLD_NEXT, "fido_assert_set_uv");
  }
  record_call("set_uv");
  if (assertion == NULL || real_set_uv == NULL || uv != FIDO_OPT_TRUE) {
    return FIDO_ERR_INVALID_ARGUMENT;
  }
  atomic_store(&uv_required, 1);
  return real_set_uv(assertion, uv);
}

int fido_assert_allow_cred(fido_assert_t *assertion, const unsigned char *id,
                           size_t len) {
  typedef int (*allow_cred_fn)(fido_assert_t *, const unsigned char *, size_t);
  static allow_cred_fn real_allow_cred;
  if (real_allow_cred == NULL) {
    real_allow_cred = (allow_cred_fn)dlsym(RTLD_NEXT, "fido_assert_allow_cred");
  }
  record_call("allow_cred");
  if (assertion == NULL || id == NULL || len != sizeof(credential_id) - 1 ||
      memcmp(id, credential_id, sizeof(credential_id) - 1) != 0 ||
      real_allow_cred == NULL) {
    return FIDO_ERR_INVALID_ARGUMENT;
  }
  atomic_store(&allow_request_seen, 1);
  return real_allow_cred(assertion, id, len);
}

const unsigned char *fido_assert_id_ptr(const fido_assert_t *assertion,
                                        size_t index) {
  if (assertion == NULL || index != 0 || !atomic_load(&response_ready))
    return NULL;
  return credential_id;
}

size_t fido_assert_id_len(const fido_assert_t *assertion, size_t index) {
  if (assertion == NULL || index != 0 || !atomic_load(&response_ready))
    return 0;
  return sizeof(credential_id) - 1;
}

int fido_dev_info_manifest(fido_dev_info_t *devices, size_t capacity,
                           size_t *found) {
  record_call("manifest");
  if (devices == NULL || found == NULL || capacity == 0)
    return -1;
  const fido_dev_io_t io = {
      .open = fake_io_open,
      .close = fake_io_close,
      .read = fake_io_read,
      .write = fake_io_write,
  };
  const fido_dev_transport_t transport = {.rx = fake_rx, .tx = fake_tx};
  if (fido_dev_info_set(devices, 0, device_path, "Fixture",
                        "Controlled test key", &io, &transport) != FIDO_OK) {
    return -1;
  }
  *found = 1;
  return FIDO_OK;
}

int fido_dev_open_with_info(fido_dev_t *device) {
  if (device == NULL)
    return -1;
  record_call("open_with_info");
  fido_dev_force_fido2(device);
  return FIDO_OK;
}

int fido_dev_open(fido_dev_t *device, const char *path) {
  if (device == NULL || path == NULL || strcmp(path, device_path) != 0)
    return -1;
  record_call("open");
  fido_dev_force_fido2(device);
  return FIDO_OK;
}

int fido_dev_close(fido_dev_t *device) {
  (void)device;
  record_call("close");
  return FIDO_OK;
}

bool fido_dev_has_pin(const fido_dev_t *device) {
  return device != NULL && getenv("BROWSER_SECURITY_KEY_PIN_ONLY") != NULL;
}

bool fido_dev_has_uv(const fido_dev_t *device) {
  return device != NULL && !fido_dev_has_pin(device);
}

int fido_dev_get_assert(fido_dev_t *device, fido_assert_t *assertion,
                        const char *pin) {
  if (device == NULL || assertion == NULL)
    return -1;
  record_call("get_assert");
  const char *touch = getenv("BROWSER_SECURITY_KEY_TOUCH");
  if (touch) {
    unsigned int ticks = 0;
    while (access(touch, F_OK) != 0 && ++ticks < 300)
      usleep(100000);
    if (access(touch, F_OK) != 0)
      return FIDO_ERR_OPERATION_DENIED;
  }
  atomic_store(&response_ready, 0);
  if (!atomic_load(&up_required))
    return FIDO_ERR_INVALID_ARGUMENT;
  if (fido_dev_has_pin(device)) {
    if (pin == NULL)
      return FIDO_ERR_NO_CREDENTIALS;
    if (strcmp(pin, "123456") != 0 || atomic_load(&allow_request_seen) ||
        atomic_load(&uv_required))
      return FIDO_ERR_INVALID_ARGUMENT;
    record_call("discoverable_pin");
  } else if (!atomic_load(&allow_request_seen) || !atomic_load(&uv_required) ||
             pin) {
    return FIDO_ERR_INVALID_ARGUMENT;
  }

  const char *rp_id = fido_assert_rp_id(assertion);
  const unsigned char *client_hash = fido_assert_clientdata_hash_ptr(assertion);
  const size_t client_hash_len = fido_assert_clientdata_hash_len(assertion);
  if (rp_id == NULL || client_hash == NULL ||
      client_hash_len != SHA256_DIGEST_LENGTH) {
    return FIDO_ERR_INVALID_ARGUMENT;
  }

  unsigned char authdata[37];
  if (SHA256((const unsigned char *)rp_id, strlen(rp_id), authdata) == NULL)
    return -1;
  authdata[32] = CTAP_AUTHDATA_USER_PRESENT | CTAP_AUTHDATA_USER_VERIFIED;
  authdata[33] = 0;
  authdata[34] = 0;
  authdata[35] = 0;
  authdata[36] = 1;

  unsigned char signed_data[sizeof(authdata) + SHA256_DIGEST_LENGTH];
  memcpy(signed_data, authdata, sizeof(authdata));
  memcpy(signed_data + sizeof(authdata), client_hash, SHA256_DIGEST_LENGTH);
  const char *key_path = getenv("BROWSER_SECURITY_KEY_PRIVATE_KEY");
  if (key_path == NULL)
    return -1;
  FILE *key_file = fopen(key_path, "r");
  if (key_file == NULL)
    return -1;
  EVP_PKEY *key = PEM_read_PrivateKey(key_file, NULL, NULL, NULL);
  fclose(key_file);
  if (key == NULL)
    return -1;

  EVP_MD_CTX *context = EVP_MD_CTX_new();
  size_t signature_len = 0;
  unsigned char *signature = NULL;
  int ok = context != NULL &&
           EVP_DigestSignInit(context, NULL, EVP_sha256(), NULL, key) == 1 &&
           EVP_DigestSign(context, NULL, &signature_len, signed_data,
                          sizeof(signed_data)) == 1;
  if (ok)
    signature = malloc(signature_len);
  if (!ok || signature == NULL ||
      EVP_DigestSign(context, signature, &signature_len, signed_data,
                     sizeof(signed_data)) != 1) {
    free(signature);
    EVP_MD_CTX_free(context);
    EVP_PKEY_free(key);
    return -1;
  }
  EVP_MD_CTX_free(context);
  EVP_PKEY_free(key);

  const int result =
      fido_assert_set_count(assertion, 1) == FIDO_OK &&
              fido_assert_set_authdata_raw(assertion, 0, authdata,
                                           sizeof(authdata)) == FIDO_OK &&
              fido_assert_set_sig(assertion, 0, signature, signature_len) ==
                  FIDO_OK
          ? FIDO_OK
          : FIDO_ERR_INVALID_ARGUMENT;
  free(signature);
  if (result == FIDO_OK)
    atomic_store(&response_ready, 1);
  return result;
}
