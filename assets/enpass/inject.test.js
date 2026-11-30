"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { runInNewContext } = require("node:vm");

const inject = readFileSync(require.resolve("./inject.js"), "utf8");

const REQUEST = "enpass-gui-webauthn-request";
const CANCEL = "enpass-gui-webauthn-cancel";
const REPLY = "enpass-gui-webauthn-reply";

function page({ nativeGet = () => { throw new Error("Unexpected native get"); }, hasNativeAPI = true } = {}) {
  const sent = [];
  const document = new EventTarget();
  for (const type of [REQUEST, CANCEL]) {
    document.addEventListener(type, (event) => sent.push(JSON.parse(event.detail)));
  }
  const window = hasNativeAPI ? { PublicKeyCredential: class {}, AuthenticatorAssertionResponse: class {} } : {};
  const navigator = hasNativeAPI ? { credentials: { get: nativeGet } } : {};
  runInNewContext(inject, {
    window, navigator, document, CustomEvent,
    location: { hostname: "example.com" },
    ArrayBuffer, Uint8Array, btoa, atob,
    DOMException, setTimeout, clearTimeout, console,
  });
  return {
    get: (options = {}) => navigator.credentials.get({ publicKey: { challenge: new Uint8Array([1]) }, ...options }),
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

const assertion = {
  type: "assertion",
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

test("without native WebAuthn the script provides credential feature checks and sign-in", async () => {
  const browser = page({ hasNativeAPI: false });
  const { PublicKeyCredential } = browser.window;
  assert.equal(await PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable(), false);
  assert.equal(await PublicKeyCredential.isConditionalMediationAvailable(), false);
  await assert.rejects(browser.credentials.create({ publicKey: {} }), { name: "NotSupportedError" });
  const pending = browser.get();
  browser.reply(browser.sent[0], assertion);
  const credential = await pending;
  assert.ok(credential instanceof PublicKeyCredential);
  assert.deepEqual([...new Uint8Array(credential.response.signature)], [4]);
});

for (const type of ["no_credential", "unavailable", "error"]) {
  test(`without native WebAuthn, ${type} rejects with NotAllowedError`, async () => {
    const browser = page({ hasNativeAPI: false });
    const pending = browser.get();
    browser.reply(browser.sent[0], { type });
    await assert.rejects(pending, { name: "NotAllowedError" });
  });
}

test("without native WebAuthn, password and conditional requests reject without sending events", async () => {
  const browser = page({ hasNativeAPI: false });
  await assert.rejects(browser.credentials.get({ password: true }), { name: "NotAllowedError" });
  await assert.rejects(browser.get({ mediation: "conditional" }), { name: "NotAllowedError" });
  assert.equal(browser.sent.length, 0);
});

for (const options of [undefined, { password: true }, { mediation: "conditional", publicKey: { challenge: new Uint8Array([1]) } }]) {
  test(`native request ${JSON.stringify(options)} goes directly to the original method`, async () => {
    const nativeCredential = { id: "native" };
    const browser = page({ nativeGet(received) {
      assert.equal(this, browser.credentials);
      assert.equal(received, options);
      return nativeCredential;
    } });
    assert.equal(await browser.credentials.get(options), nativeCredential);
    assert.equal(browser.sent.length, 0);
  });
}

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

for (const type of ["no_credential", "unavailable", "error"]) {
  test(`${type} uses the captured native method with the original options`, async () => {
    const nativeCredential = { id: "native" };
    const options = { publicKey: { challenge: new Uint8Array([1]) } };
    let calls = 0;
    const browser = page({ nativeGet(received) {
      assert.equal(this, browser.credentials);
      assert.equal(received, options);
      calls++;
      return nativeCredential;
    } });
    const pending = browser.credentials.get(options);
    browser.credentials.get = () => { throw new Error("Unexpected replacement native get"); };
    browser.reply(browser.sent[0], { type });
    assert.equal(await pending, nativeCredential);
    assert.equal(calls, 1);
  });
}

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

for (const type of ["denied", "not_allowed", "cancelled"]) {
  test(`${type} rejects with NotAllowedError without falling back`, async () => {
    const browser = page();
    const pending = browser.get();
    browser.reply(browser.sent[0], { type });
    await assert.rejects(pending, { name: "NotAllowedError" });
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
