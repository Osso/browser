#include <fido.h>
#include <openssl/evp.h>
#include <openssl/pem.h>
#include <openssl/sha.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const unsigned char client_hash[32] = "fixture-client-hash-0123456789";

static void fail(const char *message) {
  fprintf(stderr, "fixture self-test: %s\n", message);
  exit(1);
}

static void verify_signature(const fido_assert_t *assertion) {
  const unsigned char *authdata = fido_assert_authdata_raw_ptr(assertion, 0);
  const size_t authdata_len = fido_assert_authdata_raw_len(assertion, 0);
  const unsigned char *client_hash = fido_assert_clientdata_hash_ptr(assertion);
  const size_t client_hash_len = fido_assert_clientdata_hash_len(assertion);
  const unsigned char *signature = fido_assert_sig_ptr(assertion, 0);
  const size_t signature_len = fido_assert_sig_len(assertion, 0);
  if (authdata == NULL || authdata_len != 37 || client_hash == NULL ||
      client_hash_len != SHA256_DIGEST_LENGTH || signature == NULL ||
      signature_len == 0) {
    fprintf(stderr, "authdata=%p/%zu client_hash=%p/%zu signature=%p/%zu\\n",
            (const void *)authdata, authdata_len, (const void *)client_hash,
            client_hash_len, (const void *)signature, signature_len);
    fail("mock assertion fields are incomplete");
  }

  unsigned char expected_rp_hash[SHA256_DIGEST_LENGTH];
  if (SHA256((const unsigned char *)"localhost", strlen("localhost"),
             expected_rp_hash) == NULL ||
      memcmp(authdata, expected_rp_hash, sizeof(expected_rp_hash)) != 0) {
    fail("mock assertion has the wrong RP ID hash");
  }
  if ((authdata[32] &
       (CTAP_AUTHDATA_USER_PRESENT | CTAP_AUTHDATA_USER_VERIFIED)) !=
      (CTAP_AUTHDATA_USER_PRESENT | CTAP_AUTHDATA_USER_VERIFIED)) {
    fail("mock assertion does not report UP and UV");
  }

  const char *public_key_path = getenv("BROWSER_SECURITY_KEY_PUBLIC_KEY");
  if (public_key_path == NULL)
    fail("public key path is missing");
  FILE *key_file = fopen(public_key_path, "r");
  if (key_file == NULL)
    fail("cannot open fixture public key");
  EVP_PKEY *key = PEM_read_PUBKEY(key_file, NULL, NULL, NULL);
  fclose(key_file);
  if (key == NULL)
    fail("cannot parse fixture public key");

  unsigned char signed_data[37 + SHA256_DIGEST_LENGTH];
  memcpy(signed_data, authdata, 37);
  memcpy(signed_data + 37, client_hash, SHA256_DIGEST_LENGTH);
  EVP_MD_CTX *context = EVP_MD_CTX_new();
  int verified =
      context != NULL &&
      EVP_DigestVerifyInit(context, NULL, EVP_sha256(), NULL, key) == 1 &&
      EVP_DigestVerify(context, signature, signature_len, signed_data,
                       sizeof(signed_data)) == 1;
  EVP_MD_CTX_free(context);
  EVP_PKEY_free(key);
  if (!verified)
    fail("mock assertion signature did not verify");
}

static fido_cred_t *register_credential(fido_dev_t *device) {
  static const unsigned char user_id[] = "fixture-user";
  fido_cred_t *cred = fido_cred_new();
  if (!cred || fido_cred_set_type(cred, COSE_ES256) != FIDO_OK ||
      fido_cred_set_clientdata_hash(cred, client_hash, sizeof(client_hash)) !=
          FIDO_OK ||
      fido_cred_set_rp(cred, "localhost", "Test RP") != FIDO_OK ||
      fido_cred_set_user(cred, user_id, sizeof(user_id) - 1, "fixture",
                         "Fixture", NULL) != FIDO_OK ||
      fido_cred_set_rk(cred, FIDO_OPT_TRUE) != FIDO_OK ||
      fido_cred_set_uv(cred, FIDO_OPT_TRUE) != FIDO_OK)
    fail("could not prepare a controlled registration");
  int status = fido_dev_make_cred(device, cred, NULL);
  if (status != FIDO_OK)
    fail(fido_strerr(status));
  if (!fido_cred_id_len(cred) || fido_cred_pubkey_len(cred) != 64 ||
      !fido_cred_authdata_raw_len(cred) || !fido_cred_fmt(cred) ||
      strcmp(fido_cred_fmt(cred), "packed") != 0 ||
      fido_cred_verify_self(cred) != FIDO_OK ||
      fido_cred_flags(cred) !=
          (CTAP_AUTHDATA_USER_PRESENT | CTAP_AUTHDATA_USER_VERIFIED |
           CTAP_AUTHDATA_ATT_CRED))
    fail("invalid synthetic ES256 registration");
  return cred;
}

int main(void) {
  fido_init(0);
  fido_dev_info_t *devices = fido_dev_info_new(1);
  size_t found = 0;
  if (devices == NULL ||
      fido_dev_info_manifest(devices, 1, &found) != FIDO_OK || found != 1) {
    fail("mock discovery did not return one device");
  }
  const fido_dev_info_t *info = fido_dev_info_ptr(devices, 0);
  if (info == NULL || strcmp(fido_dev_info_path(info),
                             "test-only://controlled-security-key") != 0) {
    fail("mock discovery returned an unexpected device path");
  }

  fido_dev_t *device = fido_dev_new();
  if (device == NULL ||
      fido_dev_open(device, fido_dev_info_path(info)) != FIDO_OK) {
    fail("mock device did not open at the enumerated path");
  }
  if (!fido_dev_is_fido2(device))
    fail("mock device did not report FIDO2 capability");
  fido_cred_t *cred = register_credential(device);
  const unsigned char *credential_id = fido_cred_id_ptr(cred);
  const size_t credential_id_len = fido_cred_id_len(cred);
  fido_assert_t *assertion = fido_assert_new();
  if (assertion == NULL ||
      fido_assert_set_rp(assertion, "localhost") != FIDO_OK ||
      fido_assert_set_clientdata_hash(assertion, client_hash,
                                      sizeof(client_hash)) != FIDO_OK ||
      fido_assert_set_up(assertion, FIDO_OPT_TRUE) != FIDO_OK ||
      fido_assert_set_uv(assertion, FIDO_OPT_TRUE) != FIDO_OK ||
      fido_assert_allow_cred(assertion, credential_id, credential_id_len) !=
          FIDO_OK) {
    fail("could not prepare a controlled assertion request");
  }
  if (fido_dev_get_assert(device, assertion, NULL) != FIDO_OK) {
    fail("mock authenticator did not return an assertion");
  }
  if (fido_assert_count(assertion) != 1 ||
      fido_assert_id_len(assertion, 0) != credential_id_len ||
      memcmp(fido_assert_id_ptr(assertion, 0), credential_id,
             credential_id_len) != 0) {
    fail("mock response did not return the requested credential ID");
  }
  verify_signature(assertion);

  puts("PASS synthetic discovery, resident ES256 registration, UP/UV request "
       "and flags, credential, RP "
       "hash, and signature");
  fido_assert_free(&assertion);
  fido_cred_free(&cred);
  fido_dev_close(device);
  fido_dev_free(&device);
  fido_dev_info_free(&devices, 1);
  return 0;
}
