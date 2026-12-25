"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { runInNewContext } = require("node:vm");

const inject = readFileSync(require.resolve("./inject.js"), "utf8");

const REQUEST = "enpass-gui-webauthn-request";
const CANCEL = "enpass-gui-webauthn-cancel";
const REPLY = "enpass-gui-webauthn-reply";

function page({
  nativeGet = () => { throw new Error("Unexpected native get"); },
  nativeCreate = () => { throw new Error("Unexpected native create"); },
  hasNativeAPI = true,
  secure = true,
  topLevel = true,
  parentOrigin = "https://example.com",
} = {}) {
  const sent = [];
  const document = new EventTarget();
  for (const type of [REQUEST, CANCEL]) {
    document.addEventListener(type, (event) => sent.push(JSON.parse(event.detail)));
  }
  const window = { isSecureContext: secure, origin: "https://example.com" };
  const parent = { origin: parentOrigin };
  parent.parent = parent;
  window.parent = topLevel ? window : parent;
  window.top = window.parent;
  const navigator = {};
  if (hasNativeAPI) {
    navigator.credentials = { get: nativeGet, create: nativeCreate };
    window.PublicKeyCredential = class {
      static async isUserVerifyingPlatformAuthenticatorAvailable() { return false; }
      static async isConditionalMediationAvailable() { return false; }
    };
    window.AuthenticatorAssertionResponse = class {};
    window.AuthenticatorAttestationResponse = class {};
  }
  runInNewContext(inject, {
    window, navigator, document, CustomEvent,
    location: { hostname: "example.com" },
    ArrayBuffer, Uint8Array, btoa, atob,
    DOMException, setTimeout, clearTimeout, console,
  });
  return {
    get: (options = {}) => navigator.credentials.get({ publicKey: { challenge: new Uint8Array([1]) }, ...options }),
    create: (fields = {}) => navigator.credentials.create({ publicKey: { ...creation, ...fields } }),
    credentials: navigator.credentials,
    window,
    document,
    sent,
    PublicKeyCredential: window.PublicKeyCredential,
    AuthenticatorAssertionResponse: window.AuthenticatorAssertionResponse,
    reply: (request, reply) => document.dispatchEvent(new CustomEvent(REPLY, {
      detail: JSON.stringify({ id: request.id, reply }),
    })),
  };
}

const creation = {
  challenge: new Uint8Array([1]),
  rp: { name: "Example" },
  user: { id: new Uint8Array([2]), name: "test", displayName: "Test User" },
  pubKeyCredParams: [{ type: "public-key", alg: -7 }],
};

const attestation = {
  type: "attestation",
  authenticator_attachment: "platform",
  credential_id: "AQ",
  client_data_json: "Ag",
  authenticator_data: "Aw",
  attestation_object: "BA",
  public_key: "-_8",
  resident_key: true,
};

const assertion = {
  type: "assertion",
  authenticator_attachment: "cross-platform",
  credential_id: "AQ",
  client_data_json: "Ag",
  authenticator_data: "Aw",
  signature: "BA",
  user_handle: null,
};

function json(value) {
  return JSON.parse(JSON.stringify(value));
}

test("the default request is sent to WebKit with the document hostname", async () => {
  const browser = page();
  const pending = browser.get();
  const { id, ...request } = json(browser.sent[0]);
  assert.ok(id);
  assert.deepEqual(request, {
    type: "get",
    challenge: "AQ",
    rp_id: "example.com",
    allow_credentials: [],
    user_verification: "preferred",
  });
  browser.reply(browser.sent[0], assertion);
  await pending;
});

test("publicKey options preserve the bytes of BufferSources and the requested verification and timeout", async () => {
  const browser = page();
  const options = {
    publicKey: {
      challenge: new Uint8Array([0, 251, 255, 0]).subarray(1, 3),
      rpId: "parent.example",
      allowCredentials: [
        { id: new Uint8Array([255, 0]).buffer },
        { id: new DataView(new Uint8Array([0, 250, 1]).buffer, 1, 1) },
      ],
      userVerification: "required",
      timeout: 10_000,
    },
  };
  const pending = browser.get(options);
  const { id, ...request } = json(browser.sent[0]);
  assert.ok(id);
  assert.deepEqual(request, {
    type: "get",
    challenge: "-_8",
    rp_id: "parent.example",
    allow_credentials: ["_wA", "-g"],
    user_verification: "required",
    timeout: 10_000,
  });
  browser.reply(browser.sent[0], assertion);
  await pending;
});

test("BufferSources from a separate realm preserve their bytes and view ranges", async () => {
  const browser = page();
  const foreign = runInNewContext(`({
    challenge: new Uint8Array([0, 251, 255, 1]).buffer,
    allowCredentials: [
      { id: new Uint8Array([0, 17, 18, 0]).subarray(1, 3) },
      { id: new DataView(new Uint8Array([0, 33, 0]).buffer, 1, 1) },
      { id: new Uint8Array([49, 50]).buffer },
    ],
  })`);
  assert.equal(foreign.challenge instanceof ArrayBuffer, false);
  assert.equal(ArrayBuffer.isView(foreign.allowCredentials[0].id), true);
  const pending = browser.get({ publicKey: foreign });
  assert.equal(browser.sent[0].challenge, "APv_AQ");
  assert.deepEqual(browser.sent[0].allow_credentials, ["ERI", "IQ", "MTI"]);
  browser.reply(browser.sent[0], assertion);
  await pending;
});

for (const hasNativeAPI of [true, false]) {
  test(`capabilities are independent of sign-in (native API: ${hasNativeAPI})`, async () => {
    const browser = page({ hasNativeAPI });
    const { PublicKeyCredential } = browser.window;
    assert.equal(await PublicKeyCredential.isConditionalMediationAvailable(), true);
    const first = PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable();
    const pending = browser.get();
    const second = PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable();
    const [before, get, during] = browser.sent;
    for (const query of [before, during]) {
      assert.ok(query.id);
      assert.deepEqual(query, { type: "capabilities", id: query.id });
    }
    assert.notEqual(before.id, during.id);
    browser.reply(during, { type: "capabilities", platform: true });
    assert.equal(await second, true);
    await assert.rejects(browser.create(), { name: "NotAllowedError" });
    browser.reply(get, { ...assertion, authenticator_attachment: "platform" });
    const credential = await pending;
    assert.ok(credential instanceof PublicKeyCredential);
    assert.equal(credential.authenticatorAttachment, "platform");
    assert.equal(credential.toJSON().authenticatorAttachment, "platform");
    browser.reply(before, { type: "capabilities", platform: false });
    assert.equal(await first, false);
    assert.equal(browser.sent.length, 3);
  });
}

test("conditional mediation requires a secure top-level context", async () => {
  for (const context of [{ secure: false }, { topLevel: false }]) {
    const browser = page(context);
    assert.equal(await browser.PublicKeyCredential.isConditionalMediationAvailable(), false);
    await assert.rejects(browser.get({ mediation: "conditional" }), { name: "NotAllowedError" });
    assert.equal(browser.sent.length, 0);
  }
});

test("conditional get ignores the page timeout and accepts a later selection", async () => {
  const browser = page();
  const pending = browser.get({
    mediation: "conditional",
    publicKey: { challenge: new Uint8Array([1]), timeout: 1 },
  });
  const [request] = browser.sent;
  assert.deepEqual(request, {
    type: "get", id: request.id, conditional: true, challenge: "AQ",
    rp_id: "example.com", allow_credentials: [], user_verification: "preferred",
  });
  await new Promise((resolve) => setTimeout(resolve, 10));
  assert.equal(browser.sent.length, 1);
  browser.reply(request, assertion);
  assert.equal((await pending).id, "AQ");
});

for (const operation of ["get", "create"]) {
  test(`explicit ${operation} cancels only the waiting conditional get`, async () => {
    const browser = page();
    const waiting = browser.get({ mediation: "conditional" });
    await assert.rejects(browser.get({ mediation: "conditional" }), { name: "NotAllowedError" });
    const explicit = browser[operation]();
    await assert.rejects(waiting, { name: "AbortError" });
    const [conditional, cancel, request] = browser.sent;
    assert.deepEqual(cancel, { type: "cancel", id: conditional.id });
    assert.equal(request.type, operation);
    assert.notEqual(request.id, conditional.id);
    browser.reply(conditional, { type: "cancelled" });
    browser.reply(request, operation === "get" ? assertion : attestation);
    assert.equal((await explicit).id, "AQ");
  });

  test(`non-publicKey ${operation} delegates only when a native method exists`, async () => {
    const nativeCredential = { id: "native" };
    const options = { password: true };
    function native(received) {
      assert.equal(this, browser.credentials);
      assert.equal(received, options);
      return nativeCredential;
    }
    const browser = page(operation === "get" ? { nativeGet: native } : { nativeCreate: native });
    assert.equal(await browser.credentials[operation](options), nativeCredential);
    assert.equal(browser.sent.length, 0);
    const without = page({ hasNativeAPI: false });
    await assert.rejects(without.credentials[operation](options), { name: "NotAllowedError" });
    assert.equal(without.sent.length, 0);
  });
}

test("create forwards ES256 registration options and returns platform attestation bytes and JSON", async () => {
  const browser = page();
  const pending = browser.create({
    rp: { id: "parent.example", name: "Example" },
    user: { ...creation.user, id: new Uint8Array([1, 251, 255, 0]).subarray(1, 3) },
    pubKeyCredParams: [{ type: "public-key", alg: -257 }, ...creation.pubKeyCredParams],
    excludeCredentials: [{ id: new Uint8Array([255, 0]).buffer }],
    authenticatorSelection: {
      authenticatorAttachment: "platform", residentKey: "preferred", requireResidentKey: true,
      userVerification: "required",
    },
    timeout: 10_000,
    extensions: { credProps: true },
  });
  const [{ id, ...request }] = browser.sent;
  assert.ok(id);
  assert.deepEqual(request, {
    type: "create", challenge: "AQ", rp_id: "parent.example", rp_name: "Example",
    user_id: "-_8", user_name: "test", user_display_name: "Test User", exclude_credentials: ["_wA"],
    user_verification: "required", attachment: "platform", resident_key: "preferred", timeout: 10_000,
  });
  browser.reply({ id }, attestation);
  const credential = await pending;
  assert.ok(credential instanceof browser.PublicKeyCredential);
  assert.equal(credential.authenticatorAttachment, "platform");
  const { response } = credential;
  assert.ok(response instanceof browser.window.AuthenticatorAttestationResponse);
  for (const [buffer, bytes] of [
    [credential.rawId, [1]],
    [response.clientDataJSON, [2]],
    [response.getAuthenticatorData(), [3]],
    [response.attestationObject, [4]],
    [response.getPublicKey(), [251, 255]],
  ]) {
    assert.ok(buffer instanceof ArrayBuffer);
    assert.deepEqual([...new Uint8Array(buffer)], bytes);
  }
  assert.equal(response.getPublicKeyAlgorithm(), -7);
  assert.deepEqual(json(response.getTransports()), ["internal"]);
  assert.deepEqual(json(credential.getClientExtensionResults()), { credProps: { rk: true } });
  const first = credential.toJSON();
  first.response.transports.pop();
  first.clientExtensionResults.credProps.rk = false;
  assert.deepEqual(json(credential), {
    id: "AQ", rawId: "AQ", type: "public-key", authenticatorAttachment: "platform",
    response: {
      clientDataJSON: "Ag", authenticatorData: "Aw", attestationObject: "BA",
      publicKey: "-_8", publicKeyAlgorithm: -7, transports: ["internal"],
    },
    clientExtensionResults: { credProps: { rk: true } },
  });
});

test("without native WebAuthn create uses registration defaults and omits unrequested credProps", async () => {
  const browser = page({ hasNativeAPI: false });
  const pending = browser.create();
  const [{ id, ...request }] = browser.sent;
  assert.deepEqual(request, {
    type: "create", challenge: "AQ", rp_id: "example.com", rp_name: "Example",
    user_id: "Ag", user_name: "test", user_display_name: "Test User", exclude_credentials: [],
    user_verification: "preferred", attachment: null, resident_key: "discouraged",
  });
  browser.reply({ id }, attestation);
  const credential = await pending;
  assert.ok(credential.response instanceof browser.window.AuthenticatorAttestationResponse);
  assert.deepEqual(json(credential.getClientExtensionResults()), {});
  assert.deepEqual(json(credential).clientExtensionResults, {});
});

test("USB registration reports the actual resident key result", async () => {
  const browser = page();
  const pending = browser.create({
    authenticatorSelection: { authenticatorAttachment: "cross-platform", residentKey: "preferred" },
    extensions: { credProps: true },
  });
  const [request] = browser.sent;
  assert.equal(request.attachment, "cross-platform");
  browser.reply(request, { ...attestation, authenticator_attachment: "cross-platform", resident_key: false });
  const credential = await pending;
  assert.equal(credential.authenticatorAttachment, "cross-platform");
  assert.deepEqual(json(credential.response.getTransports()), ["usb"]);
  assert.deepEqual(json(credential.getClientExtensionResults()), { credProps: { rk: false } });
  assert.deepEqual(json(credential).clientExtensionResults, { credProps: { rk: false } });
});

test("legacy requireResidentKey is honored and an excluded credential rejects with InvalidStateError", async () => {
  const browser = page();
  const pending = browser.create({ authenticatorSelection: { requireResidentKey: true } });
  assert.equal(browser.sent[0].resident_key, "required");
  browser.reply(browser.sent[0], { type: "excluded" });
  await assert.rejects(pending, { name: "InvalidStateError" });
});

test("create without an ES256 public-key option rejects before dispatch and never delegates", async () => {
  const browser = page();
  const pubKeyCredParams = [{ type: "public-key", alg: -257 }, { type: "other", alg: -7 }];
  await assert.rejects(browser.create({ pubKeyCredParams }), { name: "NotSupportedError" });
  assert.equal(browser.sent.length, 0);
});

test("invalid registration fields reject before dispatch", async () => {
  const browser = page();
  for (const fields of [
    { authenticatorSelection: { authenticatorAttachment: "unknown" } },
    { authenticatorSelection: { residentKey: "unknown" } },
    { rp: {} },
    { user: { ...creation.user, displayName: undefined } },
  ]) {
    await assert.rejects(browser.create(fields), { name: "TypeError" });
  }
  assert.equal(browser.sent.length, 0);
});

test("JSON option helpers decode challenges, user IDs and credential IDs without changing the input", () => {
  const { PublicKeyCredential } = page({ hasNativeAPI: false });
  const descriptor = { id: "-_8", type: "public-key", transports: ["usb"] };
  const registration = {
    ...creation, challenge: "AQ", user: { ...creation.user, id: "Ag" }, excludeCredentials: [descriptor],
  };
  const create = PublicKeyCredential.parseCreationOptionsFromJSON(registration);
  const get = PublicKeyCredential.parseRequestOptionsFromJSON({ challenge: "Aw", allowCredentials: [descriptor] });
  assert.deepEqual([...new Uint8Array(create.challenge)], [1]);
  assert.deepEqual([...new Uint8Array(create.user.id)], [2]);
  assert.deepEqual([...new Uint8Array(get.challenge)], [3]);
  for (const decoded of [create.excludeCredentials[0], get.allowCredentials[0]]) {
    assert.deepEqual([...new Uint8Array(decoded.id)], [251, 255]);
    assert.deepEqual(decoded.transports, ["usb"]);
  }
  assert.equal(descriptor.id, "-_8");
  assert.equal(registration.user.id, "Ag");
  assert.throws(() => PublicKeyCredential.parseRequestOptionsFromJSON({ challenge: "!" }), { name: "EncodingError" });
});

test("credential properties contain the reply bytes and its methods can be replaced", async () => {
  const browser = page();
  const pending = browser.get();
  browser.reply(browser.sent[0], assertion);
  const credential = await pending;
  assert.ok(credential instanceof browser.PublicKeyCredential);
  assert.ok(credential.response instanceof browser.AuthenticatorAssertionResponse);
  assert.equal(credential.id, "AQ");
  assert.equal(credential.type, "public-key");
  assert.equal(credential.authenticatorAttachment, "cross-platform");
  for (const [buffer, byte] of [
    [credential.rawId, 1],
    [credential.response.clientDataJSON, 2],
    [credential.response.authenticatorData, 3],
    [credential.response.signature, 4],
  ]) {
    assert.ok(buffer instanceof ArrayBuffer);
    assert.deepEqual([...new Uint8Array(buffer)], [byte]);
  }
  assert.deepEqual(json(credential.getClientExtensionResults()), {});
  assert.deepEqual(json(credential), {
    id: "AQ",
    rawId: "AQ",
    type: "public-key",
    authenticatorAttachment: "cross-platform",
    response: { clientDataJSON: "Ag", authenticatorData: "Aw", signature: "BA", userHandle: null },
    clientExtensionResults: {},
  });
  const original = credential.toJSON;
  credential.toJSON = () => ({ ...original(), extra: true });
  assert.equal(credential.toJSON().extra, true);
  credential.getClientExtensionResults = () => ({ changed: true });
  assert.equal(credential.getClientExtensionResults().changed, true);
  assert.equal(delete credential.toJSON, true);
  assert.equal(delete credential.getClientExtensionResults, true);
});

for (const { name, userHandle, expectedBytes, expectedJSON } of [
  { name: "null", userHandle: null, expectedBytes: null, expectedJSON: null },
  { name: "present", userHandle: "-_8", expectedBytes: [251, 255], expectedJSON: "-_8" },
  { name: "omitted", userHandle: undefined, expectedBytes: null, expectedJSON: null },
  { name: "empty", userHandle: "", expectedBytes: [], expectedJSON: "" },
]) {
  test(`assertion with ${name} userHandle agrees with toJSON`, async () => {
    const browser = page();
    const pending = browser.get();
    browser.reply(browser.sent[0], { ...assertion, user_handle: userHandle });
    const credential = await pending;
    const handle = credential.response.userHandle;
    if (expectedBytes === null) {
      assert.equal(handle, null);
    } else {
      assert.ok(handle instanceof ArrayBuffer);
      assert.deepEqual([...new Uint8Array(handle)], expectedBytes);
    }
    assert.equal(credential.toJSON().response.userHandle, expectedJSON);
  });
}

test("editing a serialized credential does not affect later serializations", async () => {
  const browser = page();
  const pending = browser.get();
  browser.reply(browser.sent[0], assertion);
  const credential = await pending;
  const first = credential.toJSON();
  first.id = "changed";
  first.response.signature = "changed";
  first.clientExtensionResults.changed = true;
  const fresh = credential.toJSON();
  assert.equal(fresh.id, assertion.credential_id);
  assert.equal(fresh.response.signature, assertion.signature);
  assert.equal(fresh.clientExtensionResults.changed, undefined);
});

test("a concurrent get rejects without affecting the first request", async () => {
  const browser = page();
  const first = browser.get();
  await assert.rejects(browser.get(), { name: "NotAllowedError" });
  assert.equal(browser.sent.length, 1);
  browser.reply(browser.sent[0], assertion);
  assert.equal((await first).id, "AQ");
  const next = browser.get();
  browser.reply(browser.sent[1], assertion);
  assert.equal((await next).id, "AQ");
});

for (const type of ["denied", "not_allowed", "cancelled", "no_credential", "unavailable", "error"]) {
  test(`${type} rejects with NotAllowedError without falling back`, async () => {
    const browser = page();
    for (const operation of ["get", "create"]) {
      const pending = browser[operation]();
      browser.reply(browser.sent.at(-1), { type });
      await assert.rejects(pending, { name: "NotAllowedError" });
    }
  });
}

test("a page abort before handling native cancellation takes precedence", async () => {
  const browser = page();
  const controller = new AbortController();
  const pending = browser.get({ signal: controller.signal });
  browser.reply(browser.sent[0], { type: "cancelled" });
  const reason = new Error("page stopped the request");
  controller.abort(reason);
  await assert.rejects(pending, (error) => error === reason);
});

for (const reply of [{ type: "unexpected" }, {}, null, undefined]) {
  test(`malformed or unknown reply ${JSON.stringify(reply)} rejects without falling back`, async () => {
    const browser = page();
    const pending = browser.get();
    browser.reply(browser.sent[0], reply);
    await assert.rejects(pending, /Unexpected Enpass passkey reply type:/);
  });
}

test("already-aborted requests reject with the signal reason before sending anything", async () => {
  const browser = page();
  const controller = new AbortController();
  const reason = new Error("SPA navigation");
  controller.abort(reason);
  await assert.rejects(browser.get({ signal: controller.signal }), (error) => error === reason);
  assert.equal(browser.sent.length, 0);
});

test("abort while waiting cancels only that request and ignores a late reply", async () => {
  const browser = page();
  const controller = new AbortController();
  const pending = browser.get({ signal: controller.signal });
  const first = browser.sent[0];
  const reason = new Error("new ceremony");
  controller.abort(reason);
  await assert.rejects(pending, (error) => error === reason);
  assert.deepEqual(json(browser.sent[1]), { type: "cancel", id: first.id });

  const next = browser.get();
  const second = browser.sent[2];
  assert.notEqual(first.id, second.id);
  browser.reply(first, { type: "denied" });
  browser.reply(second, assertion);
  assert.equal((await next).id, "AQ");
});

test("a signal without a reason rejects with AbortError", async () => {
  const browser = page();
  const signal = new EventTarget();
  signal.aborted = false;
  const pending = browser.get({ signal });
  signal.aborted = true;
  signal.dispatchEvent(new Event("abort"));
  await assert.rejects(pending, { name: "AbortError" });
  assert.deepEqual(json(browser.sent[1]), { type: "cancel", id: browser.sent[0].id });
});

test("publicKey timeout cancels the request and a subsequent request can succeed", async () => {
  const browser = page();
  const pending = browser.get({ publicKey: { challenge: new Uint8Array([1]), timeout: 5 } });
  await assert.rejects(pending, { name: "AbortError" });
  assert.equal(browser.sent.length, 2);
  assert.deepEqual(json(browser.sent[1]), { type: "cancel", id: browser.sent[0].id });
  const next = browser.get();
  browser.reply(browser.sent[0], assertion);
  browser.reply(browser.sent[2], { ...assertion, credential_id: "Ag" });
  assert.equal((await next).id, "Ag");
});

test("abort after a completed request sends no cancel", async () => {
  const browser = page();
  const controller = new AbortController();
  const pending = browser.get({ signal: controller.signal });
  browser.reply(browser.sent[0], assertion);
  await pending;
  controller.abort();
  assert.equal(browser.sent.length, 1);
});

test("unrelated and malformed replies are ignored and the first valid reply wins", async () => {
  const browser = page();
  const pending = browser.get();
  browser.document.dispatchEvent(new CustomEvent(REPLY, { detail: "not json" }));
  browser.document.dispatchEvent(new CustomEvent(REPLY, { detail: { id: browser.sent[0].id } }));
  browser.reply({ id: "unrelated" }, { type: "denied" });
  browser.reply(browser.sent[0], assertion);
  browser.reply(browser.sent[0], { type: "denied" });
  assert.equal((await pending).id, "AQ");
});

test("a frame gets the API only when its ancestors share its origin", async () => {
  const same = page({ topLevel: false });
  const pending = same.get();
  assert.equal(same.sent[0].type, "get");
  same.reply(same.sent[0], { type: "denied" });
  await assert.rejects(pending, { name: "NotAllowedError" });

  const nativeGet = () => "native";
  const foreign = page({ topLevel: false, parentOrigin: "https://other.example", nativeGet });
  assert.equal(foreign.get(), "native");
  assert.equal(foreign.sent.length, 0);
});

test("an AppID is sent and its use is reported only when the site asks", async () => {
  const assertion = {
    type: "assertion", credential_id: "AQ", client_data_json: "Ag",
    authenticator_data: "Aw", signature: "BA", user_handle: null, app_id: true,
  };
  const publicKey = { challenge: new Uint8Array([1]) };
  const browser = page();
  const withAppId = browser.get({
    publicKey: { ...publicKey, extensions: { appid: "https://example.com" } },
  });
  assert.equal(browser.sent[0].app_id, "https://example.com");
  browser.reply(browser.sent[0], assertion);
  assert.equal((await withAppId).getClientExtensionResults().appid, true);

  const without = browser.get({ publicKey });
  assert.equal("app_id" in browser.sent[1], false);
  browser.reply(browser.sent[1], assertion);
  assert.equal("appid" in (await without).getClientExtensionResults(), false);
});

test("create sends appidExclude and reports that it was used", async () => {
  const browser = page();
  const pending = browser.create({ extensions: { appidExclude: "https://example.com" } });
  assert.equal(browser.sent[0].app_id, "https://example.com");
  browser.reply(browser.sent[0], attestation);
  assert.equal((await pending).getClientExtensionResults().appidExclude, true);
});
