const assert = require("node:assert/strict");
const fs = require("node:fs");
const test = require("node:test");
const vm = require("node:vm");

const source = fs.readFileSync(`${__dirname}/shared_controls.js`, "utf8");

// Minimal fake DOM: enough for shared_controls.js, no browser needed.
class TextNode {
  constructor(data) {
    this.nodeType = 3;
    this.data = data;
    this.parentNode = null;
  }
}
class FakeEl {
  constructor(tag, doc, opts = {}) {
    this.nodeType = 1;
    this.localName = tag;
    this.ownerDocument = doc;
    this.id = opts.id ?? "";
    this.attrs = new Map(Object.entries(opts.attrs ?? {}));
    this.childrenArr = opts.children ?? [];
    this.childNodes = opts.childNodes ?? this.childrenArr;
    this.parentElement = opts.parentElement ?? null;
    this.isConnected = opts.isConnected ?? true;
    this.isContentEditable = opts.isContentEditable ?? false;
    this.type = opts.type;
    this.value = opts.value ?? "";
    this.disabled = opts.disabled ?? false;
    this.readOnly = opts.readOnly ?? false;
    this.checked = opts.checked ?? false;
    this.indeterminate = opts.indeterminate ?? false;
    this.multiple = opts.multiple ?? false;
    this.size = opts.size ?? 1;
    this.shadowRoot = opts.shadowRoot ?? null;
    this.contentDocument = opts.contentDocument ?? null;
    this.selectedOptions = opts.selectedOptions ?? [];
    this.rect = opts.rect ?? { width: 40, height: 20 };
    this.styleOverride = opts.style ?? null;
    for (const child of this.childrenArr) {
      child.parentElement = this;
      child.parentNode = this;
    }
    for (const child of this.childNodes)
      if (!child.parentNode) child.parentNode = this;
  }
  get children() {
    return this.childrenArr;
  }
  getAttribute(name) {
    return this.attrs.has(name) ? this.attrs.get(name) : null;
  }
  hasAttribute(name) {
    return this.attrs.has(name);
  }
  setAttribute(name, value) {
    this.attrs.set(name, String(value));
    if (name === "id") this.id = String(value);
  }
  getBoundingClientRect() {
    return { ...this.rect };
  }
  getRootNode() {
    let node = this;
    while (node) {
      if (node.host) return node;
      if (node.nodeType === 9) return node;
      node = node.host ?? node.parentElement ?? node.parentNode;
      if (node && node.nodeType === 9) return node;
    }
    return this.ownerDocument;
  }
  closest(selector) {
    let node = this;
    while (node) {
      if (node.localName && matches(node, selector)) return node;
      node = node.parentElement ?? node.parentNode;
      if (node && node.localName === undefined) break;
    }
    return null;
  }
  matches(selector) {
    return matches(this, selector);
  }
}
function matches(el, selector) {
  if (!el.localName) return false;
  return selector
    .split(",")
    .map((s) => s.trim())
    .some((part) => {
      if (part === "label") return el.localName === "label";
      if (part === "tr") return el.localName === "tr";
      if (part === "li") return el.localName === "li";
      if (/^[a-z][a-z0-9-]*$/.test(part)) return el.localName === part;
      if (part === "[href]") return el.hasAttribute("href");
      if (part === "input[type=checkbox]")
        return el.localName === "input" && el.type === "checkbox";
      if (part === "button") return el.localName === "button";
      return false;
    });
}
class FakeDoc {
  constructor() {
    this.nodeType = 9;
    this.childrenArr = [];
    this.defaultView = null;
    this.host = null;
    this.frameElement = null;
  }
  get children() {
    return this.childrenArr;
  }
  get childNodes() {
    return this.childrenArr;
  }
  getElementById(id) {
    let found = null;
    const walk = (nodes) => {
      for (const node of nodes) {
        if (found) return;
        if (node.id === id) {
          found = node;
          return;
        }
        walk(node.children ?? []);
      }
    };
    walk(this.childrenArr);
    return found;
  }
  querySelectorAll(selector) {
    if (selector === "!!invalid") throw new SyntaxError("invalid");
    const found = [];
    const walk = (nodes) => {
      for (const node of nodes) {
        if (matches(node, selector)) found.push(node);
        walk(node.children ?? []);
      }
    };
    walk(this.childrenArr);
    return found;
  }
  querySelector(selector) {
    return this.querySelectorAll(selector)[0] ?? null;
  }
}
class FakeShadow {
  constructor(host) {
    this.nodeType = 11;
    this.host = host;
    this.childrenArr = [];
  }
  get children() {
    return this.childrenArr;
  }
  get childNodes() {
    return this.childrenArr;
  }
  add(el) {
    this.childrenArr.push(el);
    el.parentElement = this.host;
    return el;
  }
  getElementById(id) {
    return this.childrenArr.find((el) => el.id === id) ?? null;
  }
  querySelectorAll(selector) {
    return this.childrenArr.filter((el) => matches(el, selector));
  }
  querySelector(selector) {
    return this.querySelectorAll(selector)[0] ?? null;
  }
}

function makeWorld() {
  const doc = new FakeDoc();
  const view = {
    getComputedStyle(el) {
      return (
        el.styleOverride ?? {
          display: "block",
          visibility: "visible",
          opacity: "1",
        }
      );
    },
  };
  doc.defaultView = view;
  const sandbox = {
    console,
    crypto: require("node:crypto").webcrypto,
    CSS: { escape: (t) => String(t).replace(/[^a-zA-Z0-9_-]/g, "\\$&") },
    document: doc,
  };
  sandbox.self = sandbox;
  sandbox.top = sandbox;
  sandbox.globalThis = sandbox;
  vm.createContext(sandbox);
  vm.runInContext(source, sandbox, { filename: "shared_controls.js" });
  return { doc, sandbox, controls: sandbox.__browserControls, view };
}
const text = (s) => new TextNode(s);
const el = (doc, tag, opts = {}, childTexts = []) => {
  const node = new FakeEl(tag, doc, opts);
  node.childNodes = childTexts.map((t) =>
    typeof t === "string" ? text(t) : t,
  );
  for (const child of node.childNodes) child.parentNode = node;
  node.childrenArr = node.childNodes.filter((c) => c.nodeType === 1);
  return node;
};
const plain = (v) => JSON.parse(JSON.stringify(v));
const snap = (controls, scope = null, diff = false) => {
  const raw = controls.snapshot(scope, diff);
  assert.equal(
    typeof raw,
    "string",
    `expected JSON string, got ${JSON.stringify(raw)}`,
  );
  return JSON.parse(raw);
};

test("fixture shape: redacted values, select caption, li context, stable ref, stale, role lookup", () => {
  const { doc, controls } = makeWorld();
  const nameInput = el(doc, "input", {
    id: "name",
    type: "text",
    value: "secret",
  });
  const nameLabel = el(doc, "label", {}, ["Name", nameInput]);
  nameInput.parentElement = nameLabel;
  const italy = el(doc, "option", {}, ["Italy"]);
  const select = el(doc, "select", { selectedOptions: [italy] }, [italy]);
  const countryLabel = el(doc, "label", {}, ["Country", select]);
  select.parentElement = countryLabel;
  const editButton = el(doc, "button", { id: "edit" }, ["Edit"]);
  const area = el(doc, "textarea", { value: "secret" });
  const areaText = text("secret");
  areaText.parentNode = area;
  area.childNodes = [areaText];
  const li = el(doc, "li", {}, ["Item B", editButton, area]);
  editButton.parentElement = li;
  area.parentElement = li;
  const section = el(doc, "section", {}, [nameLabel, countryLabel, li]);
  doc.childrenArr = [section];

  assert.equal(controls.snapshot("section", true).error, "invalid argument");
  const rows = snap(controls, "section", false);
  assert.equal(controls.snapshot(null, true).error, "invalid argument");
  const next = makeWorld();
  next.doc.childrenArr = [el(next.doc, "button", {}, ["Other"])];
  snap(next.controls);
  assert.equal(next.controls.resolve(rows[0].ref).error, "stale reference");
  const raw = controls.snapshot("section", false);
  assert.ok(!raw.includes("secret"), raw);
  assert.equal(rows[0].label, "Name");
  assert.equal(rows[1].selected, "Italy");
  assert.ok(rows[2].context.includes("Item B"), JSON.stringify(rows[2]));
  const reference = rows[2].ref;
  assert.ok(reference.startsWith("@"));
  assert.deepEqual(snap(controls, "section", true), []);
  assert.equal(controls.resolve("role=button[name=Edit]").found.length, 1);

  const savedText = text("Saved");
  savedText.parentNode = editButton;
  editButton.childNodes = [savedText];
  const changed = snap(controls, "section", true);
  // Parent WPE fixture checks changed[0]; the textarea context also changes.
  assert.equal(changed[0].ref, reference);
  assert.equal(changed[0].label, "Saved");
  assert.equal(changed[0].change, "~");

  editButton.isConnected = false;
  const replacement = el(doc, "button", { id: "edit" }, ["Saved"]);
  li.childrenArr = [replacement, area];
  li.childNodes = [text("Item B"), replacement, area];
  replacement.parentElement = li;
  assert.deepEqual(plain(controls.resolve(reference)), {
    error: "stale reference",
  });
  const afterReplace = snap(controls, "section", true);
  assert.ok(
    afterReplace.some((r) => r.change === "-" && r.ref === reference),
    JSON.stringify(afterReplace),
  );
  assert.ok(afterReplace.some((r) => r.change === "+" && r.label === "Saved"));
});

test("shadow root and same-origin iframe controls carry boundary context and resolve by role", () => {
  const { doc, controls } = makeWorld();
  const host = el(doc, "div", { id: "panel" });
  const shadow = new FakeShadow(host);
  host.shadowRoot = shadow;
  const shadowApply = el(doc, "button", {}, ["Apply"]);
  shadowApply.ownerDocument = doc;
  shadow.add(shadowApply);
  shadowApply.getRootNode = () => shadow;

  const frameDoc = new FakeDoc();
  frameDoc.defaultView = doc.defaultView;
  const frame = el(doc, "iframe", { attrs: { title: "Settings" } });
  frame.contentDocument = frameDoc;
  frameDoc.frameElement = frame;
  frameDoc.defaultView = {
    frameElement: frame,
    getComputedStyle: doc.defaultView.getComputedStyle,
  };
  const frameApply = el(doc, "button", {}, ["Apply"]);
  frameApply.ownerDocument = frameDoc;
  frameDoc.childrenArr = [frameApply];

  doc.childrenArr = [host, frame];
  const rows = snap(controls, null, false);
  const applies = rows.filter((r) => r.label === "Apply");
  assert.equal(applies.length, 2, JSON.stringify(rows));
  assert.ok(
    applies.some((r) => r.context.includes("#panel")),
    JSON.stringify(applies),
  );
  assert.ok(
    applies.some((r) => r.context.includes("Settings")),
    JSON.stringify(applies),
  );
  assert.equal(controls.resolve("role=button[name=Apply]").found.length, 2);
  const frameRef = applies.find((r) => r.context.includes("Settings")).ref;
  assert.equal(controls.resolve(frameRef).found[0], frameApply);
  frame.styleOverride = {
    display: "block",
    visibility: "visible",
    opacity: "0",
  };
  assert.equal(controls.resolve("role=button[name=Apply]").found.length, 2);
  assert.equal(snap(controls).filter((row) => row.label === "Apply").length, 1);
  frameApply.isConnected = false;
  assert.deepEqual(plain(controls.resolve(frameRef)), {
    error: "stale reference",
  });
});

test("invalid arguments and selectors use the documented error strings", () => {
  const { controls } = makeWorld();
  assert.deepEqual(plain(controls.resolve("")), { error: "invalid argument" });
  assert.deepEqual(plain(controls.resolve(42)), { error: "invalid argument" });
  assert.deepEqual(plain(controls.resolve("!!invalid")), {
    error: "invalid selector",
  });
  assert.deepEqual(plain(controls.resolve("@nope")), {
    error: "invalid selector",
  });
  assert.deepEqual(plain(controls.resolve("@d1.999")), {
    error: "stale reference",
  });
  assert.deepEqual(plain(controls.snapshot(42, false)), {
    error: "invalid argument",
  });
  assert.deepEqual(plain(controls.snapshot("!!invalid", false)), {
    error: "invalid argument",
  });
  assert.deepEqual(plain(controls.snapshot("#missing", false)), {
    error: "target not found",
  });
});

test("a search keeps the start of the next diff, and a mixed checkbox shows it", () => {
  const { doc, controls } = makeWorld();
  const box = el(doc, "input", { type: "checkbox", indeterminate: true });
  doc.childrenArr = [box];
  assert.equal(snap(controls)[0].checked, "mixed");
  box.indeterminate = false;
  assert.equal(JSON.parse(controls.snapshot(null, false, false))[0].checked, false);
  const changes = snap(controls, null, true);
  assert.deepEqual([changes.length, changes[0]?.change], [1, "~"]);
});
