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

function request(id) {
  return { type: "get", id, challenge: "AQ", rp_id: "example.com", allow_credentials: [], user_verification: "preferred" };
}

function browser({ hasHandler = true } = {}) {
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
  runInNewContext(bridge, { window, document, CustomEvent, console });
  function dispatch(type, message) {
    document.dispatchEvent(new CustomEvent(type, { detail: JSON.stringify(message) }));
  }
  return {
    document, window, enpass, sent, replies, dispatch,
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
  const message = { ...request("first"), timeout: 1000, origin: "https://ignored.example" };
  page.dispatch(REQUEST, message);
  assert.deepEqual(page.sent, [{ ...request("first"), timeout: 1000 }]);
  page.reply("first", { type: "no_credential" });
  await flush();
  assert.deepEqual(page.replies, [{ id: "first", reply: { type: "no_credential" } }]);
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

test("only the first request is forwarded, and duplicate requests never produce additional replies", async () => {
  const page = browser();
  page.dispatch(REQUEST, request("first"));
  page.dispatch(REQUEST, request("first"));
  page.dispatch(REQUEST, request("second"));
  page.dispatch(REQUEST, request("second"));
  assert.deepEqual(page.sent, [request("first")]);
  assert.equal(page.replies.length, 1);
  assert.equal(page.replies[0].id, "second");
  assert.equal(page.replies[0].reply.type, "denied");
  page.reply("first", { type: "no_credential" });
  await flush();
  page.dispatch(REQUEST, request("first"));
  assert.equal(page.replies.length, 2);
  assert.equal(page.replies[1].id, "first");
  assert.deepEqual(page.sent, [request("first")]);
  page.dispatch(REQUEST, request("next"));
  assert.deepEqual(page.sent, [request("first"), request("next")]);
});

test("cancellation forwards only the matching ID and ignores late replies", async () => {
  const page = browser();
  page.dispatch(REQUEST, request("first"));
  page.dispatch(CANCEL, { type: "cancel", id: "other" });
  page.dispatch(CANCEL, { type: "cancel", id: "first" });
  page.dispatch(CANCEL, { type: "cancel", id: "first" });
  page.dispatch(REQUEST, request("first"));
  page.dispatch(REQUEST, request("next"));
  assert.deepEqual(page.sent, [request("first"), { type: "cancel", id: "first" }, request("next")]);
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
  assert.deepEqual(page.sent, [request("first"), request("next")]);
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
  const window = {};
  const navigator = {};
  runInNewContext(inject, {
    window, navigator, document: page.document, CustomEvent,
    location: { hostname: "example.com" },
    ArrayBuffer, Uint8Array, btoa, atob, DOMException, setTimeout, clearTimeout,
  });
  const options = { publicKey: { challenge: new Uint8Array([42]) } };
  const pending = navigator.credentials.get(options);
  assert.equal(window.webkit, undefined);
  assert.equal(page.sent[0].challenge, "Kg");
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
