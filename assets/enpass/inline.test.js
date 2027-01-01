"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { runInNewContext } = require("node:vm");
const test = require("node:test");

const source = readFileSync(require.resolve("./inline.js"), "utf8");

class Element extends EventTarget {
  constructor(name) {
    super();
    this.localName = name;
    this.style = {};
    this.attributes = {};
    this.isConnected = true;
    this.type = "";
  }
  attachShadow() {
    this.shadow = { append: (...children) => { this.shadow.children = children; } };
    return this.shadow;
  }
  setAttribute(name, value) { this.attributes[name] = value; }
  getAttribute(name) { return this.attributes[name] ?? null; }
  append(element) { this.child = element; element.parentElement = this; }
  removeAttribute(name) { delete this.attributes[name]; }
  matches() { return false; }
  getRootNode() { return {}; }
}

class Input extends Element {
  constructor(type, details = {}) {
    super("input");
    Object.assign(this, { type, name: "", id: "", placeholder: "", autocomplete: "", disabled: false, readOnly: false }, details);
    this.backgroundColor = details.backgroundColor ?? "rgb(255, 255, 255)";
    this.rect = details.rect ?? { left: 20, right: 220, top: 40, bottom: 72, width: 200, height: 32 };
  }
  getBoundingClientRect() { return this.rect; }
}

// Puts the document in a frame of `parent`, the top document.
function embed(context, parent) {
  delete context.__enpassDocument;
  context.__enpassFill = () => true;
  context.__enpassRoot = parent;
  context.parent = parent;
  context.frameElement = {
    clientLeft: 2, clientTop: 3,
    getBoundingClientRect: () => ({ left: 100, top: 200 }),
  };
}

function setup({ origin = "https://example.test", foreignFrame = false, parentView, hasRoot = true } = {}) {
  const messages = [];
  const listeners = {};
  const windowListeners = {};
  const html = new Element("html");
  const doc = {
    documentElement: hasRoot ? html : null,
    activeElement: null,
    createElement: (name) => new Element(name),
    createElementNS: (_namespace, name) => new Element(name),
    addEventListener: (name, fn) => { (listeners[name] ??= []).push(fn); },
  };
  const context = {
    document: doc,
    self: { origin },
    HTMLInputElement: Input,
    ShadowRoot: class {},
    URL,
    innerWidth: 800,
    innerHeight: 600,
    getComputedStyle: (node) => ({ display: "block", visibility: "visible", opacity: node.opacity ?? "1", backgroundColor: node.backgroundColor ?? "transparent" }),
    addEventListener(name, fn) { (windowListeners[name] ??= []).push(fn); },
    queueMicrotask,
    globalThis: null,
    webkit: { messageHandlers: { enpass: { postMessage(message) { messages.push(message); } } } },
    __enpassDocument: "doc-1",
  };
  context.globalThis = context;
  context.__enpassRoot = foreignFrame ? null : context;
  if (parentView) embed(context, parentView);
  runInNewContext(source, context);
  return {
    context, doc, listeners, windowListeners, messages,
    get host() { return doc.documentElement?.child; },
    get button() { return doc.documentElement?.child?.shadow.children[1]; },
  };
}

function focus(env, input) {
  env.doc.activeElement = input;
  for (const fn of env.listeners.focusin ?? []) fn({ target: input, composedPath: () => [input] });
}

function activate(env, isTrusted = true) {
  for (const fn of env.button.listeners?.click ?? []) fn({ isTrusted, detail: 0 });
}

// EventTarget keeps listeners privately. Capture the button's addEventListener for test activation.
const addEventListener = Element.prototype.addEventListener;
Element.prototype.addEventListener = function (name, fn, options) {
  (this.listeners ??= {})[name] ??= [];
  this.listeners[name].push(fn);
  return addEventListener.call(this, name, fn, options);
};

test("only a trusted address click requests Enpass for the bound document", () => {
  const env = setup();
  const input = new Input("text", { name: "address_line1" });
  env.context.__enpassAddressTarget = field => field === input ? async () => true : null;
  env.context.crypto = { randomUUID: () => "address-1" };
  focus(env, input);
  assert.equal(env.button, undefined);
  env.context.__enpassDesktop = true;
  env.context.__enpassAutomatic = false;
  env.doc.visibilityState = "hidden";
  focus(env, input);
  assert.equal(env.button, undefined);
  env.doc.visibilityState = "visible";
  focus(env, input);
  assert.equal(env.button.getAttribute("aria-label"), "Fill address from Enpass");
  activate(env, false);
  assert.equal(env.messages.length, 0);
  activate(env);
  assert.deepEqual(JSON.parse(JSON.stringify(env.messages[0])), {
    type: "open_logins", address_request: "address-1", username_only: false,
    field_bounds: { left: 20, top: 40, right: 220, bottom: 72 },
    document_id: "doc-1", document_origin: "https://example.test",
  });
});

test("only a trailing webauthn token offers a conditional passkey", () => {
  for (const [value, expected] of [["username WEBAUTHN ", true], ["webauthn username", false]]) {
    const env = setup();
    const input = new Input("text");
    input.setAttribute("autocomplete", value);
    focus(env, input);
    activate(env);
    assert.equal(env.messages[0].webauthn, expected);
  }
});

test("trusted activation sends only the origin-bound open request and captures its actual field", () => {
  const env = setup();
  const input = new Input("email", { name: "email" });
  focus(env, input);
  assert.equal(env.host.style.display, "block");
  activate(env, false);
  assert.equal(env.messages.length, 0);
  assert.equal(env.context.__enpassFillTarget, undefined);
  // Layout can change between focus and activation without a scroll or resize.
  input.rect = { left: 40.5, right: 240.5, top: 108, bottom: 140, width: 200, height: 32 };
  activate(env);
  assert.deepEqual(JSON.parse(JSON.stringify(env.messages)), [{
    type: "open_logins", document_id: "doc-1", document_origin: "https://example.test", username_only: true, webauthn: false,
    field_bounds: { left: 40.5, top: 108, right: 240.5, bottom: 140 },
  }]);
  assert.equal(env.context.__enpassFillTarget, input);
  assert.equal(env.context.__enpassFillTargetType, "email");
  const secondInput = new Input("password");
  focus(env, secondInput);
  assert.equal(env.context.__enpassFillTarget, input);
  assert.equal(env.context.__enpassFillTargetType, "email");
});

test("activation rejects a field that moved outside the viewport after focus", () => {
  const env = setup();
  const input = new Input("password");
  focus(env, input);
  input.rect = { ...input.rect, top: 600, bottom: 632 };
  activate(env);
  assert.equal(env.messages.length, 0);
  assert.equal(env.context.__enpassFillTarget, undefined);
});

test("keyboard-generated trusted activation is accepted", () => {
  const env = setup();
  const input = new Input("text", { autocomplete: "username" });
  focus(env, input);
  activate(env, true);
  assert.equal(env.messages[0].username_only, true);
  assert.equal(env.context.__enpassFillTarget, input);
});

test("UI creation waits for documentElement and retries on a later eligible focus", () => {
  const env = setup({ hasRoot: false });
  focus(env, new Input("email"));
  assert.equal(env.host, undefined);
  env.doc.documentElement = new Element("html");
  const input = new Input("email");
  focus(env, input);
  assert.equal(env.doc.documentElement.child.style.display, "block");
});

test("focus on the shadow-host button keeps the field marked for keyboard activation", () => {
  const env = setup();
  const input = new Input("email");
  focus(env, input);
  env.doc.activeElement = env.host;
  for (const fn of env.listeners.focusin ?? []) fn({ target: env.host, composedPath: () => [env.host] });
  assert.equal(env.host.style.display, "block");
  activate(env, true);
  assert.equal(env.context.__enpassFillTarget, input);
});

test("the button follows its field on scroll and resize", () => {
  const env = setup();
  const input = new Input("email");
  focus(env, input);
  assert.equal(env.host.style.left, "188px");
  input.rect = { left: 100, right: 400, top: 100, bottom: 132, width: 300, height: 32 };
  for (const fn of env.windowListeners.scroll ?? []) fn();
  assert.equal(env.host.style.left, "368px");
  input.rect = { ...input.rect, top: 200, bottom: 232 };
  for (const fn of env.windowListeners.resize ?? []) fn();
  assert.equal(env.host.style.top, "204px");
});

test("the button uses a light contrast surface over a dark input", () => {
  const env = setup();
  focus(env, new Input("email", { backgroundColor: "rgb(20, 24, 28)" }));
  const button = env.button;
  assert.equal(button.style.background, "#f8fafc");
  assert.equal(button.style.color, "#17212b");
});

test("a field focused during a fade-in gets the button when it becomes visible", () => {
  for (const name of ["animationend", "transitionend", "pointerdown"]) {
    const env = setup();
    const input = new Input("password", { opacity: "0" });
    focus(env, input);
    assert.equal(env.host?.style.display ?? "none", "none");
    input.opacity = "1";
    for (const fn of env.listeners[name] ?? []) fn({ target: input });
    assert.equal(env.host?.style.display, "block", name);
    assert.equal(env.button.getAttribute("aria-label"), "Open Enpass logins");
    activate(env);
    assert.equal(env.context.__enpassFillTarget, input);
  }
});

test("an animation does not show a button without a focused login field", () => {
  const env = setup();
  focus(env, new Input("search"));
  for (const fn of env.listeners.animationend ?? []) fn({});
  assert.equal(env.host?.style.display ?? "none", "none");
});

test("scroll does not restore the button after the field loses focus", async () => {
  const env = setup();
  const input = new Input("email");
  focus(env, input);
  env.doc.activeElement = null;
  for (const fn of env.listeners.focusout ?? []) fn({ target: input, composedPath: () => [input] });
  await Promise.resolve();
  assert.equal(env.host.style.display, "none");
  for (const fn of env.windowListeners.scroll ?? []) fn();
  assert.equal(env.host.style.display, "none");
});

test("a trusted identity click selects the same form's sole current password", () => {
  const env = setup();
  const form = {};
  const email = new Input("text", { form, name: "email" });
  const password = new Input("password", { form, autocomplete: "current-password" });
  form.elements = [email, password];
  for (const input of form.elements) input.getRootNode = () => ({ elementFromPoint: () => input });
  focus(env, email);
  activate(env);
  assert.equal(env.messages[0].username_only, false);
  assert.equal(env.context.__enpassFillTarget, password);
  assert.equal(env.context.__enpassPair.identity, email);
  password.autocomplete = "new-password";
  activate(env);
  assert.equal(env.messages[1].username_only, true);
  assert.equal(env.context.__enpassFillTarget, email);
  assert.equal(env.context.__enpassPair, null);
});

test("password activation requests full login selection", () => {
  const env = setup();
  const input = new Input("password");
  focus(env, input);
  activate(env);
  assert.equal(env.messages[0].username_only, false);
  assert.equal(env.context.__enpassFillTarget, input);
  assert.equal(env.context.__enpassFillTargetType, "password");
});

test("desktop code picker binds a trusted click to the code field, not the login pair", () => {
  for (const type of ["text", "tel", "number", "password"]) {
    const env = setup();
    env.context.__enpassDesktop = true;
    env.context.__enpassAddressTarget = () => null;
    env.doc.visibilityState = "visible";
    const code = new Input(type, { autocomplete: "section-login ONE-TIME-CODE" });
    focus(env, code);
    assert.equal(env.button.getAttribute("aria-label"), "Fill one-time code from Enpass");
    activate(env, false);
    assert.equal(env.messages.length, 0);
    activate(env);
    assert.equal(env.messages[0].one_time_code, true);
    assert.equal(env.messages[0].username_only, false);
    assert.equal(env.messages[0].webauthn, false);
    assert.equal(env.context.__enpassFillTarget, code);
  }
});

test("only delegated fills accept the exact GitHub Confirm access authenticator", () => {
  const field = new Input("text", { name: "sudo_app_otp", id: "app_totp" });
  field.setAttribute("type", "text");
  field.setAttribute("autocomplete", "off");
  field.setAttribute("inputmode", "numeric");
  const { context } = setup({ origin: "https://github.com" });
  const eligible = context.__enpassIsCodeField;
  assert.equal(eligible(field), false);
  assert.equal(eligible(field, true), true);
  for (const origin of ["https://gist.github.com", "https://github.com:8443", "https://example.test"]) {
    assert.equal(setup({ origin }).context.__enpassIsCodeField(field, true), false);
  }
  field.name = "sudo_email_otp";
  assert.equal(eligible(field, true), false);
  field.name = "sudo_app_otp";
  field.id = "email_otp";
  assert.equal(eligible(field, true), false);
  field.id = "app_totp";
  for (const name of ["type", "autocomplete", "inputmode"]) {
    const value = field.getAttribute(name);
    field.removeAttribute(name);
    assert.equal(eligible(field, true), false);
    field.setAttribute(name, value);
  }
  field.labels = [{ textContent: "Recovery code" }];
  assert.equal(eligible(field, true), false);
});

test("backup and recovery code controls are not authenticator fields", () => {
  const env = setup();
  env.context.__enpassDesktop = true;
  const labelled = new Input("tel", { autocomplete: "one-time-code" });
  labelled.setAttribute("aria-labelledby", "kind field");
  const names = { kind: "Recovery", field: "code" };
  labelled.getRootNode = () => ({ getElementById: (id) => ({ textContent: names[id] }) });
  assert.equal(env.context.__enpassIsCodeField(labelled), false);
  names.kind = "Authenticator";
  assert.equal(env.context.__enpassIsCodeField(labelled), true);
  labelled.setAttribute("aria-labelledby", "hint");
  labelled.getRootNode = () => ({ getElementById: () => ({ alt: "Recovery code", textContent: "" }) });
  assert.equal(env.context.__enpassIsCodeField(labelled), false);
  for (const hint of [{ name: "backup_code" }, { id: "recoveryCode" }, { labels: [{ textContent: "Backup code" }] }]) {
    const input = new Input("text", { autocomplete: "one-time-code", ...hint });
    assert.equal(env.context.__enpassIsCodeField(input), false);
    assert.equal(env.context.__enpassIsLoginField(input), false);
  }
});

test("ordinary search, non-desktop OTP, disabled, and hidden fields do not show a button", () => {
  for (const input of [
    new Input("search"),
    new Input("text", { name: "search" }),
    new Input("text", { autocomplete: "one-time-code" }),
    new Input("password", { autocomplete: "one-time-code" }),
    new Input("email", { disabled: true }),
    new Input("text", { name: "username", rect: { width: 0, height: 0, left: 0, right: 0, top: 0, bottom: 0 } }),
  ]) {
    const env = setup();
    focus(env, input);
    assert.equal(env.host?.style.display ?? "none", "none");
  }
});

test("a same-origin frame opens the picker at its place in the top document", () => {
  const parentView = {
    __enpassDocument: "top-doc", getComputedStyle: () => ({ paddingLeft: "10px", paddingTop: "20px" }),
  };
  const env = setup({ parentView });
  const [leave] = env.windowListeners.pagehide;
  leave();
  assert.equal(env.messages.length, 0);

  const input = new Input("password", { autocomplete: "current-password webauthn" });
  focus(env, input);
  activate(env);
  assert.deepEqual(JSON.parse(JSON.stringify(env.messages)), [{
    type: "open_logins", document_id: "top-doc", document_origin: "https://example.test",
    username_only: false, webauthn: false,
    field_bounds: { left: 132, top: 263, right: 332, bottom: 295 },
  }]);
  assert.equal(parentView.__enpassInlineFill, env.context.__enpassFill);

  leave();
  assert.equal(parentView.__enpassInlineFill, null);
  assert.deepEqual(JSON.parse(JSON.stringify(env.messages[1])),
    { type: "cancel_inline_login", document_id: "top-doc" });
});

test("only HTTPS and exact HTTP localhost origins without a foreign ancestor install the affordance", () => {
  for (const [origin, foreignFrame, expected] of [
    ["http://example.test", false, false],
    ["http://localhost:8080", false, true],
    ["http://localhost.evil.test", false, false],
    ["null", false, false],
    ["https://example.test", true, false],
  ]) {
    const env = setup({ origin, foreignFrame });
    focus(env, new Input("email"));
    assert.equal(Boolean(env.host), expected, `${origin}, foreign=${foreignFrame}`);
  }
});
