#define _GNU_SOURCE
#include <dlfcn.h>
#include <fido.h>
#include <openssl/core_names.h>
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
static const unsigned char registered_id[] = "registered-test-security-key";
/* A U2F registration: this key knows the site only by its AppID. */
static const unsigned char u2f_id[] = "u2f-test-security-key";
static const unsigned char *allowed_id;
static _Atomic int resident_required;
static _Atomic int registration_uv_required;
static _Atomic int up_required;
static _Atomic int uv_required;
static _Atomic int response_ready;
static _Atomic bool cancelled;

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
  if (assertion == NULL || real_set_uv == NULL || uv == FIDO_OPT_FALSE) {
    return FIDO_ERR_INVALID_ARGUMENT;
  }
  atomic_store(&uv_required, uv == FIDO_OPT_TRUE);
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
  if (assertion == NULL || id == NULL || real_allow_cred == NULL)
    return FIDO_ERR_INVALID_ARGUMENT;
  if (len == sizeof(registered_id) - 1 && memcmp(id, registered_id, len) == 0)
    allowed_id = registered_id;
  else if (len == sizeof(credential_id) - 1 &&
           memcmp(id, credential_id, len) == 0)
    allowed_id = credential_id;
  else if (len == sizeof(u2f_id) - 1 && memcmp(id, u2f_id, len) == 0)
    allowed_id = u2f_id;
  else
    return FIDO_ERR_INVALID_ARGUMENT;
  return real_allow_cred(assertion, id, len);
}

const unsigned char *fido_assert_id_ptr(const fido_assert_t *assertion,
                                        size_t index) {
  if (assertion == NULL || index != 0 || !atomic_load(&response_ready))
    return NULL;
  return allowed_id ? allowed_id : credential_id;
}

size_t fido_assert_id_len(const fido_assert_t *assertion, size_t index) {
  if (assertion == NULL || index != 0 || !atomic_load(&response_ready))
    return 0;
  if (allowed_id == u2f_id)
    return sizeof(u2f_id) - 1;
  return allowed_id == registered_id ? sizeof(registered_id) - 1
                                     : sizeof(credential_id) - 1;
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

int fido_dev_cancel(fido_dev_t *device) {
  if (!device)
    return FIDO_ERR_INVALID_ARGUMENT;
  record_call("cancel");
  atomic_store(&cancelled, true);
  return FIDO_OK;
}

static bool wait_for_touch(void) {
  const char *touch = getenv("BROWSER_SECURITY_KEY_TOUCH");
  if (!touch)
    return true;
  for (unsigned int ticks = 0; ticks < 300; ++ticks) {
    if (atomic_load(&cancelled))
      return false;
    if (access(touch, F_OK) == 0)
      return true;
    usleep(100000);
  }
  return false;
}

int fido_cred_set_rk(fido_cred_t *cred, fido_opt_t rk) {
  int (*set_rk)(fido_cred_t *, fido_opt_t) =
      dlsym(RTLD_NEXT, "fido_cred_set_rk");
  if (!set_rk || !cred || rk != FIDO_OPT_TRUE)
    return FIDO_ERR_INVALID_ARGUMENT;
  atomic_store(&resident_required, 1);
  return set_rk(cred, rk);
}

int fido_cred_set_uv(fido_cred_t *cred, fido_opt_t uv) {
  int (*set_uv)(fido_cred_t *, fido_opt_t) =
      dlsym(RTLD_NEXT, "fido_cred_set_uv");
  if (!set_uv || !cred || uv != FIDO_OPT_TRUE)
    return FIDO_ERR_INVALID_ARGUMENT;
  atomic_store(&registration_uv_required, 1);
  return set_uv(cred, uv);
}

static bool read_public_point(unsigned char point[65]) {
  const char *path = getenv("BROWSER_SECURITY_KEY_PUBLIC_KEY");
  FILE *file = path ? fopen(path, "r") : NULL;
  if (!file)
    return false;
  EVP_PKEY *key = PEM_read_PUBKEY(file, NULL, NULL, NULL);
  fclose(file);
  size_t len = 0;
  bool ok = key &&
            EVP_PKEY_get_octet_string_param(key, OSSL_PKEY_PARAM_PUB_KEY, point,
                                            65, &len) == 1 &&
            len == 65 && point[0] == 4;
  EVP_PKEY_free(key);
  return ok;
}

static unsigned char *fixture_signature(const unsigned char *signed_data,
                                        size_t data_len,
                                        size_t *signature_len) {
  const char *key_path = getenv("BROWSER_SECURITY_KEY_PRIVATE_KEY");
  if (key_path == NULL)
    return NULL;
  FILE *key_file = fopen(key_path, "r");
  if (key_file == NULL)
    return NULL;
  EVP_PKEY *key = PEM_read_PrivateKey(key_file, NULL, NULL, NULL);
  fclose(key_file);
  if (key == NULL)
    return NULL;

  EVP_MD_CTX *context = EVP_MD_CTX_new();
  *signature_len = 0;
  unsigned char *signature = NULL;
  int ok =
      context != NULL &&
      EVP_DigestSignInit(context, NULL, EVP_sha256(), NULL, key) == 1 &&
      EVP_DigestSign(context, NULL, signature_len, signed_data, data_len) == 1;
  if (ok)
    signature = malloc(*signature_len);
  if (!ok || signature == NULL ||
      EVP_DigestSign(context, signature, signature_len, signed_data,
                     data_len) != 1) {
    free(signature);
    EVP_MD_CTX_free(context);
    EVP_PKEY_free(key);
    return NULL;
  }
  EVP_MD_CTX_free(context);
  EVP_PKEY_free(key);
  return signature;
}

int fido_dev_make_cred(fido_dev_t *device, fido_cred_t *cred, const char *pin) {
  static const unsigned char user_id[] = "fixture-user";
  record_call("make_cred");
  if (!device || !cred || pin || !atomic_load(&resident_required) ||
      !atomic_load(&registration_uv_required) ||
      fido_cred_type(cred) != COSE_ES256 ||
      fido_cred_clientdata_hash_len(cred) != SHA256_DIGEST_LENGTH ||
      fido_cred_user_id_len(cred) != sizeof(user_id) - 1 ||
      memcmp(fido_cred_user_id_ptr(cred), user_id, sizeof(user_id) - 1) != 0)
    return FIDO_ERR_INVALID_ARGUMENT;
  const char *rp = fido_cred_rp_id(cred);
  if (!rp || strcmp(rp, "localhost") != 0)
    return FIDO_ERR_INVALID_ARGUMENT;
  if (!wait_for_touch())
    return FIDO_ERR_OPERATION_DENIED;

  // UP + UV + AT, zero counter and AAGUID, followed by the ID and ES256
  // COSE_Key.
  const size_t id_len = sizeof(registered_id) - 1;
  unsigned char point[65];
  unsigned char authdata[55 + sizeof(registered_id) - 1 + 77] = {0};
  if (!read_public_point(point) ||
      !SHA256((const unsigned char *)rp, strlen(rp), authdata))
    return FIDO_ERR_INTERNAL;
  authdata[32] = CTAP_AUTHDATA_USER_PRESENT | CTAP_AUTHDATA_USER_VERIFIED |
                 CTAP_AUTHDATA_ATT_CRED;
  authdata[54] = id_len;
  memcpy(authdata + 55, registered_id, id_len);
  unsigned char *cose = authdata + 55 + id_len;
  // { 1: EC2, 3: ES256, -1: P-256, -2: x, -3: y }
  memcpy(cose, "\xa5\x01\x02\x03\x26\x20\x01\x21\x58\x20", 10);
  memcpy(cose + 10, point + 1, 32);
  memcpy(cose + 42, "\x22\x58\x20", 3);
  memcpy(cose + 45, point + 33, 32);
  int result = fido_cred_set_authdata_raw(cred, authdata, sizeof(authdata));
  if (result != FIDO_OK)
    return result;
  result = fido_cred_set_fmt(cred, "packed");
  if (result != FIDO_OK)
    return result;
  unsigned char signed_data[sizeof(authdata) + SHA256_DIGEST_LENGTH];
  memcpy(signed_data, authdata, sizeof(authdata));
  memcpy(signed_data + sizeof(authdata), fido_cred_clientdata_hash_ptr(cred),
         SHA256_DIGEST_LENGTH);
  size_t signature_len;
  unsigned char *signature =
      fixture_signature(signed_data, sizeof(signed_data), &signature_len);
  if (!signature)
    return FIDO_ERR_INTERNAL;
  result = fido_cred_set_sig(cred, signature, signature_len);
  free(signature);
  return result;
}

int fido_dev_get_assert(fido_dev_t *device, fido_assert_t *assertion,
                        const char *pin) {
  if (device == NULL || assertion == NULL)
    return -1;
  record_call("get_assert");
  const char *site = fido_assert_rp_id(assertion);
  if (allowed_id == u2f_id && (!site || strncmp(site, "http://", 7) != 0))
    return FIDO_ERR_NO_CREDENTIALS;
  if (!wait_for_touch())
    return FIDO_ERR_OPERATION_DENIED;
  atomic_store(&response_ready, 0);
  if (!atomic_load(&up_required))
    return FIDO_ERR_INVALID_ARGUMENT;
  if (fido_dev_has_pin(device)) {
    if (pin == NULL)
      return FIDO_ERR_NO_CREDENTIALS;
    if (strcmp(pin, "123456") != 0 || allowed_id || atomic_load(&uv_required))
      return FIDO_ERR_INVALID_ARGUMENT;
    record_call("discoverable_pin");
  } else if (!allowed_id || pin ||
             (allowed_id != u2f_id && !atomic_load(&uv_required))) {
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
  size_t signature_len;
  unsigned char *signature =
      fixture_signature(signed_data, sizeof(signed_data), &signature_len);
  if (!signature)
    return FIDO_ERR_INTERNAL;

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
