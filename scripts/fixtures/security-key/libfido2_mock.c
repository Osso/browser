#define _GNU_SOURCE
#include <fido.h>
#include <openssl/evp.h>
#include <openssl/pem.h>
#include <openssl/sha.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const char *const device_path = "test-only://controlled-security-key";
static const unsigned char credential_id[] = "controlled-test-security-key";

static void record_call(const char *name) {
    const char *path = getenv("BROWSER_SECURITY_KEY_FIXTURE_LOG");
    if (path == NULL) return;
    FILE *file = fopen(path, "a");
    if (file == NULL) return;
    fprintf(file, "%s\n", name);
    fclose(file);
}

static void *fake_io_open(const char *path) {
    (void)path;
    return (void *)device_path;
}

static void fake_io_close(void *handle) { (void)handle; }

static int fake_io_read(void *handle, unsigned char *buffer, size_t length, int timeout) {
    (void)handle;
    (void)buffer;
    (void)length;
    (void)timeout;
    return -1;
}

static int fake_io_write(void *handle, const unsigned char *buffer, size_t length) {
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

static int fake_tx(fido_dev_t *device, uint8_t command, const unsigned char *buffer,
                   size_t length) {
    (void)device;
    (void)command;
    (void)buffer;
    (void)length;
    return -1;
}

int fido_dev_info_manifest(fido_dev_info_t *devices, size_t capacity, size_t *found) {
    record_call("manifest");
    if (devices == NULL || found == NULL || capacity == 0) return -1;
    const fido_dev_io_t io = {
        .open = fake_io_open,
        .close = fake_io_close,
        .read = fake_io_read,
        .write = fake_io_write,
    };
    const fido_dev_transport_t transport = {.rx = fake_rx, .tx = fake_tx};
    if (fido_dev_info_set(devices, 0, device_path, "Fixture", "Controlled test key",
                          &io, &transport) != FIDO_OK) {
        return -1;
    }
    *found = 1;
    return FIDO_OK;
}

int fido_dev_open_with_info(fido_dev_t *device) {
    if (device == NULL) return -1;
    record_call("open_with_info");
    return FIDO_OK;
}

int fido_dev_open(fido_dev_t *device, const char *path) {
    if (device == NULL || path == NULL || strcmp(path, device_path) != 0) return -1;
    record_call("open");
    return FIDO_OK;
}

int fido_dev_close(fido_dev_t *device) {
    (void)device;
    record_call("close");
    return FIDO_OK;
}

int fido_dev_get_assert(fido_dev_t *device, fido_assert_t *assertion, const char *pin) {
    (void)pin;
    if (device == NULL || assertion == NULL) return -1;
    record_call("get_assert");

    const char *rp_id = fido_assert_rp_id(assertion);
    const unsigned char *client_hash = fido_assert_clientdata_hash_ptr(assertion);
    const size_t client_hash_len = fido_assert_clientdata_hash_len(assertion);
    if (rp_id == NULL || client_hash == NULL || client_hash_len != SHA256_DIGEST_LENGTH) {
        return -1;
    }
    const unsigned char *allow_id = fido_assert_id_ptr(assertion, 0);
    const size_t allow_id_len = fido_assert_id_len(assertion, 0);
    if (allow_id == NULL || allow_id_len != sizeof(credential_id) - 1 ||
        memcmp(allow_id, credential_id, sizeof(credential_id) - 1) != 0) {
        return -1;
    }

    unsigned char authdata[37];
    if (SHA256((const unsigned char *)rp_id, strlen(rp_id), authdata) == NULL) return -1;
    authdata[32] = CTAP_AUTHDATA_USER_PRESENT | CTAP_AUTHDATA_USER_VERIFIED;
    authdata[33] = 0;
    authdata[34] = 0;
    authdata[35] = 0;
    authdata[36] = 1;

    unsigned char signed_data[sizeof(authdata) + SHA256_DIGEST_LENGTH];
    memcpy(signed_data, authdata, sizeof(authdata));
    memcpy(signed_data + sizeof(authdata), client_hash, SHA256_DIGEST_LENGTH);
    const char *key_path = getenv("BROWSER_SECURITY_KEY_PRIVATE_KEY");
    if (key_path == NULL) return -1;
    FILE *key_file = fopen(key_path, "r");
    if (key_file == NULL) return -1;
    EVP_PKEY *key = PEM_read_PrivateKey(key_file, NULL, NULL, NULL);
    fclose(key_file);
    if (key == NULL) return -1;

    EVP_MD_CTX *context = EVP_MD_CTX_new();
    size_t signature_len = 0;
    unsigned char *signature = NULL;
    int ok = context != NULL &&
             EVP_DigestSignInit(context, NULL, EVP_sha256(), NULL, key) == 1 &&
             EVP_DigestSign(context, NULL, &signature_len, signed_data,
                            sizeof(signed_data)) == 1;
    if (ok) signature = malloc(signature_len);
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
        fido_assert_set_id(assertion, 0, credential_id, sizeof(credential_id) - 1) == FIDO_OK &&
        fido_assert_set_authdata(assertion, 0, authdata, sizeof(authdata)) == FIDO_OK &&
        fido_assert_set_sig(assertion, 0, signature, signature_len) == FIDO_OK
            ? FIDO_OK
            : -1;
    free(signature);
    return result;
}
