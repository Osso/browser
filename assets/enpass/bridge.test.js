"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { runInNewContext } = require("node:vm");

const bridge = readFileSync(require.resolve("./bridge.js"), "utf8");
const inject = readFileSync(require.resolve("./inject.js"), "utf8");
const REQUEST = "enpass-gui-webauthn-request";
const CANCEL = "enpass-gui-webauthn-cancel";
const REPLY = "enpass-gui-webauthn-reply";

const ORIGIN = "https://example.com";

function base64url(size) {
  return Buffer.alloc(size, 42).toString("base64url");
}

function request(id) {
  return { type: "get", id, challenge: base64url(16), rp_id: "example.com", allow_credentials: [], user_verification: "preferred" };
}

function nativeRequest(id, overrides = {}) {
  const { id: requestId, ...fields } = request(id);
  return { type: "passkey", id: requestId, conditional: false, page: { ...fields, document_origin: ORIGIN, ...overrides } };
}

function browser({ hasHandler = true, origin = ORIGIN } = {}) {
  const document = new EventTarget();
  const sent = [];
  const pending = new Map();
  const replies = [];
  const enpass = {
    postMessage(message) {
      assert.equal(this, enpass);
      sent.push(JSON.parse(JSON.stringify(message)));
      if (message.type === "cancel") return Promise.resolve({});
      return new Promise((resolve, reject) => pending.set(message.id, { resolve, reject }));
    },
  };
  const window = hasHandler ? { webkit: { messageHandlers: { enpass } } } : {};
  document.addEventListener(REPLY, (event) => replies.push(JSON.parse(event.detail)));
  const self = Object.assign(new EventTarget(), { origin });
  runInNewContext(bridge, { window, self, document, CustomEvent, TextEncoder, console });
  function dispatch(type, message) {
    document.dispatchEvent(new CustomEvent(type, { detail: JSON.stringify(message) }));
  }
  return {
    document, window, self, enpass, sent, replies, dispatch,
    reply: (id, reply) => pending.get(id).resolve(reply),
    reject: (id, error) => pending.get(id).reject(error),
  };
}

function flush() {
  return new Promise((resolve) => setImmediate(resolve));
}

test("the bridge forwards the exact request fields through the captured WebKit handler", async () => {
  const page = browser();
  page.window.webkit = {};
  page.enpass.postMessage = () => { throw new Error("Unexpected replacement handler"); };
  const message = {
    ...request("first"), timeout: 1000, origin: "https://ignored.example",
    document_origin: "https://ignored.example",
  };
  page.dispatch(REQUEST, message);
  assert.deepEqual(page.sent, [nativeRequest("first", { timeout: 1000 })]);
  page.reply("first", { type: "no_credential" });
  await flush();
  assert.deepEqual(page.replies, [{ id: "first", reply: { type: "no_credential" } }]);
});

test("the opaque document origin is sent without substituting the page URL", () => {
  const page = browser({ origin: "null" });
  page.dispatch(REQUEST, request("first"));
  assert.deepEqual(page.sent, [nativeRequest("first", { document_origin: "null" })]);
});

test("invalid event details and request shapes never reach the native handler", () => {
  const page = browser();
  for (const detail of [null, {}, "invalid json"]) {
    page.document.dispatchEvent(new CustomEvent(REQUEST, { detail }));
  }
  for (const message of [null, {}, request(""), { ...request("a"), challenge: 1 },
    { ...request("b"), allow_credentials: [1] }, { ...request("c"), timeout: -1 },
    { ...request("d"), type: "cancel" }]) {
    page.dispatch(REQUEST, message);
  }
  page.dispatch(CANCEL, { type: "cancel", id: "unknown" });
  assert.deepEqual(page.sent, []);
  assert.deepEqual(page.replies, []);
});

test("out-of-bounds requests reply not_allowed without contacting native WebKit", () => {
  const page = browser();
  const cases = [
    { challenge: base64url(15) },
    { challenge: base64url(4097) },
    { allow_credentials: Array(65).fill(base64url(1)) },
    { allow_credentials: [base64url(1025)] },
    { rp_id: "r".repeat(254) },
    { allow_credentials: Array(64).fill(base64url(1024)) },
  ];
  for (const [index, fields] of cases.entries()) {
    const id = `oversized-${index}`;
    page.dispatch(REQUEST, { ...request(id), ...fields });
    assert.deepEqual(page.replies.at(-1), { id, reply: { type: "not_allowed" } });
  }
  assert.deepEqual(page.sent, []);
  assert.equal(page.replies.length, cases.length);
  page.dispatch(REQUEST, request("valid"));
  assert.deepEqual(page.sent, [nativeRequest("valid")]);
});

test("the exact field limits are accepted within the total message budget", () => {
  const page = browser();
  const fields = {
    challenge: base64url(4096),
    allow_credentials: [base64url(1024), ...Array(63).fill(base64url(1))],
    rp_id: "r".repeat(253),
  };
  page.dispatch(REQUEST, { ...request("maximum"), ...fields });
  assert.deepEqual(page.sent, [nativeRequest("maximum", fields)]);
});

test("the total serialized message limit is measured in UTF-8 bytes", async () => {
  const page = browser();
  const limit = 64 * 1024;
  const available = limit - Buffer.byteLength(JSON.stringify(nativeRequest("")));
  const exactId = "é".repeat(Math.floor(available / 2)) + "x".repeat(available % 2);
  const oversizedId = exactId + "x";
  page.dispatch(REQUEST, request(oversizedId));
  assert.deepEqual(page.replies, [{ id: oversizedId, reply: { type: "not_allowed" } }]);
  assert.deepEqual(page.sent, []);
  page.dispatch(REQUEST, request(exactId));
  assert.equal(page.sent.length, 1);
  assert.equal(Buffer.byteLength(JSON.stringify(page.sent[0])), limit);
  page.reply(exactId, { type: "no_credential" });
  await flush();
  assert.deepEqual(page.replies.at(-1), { id: exactId, reply: { type: "no_credential" } });
});

test("only the first request is forwarded, and duplicate requests never produce additional replies", async () => {
  const page = browser();
  page.dispatch(REQUEST, request("first"));
  page.dispatch(REQUEST, request("first"));
  page.dispatch(REQUEST, request("second"));
  page.dispatch(REQUEST, request("second"));
  assert.deepEqual(page.sent, [nativeRequest("first")]);
  assert.equal(page.replies.length, 1);
  assert.equal(page.replies[0].id, "second");
  assert.equal(page.replies[0].reply.type, "denied");
  page.reply("first", { type: "no_credential" });
  await flush();
  page.dispatch(REQUEST, request("first"));
  assert.equal(page.replies.length, 2);
  assert.equal(page.replies[1].id, "first");
  assert.deepEqual(page.sent, [nativeRequest("first")]);
  page.dispatch(REQUEST, request("next"));
  assert.deepEqual(page.sent, [nativeRequest("first"), nativeRequest("next")]);
});

test("replay history keeps the last 64 completed requests", async () => {
  const page = browser();
  for (let index = 0; index < 65; index++) {
    const id = `request-${index}`;
    page.dispatch(REQUEST, request(id));
    page.reply(id, { type: "no_credential" });
    await flush();
  }
  page.dispatch(REQUEST, request("request-1"));
  page.dispatch(REQUEST, request("request-64"));
  assert.equal(page.sent.length, 65);
  page.dispatch(REQUEST, request("request-0"));
  assert.deepEqual(page.sent.at(-1), nativeRequest("request-0"));
  assert.equal(page.sent.length, 66);
});

test("cancellation forwards only the matching ID and ignores late replies", async () => {
  const page = browser();
  page.dispatch(REQUEST, request("first"));
  page.dispatch(CANCEL, { type: "cancel", id: "other" });
  page.dispatch(CANCEL, { type: "cancel", id: "first" });
  page.dispatch(CANCEL, { type: "cancel", id: "first" });
  page.dispatch(REQUEST, request("first"));
  page.dispatch(REQUEST, request("next"));
  assert.deepEqual(page.sent, [nativeRequest("first"), { type: "cancel", id: "first" }, nativeRequest("next")]);
  page.reply("first", { type: "denied" });
  page.reply("next", { type: "no_credential" });
  await flush();
  assert.deepEqual(page.replies, [{ id: "next", reply: { type: "no_credential" } }]);
});

test("a rejected native call makes the bridge available for a subsequent request", async () => {
  const page = browser();
  page.dispatch(REQUEST, request("first"));
  page.reject("first", new Error("Connection lost"));
  await flush();
  assert.equal(page.replies[0].id, "first");
  assert.equal(page.replies[0].reply.type, "unavailable");
  page.dispatch(REQUEST, request("next"));
  assert.deepEqual(page.sent, [nativeRequest("first"), nativeRequest("next")]);
});

for (const type of ["not_allowed", "cancelled"]) {
  test(`native ${type} is forwarded unchanged and the next request can proceed`, async () => {
    const page = browser();
    page.dispatch(REQUEST, request("first"));
    page.reply("first", { type });
    await flush();
    assert.deepEqual(page.replies, [{ id: "first", reply: { type } }]);
    page.dispatch(REQUEST, request("next"));
    assert.deepEqual(page.sent, [nativeRequest("first"), nativeRequest("next")]);
  });
}

test("a platform probe runs independently of a conditional request", async () => {
  const page = browser();
  page.dispatch(REQUEST, { ...request("login"), conditional: true });
  page.dispatch(REQUEST, { type: "capabilities", id: "probe", document_origin: "https://wrong.test" });
  assert.deepEqual(page.sent, [{ ...nativeRequest("login"), conditional: true },
    { type: "capabilities", document_origin: ORIGIN }]);
  page.reply(undefined, { type: "capabilities", platform: true });
  await flush();
  assert.deepEqual(page.replies, [{ id: "probe", reply: { type: "capabilities", platform: true } }]);
  page.dispatch(CANCEL, { type: "cancel", id: "login" });
  assert.deepEqual(page.sent.at(-1), { type: "cancel", id: "login" });
});

test("registration bounds the user and exclusions and uses the isolated origin", () => {
  const page = browser();
  const create = { type: "create", challenge: base64url(16), rp_id: "example.com", rp_name: "Example",
    user_name: "person", user_display_name: "Person", user_id: "AQID", user_verification: "required",
    attachment: "platform", resident_key: "required", exclude_credentials: ["AQID"] };
  for (const bad of [{ user_id: "" }, { user_id: base64url(65) }, { exclude_credentials: [base64url(1025)] }]) {
    page.dispatch(REQUEST, { id: "bad", ...create, ...bad });
    assert.equal(page.replies.at(-1).reply.type, "not_allowed");
  }
  page.dispatch(REQUEST, { ...create, id: "save", document_origin: "https://wrong.test" });
  assert.deepEqual(page.sent, [{ type: "passkey", id: "save", conditional: false, page: { ...create, document_origin: ORIGIN } }]);
});

test("an absent isolated-world handler replies unavailable", async () => {
  const page = browser({ hasHandler: false });
  page.dispatch(REQUEST, request("first"));
  await flush();
  assert.equal(page.replies[0].id, "first");
  assert.equal(page.replies[0].reply.type, "unavailable");
});

test("both injected scripts complete a request across their separate worlds", async () => {
  const page = browser();
  const window = { origin: ORIGIN };
  window.parent = window;
  const navigator = {};
  runInNewContext(inject, {
    window, navigator, document: page.document, CustomEvent,
    location: { hostname: "example.com" },
    ArrayBuffer, Uint8Array, btoa, atob, DOMException, setTimeout, clearTimeout,
  });
  const options = { publicKey: { challenge: new Uint8Array(16).fill(42) } };
  const pending = navigator.credentials.get(options);
  assert.equal(window.webkit, undefined);
  assert.equal(page.sent[0].page.challenge, base64url(16));
  const assertion = {
    type: "assertion", credential_id: "AQ", client_data_json: "Ag",
    authenticator_data: "Aw", signature: "BA", user_handle: null,
  };
  page.reply(page.sent[0].id, assertion);
  const credential = await pending;
  assert.ok(credential instanceof window.PublicKeyCredential);
  assert.equal(credential.id, "AQ");
  assert.deepEqual([...new Uint8Array(credential.response.signature)], [4]);

  const controller = new AbortController();
  const aborted = navigator.credentials.get({ ...options, signal: controller.signal });
  controller.abort();
  await assert.rejects(aborted, { name: "AbortError" });
  assert.deepEqual(page.sent[2], { type: "cancel", id: page.sent[1].id });
});

test("the bridge forwards an AppID and rejects one that is not text", () => {
  const page = browser();
  page.dispatch(REQUEST, { ...request("bad"), app_id: 7 });
  assert.equal(page.sent.length, 0);
  page.dispatch(REQUEST, { ...request("first"), app_id: ORIGIN });
  assert.deepEqual(page.sent, [nativeRequest("first", { app_id: ORIGIN })]);
});

test("a frame that goes away cancels its active request once", () => {
  const page = browser();
  page.self.dispatchEvent(new Event("pagehide"));
  assert.equal(page.sent.length, 0);
  page.dispatch(REQUEST, request("first"));
  page.self.dispatchEvent(new Event("pagehide"));
  page.self.dispatchEvent(new Event("pagehide"));
  assert.deepEqual(page.sent.slice(1), [{ type: "cancel", id: "first" }]);
});
