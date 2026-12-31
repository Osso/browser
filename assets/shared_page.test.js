const assert = require("node:assert/strict");
const fs = require("node:fs");
const test = require("node:test");
const vm = require("node:vm");

const source = fs.readFileSync(`${__dirname}/shared_page.js`, "utf8");
const ALLOWED = "https://example.test";

class FakeElement {
  constructor(options = {}) {
    this.localName = options.localName ?? "div";
    this.id = options.id ?? "";
    this.isConnected = options.isConnected ?? true;
    this.isContentEditable = options.isContentEditable ?? false;
    this.readOnly = options.readOnly ?? false;
    this.disabled = options.disabled ?? false;
    this.type = options.type;
    this.value = options.value ?? "";
    this.checked = options.checked ?? false;
    this.options = options.options ?? [];
    this.selectedIndex = options.selectedIndex ?? -1;
    this.index = options.index ?? 0;
    this.textContent = options.textContent ?? "";
    this.innerText = options.innerText ?? this.textContent;
    this.rectValue = options.rect ?? { x: 10, y: 20, width: 40, height: 20 };
    this.rects = options.rects ?? null;
    this.rectCalls = 0;
    this.display = options.display ?? "block";
    this.visibility = options.visibility ?? "visible";
    this.opacity = options.opacity ?? "1";
    this.attrs = new Map(Object.entries(options.attrs ?? {}));
    this.children = options.children ?? [];
    this.parentElement = options.parentElement ?? null;
    this.scrollCalls = [];
    this.focusCalls = 0;
    this.clickCalls = 0;
    this.events = [];
    this.idle = options.idle ?? false;
    this.closestInteractive = options.closestInteractive ?? null;
  }

  getRootNode() {
    return this.ownerDocument;
  }

  getBoundingClientRect() {
    const index = Math.min(
      this.rectCalls,
      this.rects ? this.rects.length - 1 : 0,
    );
    this.rectCalls += 1;
    if (this.rects) return { ...this.rects[index] };
    if (typeof this.rectValue === "function") return { ...this.rectValue() };
    return { ...this.rectValue };
  }

  getAttribute(name) {
    return this.attrs.has(name) ? this.attrs.get(name) : null;
  }

  hasAttribute(name) {
    return this.attrs.has(name);
  }

  matches(selector) {
    if (selector === ":disabled") return this.disabled;
    if (selector === "a[href]")
      return this.localName === "a" && this.attrs.has("href");
    if (selector === "input[type=checkbox],input[type=radio]")
      return (
        this.localName === "input" &&
        (this.type === "checkbox" || this.type === "radio")
      );
    return false;
  }

  contains(node) {
    return node === this || this.children.includes(node);
  }

  closest() {
    return this.closestInteractive;
  }

  scrollIntoView(options) {
    this.scrollCalls.push(options);
  }

  focus() {
    this.focusCalls += 1;
  }

  click() {
    this.clickCalls += 1;
    if (this.localName !== "input") return;
    if (this.type === "checkbox") this.checked = !this.checked;
    if (this.type === "radio") this.checked = true;
  }

  dispatchEvent(event) {
    this.events.push({ type: event.type, bubbles: event.bubbles });
    return true;
  }
}

function makePage(options = {}) {
  const bySelector = new Map(Object.entries(options.bySelector ?? {}));
  const stack = options.stack ?? null;
  let now = 0;
  const timers = [];
  const customDelay = options.delay;
  const delay = (ms) => {
    timers.push(ms);
    now += ms;
    if (customDelay) return Promise.resolve(customDelay(ms));
    return new Promise((resolve) => setTimeout(resolve, 0));
  };

  const releaseListeners = [];
  const documentMock = {
    documentElement: { localName: "html" },
    defaultView: {
      addEventListener(type, listener) {
        assert.equal(type, "pointerup");
        releaseListeners.push(listener);
      },
    },
    body: { innerText: options.bodyText ?? "hello world" },
    readyState: options.readyState ?? "complete",
    querySelectorAll(selector) {
      if (selector === "!!invalid") throw new SyntaxError("invalid selector");
      const found = bySelector.get(selector) ?? [];
      for (const element of found) element.ownerDocument = documentMock;
      return [...found];
    },
    elementsFromPoint() {
      // Later mutations may replace the page stack.
      const current = page.stack;
      return current ? [...current] : [];
    },
  };

  const locationMock = { href: options.href ?? "https://example.test/page" };

  function getComputedStyle(element) {
    return {
      display: element.display ?? "block",
      visibility: element.visibility ?? "visible",
      opacity: element.opacity ?? "1",
    };
  }

  const page = {
    document: documentMock,
    releasePointer() {
      for (const listener of releaseListeners.splice(0)) listener();
    },
    bySelector,
    location: locationMock,
    stack,
    timers,
    get elapsed() {
      return now;
    },
    title: options.title ?? "Example title",
    origin: options.origin ?? ALLOWED,
  };

  const sandbox = {
    self: { origin: page.origin },
    allowed: ALLOWED,
    operation: "url",
    target: "",
    value: "",
    document: documentMock,
    location: locationMock,
    __browserControls: {
      resolve(selector) {
        if (!selector) return { error: "invalid argument" };
        try {
          return { found: documentMock.querySelectorAll(selector) };
        } catch {
          return { error: "invalid selector" };
        }
      },
    },
    Element: FakeElement,
    Node: { ELEMENT_NODE: 1 },
    CSS: { escape: (text) => String(text).replace(/[^a-zA-Z0-9_-]/g, "\\$&") },
    getComputedStyle,
    performance: { now: () => now },
    setTimeout: (fn, ms) => delay(ms).then(fn),
    MessageChannel: class {
      constructor() {
        this.port1 = {};
        this.port2 = {
          postMessage: () => setImmediate(() => this.port1.onmessage()),
        };
      }
    },
    Event: class {
      constructor(type, init = {}) {
        this.type = type;
        this.bubbles = init.bubbles;
      }
    },
    console,
  };
  sandbox.self.origin = page.origin;
  if (options.withoutControls) delete sandbox.__browserControls;
  // The source reads document.title directly.
  Object.defineProperty(documentMock, "title", {
    get: () => page.title,
    configurable: true,
  });

  vm.createContext(sandbox);
  page.context = sandbox;

  page.run = async (operation, target = "", value = "") => {
    sandbox.operation = operation;
    sandbox.target = target;
    sandbox.value = value;
    sandbox.allowed = ALLOWED;
    sandbox.self.origin = page.origin;
    const script = `(async function() { ${source} })()`;
    const result = await vm.runInContext(script, sandbox, {
      filename: "shared_page.js",
    });
    // Round-trip through JSON so deepStrictEqual compares cross-realm values by value.
    return result === undefined ? result : JSON.parse(JSON.stringify(result));
  };

  return page;
}

const rect = (overrides = {}) => ({
  x: 10,
  y: 20,
  width: 40,
  height: 20,
  ...overrides,
});

test("url, title, count and text preserve their existing results", async () => {
  const element = new FakeElement({ innerText: "selected text" });
  const page = makePage({ bySelector: { "#greeting": [element] } });
  assert.equal(await page.run("url"), "https://example.test/page");
  assert.equal(await page.run("title"), "Example title");
  assert.equal(await page.run("count", "#greeting"), "1");
  assert.equal(await page.run("count", "#missing"), "0");
  assert.equal(await page.run("text", "#greeting"), "selected text");
  assert.equal(await page.run("text", ""), "hello world");
});

test("title and url succeed without injected controls", async () => {
  const page = makePage({ withoutControls: true });
  assert.equal(await page.run("title"), "Example title");
  assert.equal(await page.run("url"), "https://example.test/page");
});

test("snapshot and count report controls unavailable without controls", async () => {
  const page = makePage({ withoutControls: true });
  assert.deepEqual(await page.run("snapshot", ""), {
    error: "controls unavailable",
  });
  assert.deepEqual(await page.run("count", "#greeting"), {
    error: "controls unavailable",
  });
});

test("eval evaluates target and encodes its result as JSON text", async () => {
  const page = makePage();
  assert.equal(await page.run("eval", "1 + 2"), "3");
  assert.equal(await page.run("eval", '"x"'), '"x"');
});

test("a changed origin returns document changed without throwing", async () => {
  const page = makePage({ origin: "https://other.test" });
  assert.deepEqual(await page.run("url"), { error: "document changed" });
});

test("unknown selector syntax returns invalid selector for reads", async () => {
  const page = makePage();
  assert.deepEqual(await page.run("count", "!!invalid"), {
    error: "invalid selector",
  });
  assert.deepEqual(await page.run("text", "!!invalid"), {
    error: "invalid selector",
  });
});

test("wait_state attached reports at least one connected match", async () => {
  const one = new FakeElement();
  const detached = new FakeElement({ isConnected: false });
  const page = makePage({
    bySelector: {
      "#a": [one],
      "#missing": [],
      "#two": [detached, one],
      "#gone": [detached],
    },
  });
  assert.equal(await page.run("wait_state", "#a", "attached"), "true");
  assert.equal(await page.run("wait_state", "#two", "attached"), "true");
  assert.equal(await page.run("wait_state", "#gone", "attached"), "false");
  assert.equal(await page.run("wait_state", "#missing", "attached"), "false");
  assert.deepEqual(await page.run("wait_state", "!!invalid", "attached"), {
    error: "invalid selector",
  });
  assert.deepEqual(await page.run("wait_state", "", "attached"), {
    error: "invalid argument",
  });
});

test("wait_state visible reports at least one visible match", async () => {
  const visibleEl = new FakeElement();
  const hiddenEl = new FakeElement({ display: "none" });
  const page = makePage({
    bySelector: {
      "#v": [visibleEl],
      "#h": [hiddenEl],
      "#mix": [hiddenEl, visibleEl],
    },
  });
  assert.equal(await page.run("wait_state", "#v", "visible"), "true");
  assert.equal(await page.run("wait_state", "#mix", "visible"), "true");
  assert.equal(await page.run("wait_state", "#h", "visible"), "false");
  assert.equal(await page.run("wait_state", "#missing", "visible"), "false");
});

test("wait_state ready mirrors click actionability", async () => {
  const ready = new FakeElement();
  const disabled = new FakeElement({ disabled: true });
  const hidden = new FakeElement({ visibility: "hidden" });
  const covered = new FakeElement();
  const blocker = new FakeElement();
  // Rect calls: visible() before scroll, the pre-delay rect, then the
  // post-delay rect, so the move appears only at the last call.
  const moving = new FakeElement({
    rects: [rect(), rect(), rect({ x: 99 })],
  });
  const page = makePage({
    bySelector: {
      "#r": [ready],
      "#d": [disabled],
      "#h": [hidden],
      "#covered": [covered],
      "#moving": [moving],
      "#two": [ready, covered],
    },
  });
  page.stack = [ready];
  assert.equal(await page.run("wait_state", "#r", "ready"), "true");
  assert.equal(await page.run("wait_state", "#d", "ready"), "false");
  assert.equal(await page.run("wait_state", "#h", "ready"), "false");
  assert.equal(await page.run("wait_state", "#missing", "ready"), "false");
  assert.equal(await page.run("wait_state", "#two", "ready"), "false");
  page.stack = [blocker, covered];
  assert.equal(await page.run("wait_state", "#covered", "ready"), "false");
  page.stack = [moving];
  assert.equal(await page.run("wait_state", "#moving", "ready"), "false");
  assert.deepEqual(await page.run("wait_state", "!!invalid", "ready"), {
    error: "invalid selector",
  });
});

test("wait_state text checks the body text for the target substring", async () => {
  const page = makePage({ bodyText: "hello brave world" });
  assert.equal(await page.run("wait_state", "brave", "text"), "true");
  assert.equal(await page.run("wait_state", "absent", "text"), "false");
  assert.deepEqual(await page.run("wait_state", "", "text"), {
    error: "invalid argument",
  });
});

test("wait_state url matches against location.href", async () => {
  const page = makePage({ href: "https://example.test/checkout/done" });
  assert.equal(await page.run("wait_state", "/done", "url"), "true");
  assert.equal(await page.run("wait_state", "/cart", "url"), "false");
});

test(
  "wait_state load interactive includes complete and load rejects other targets",
  async () => {
    for (const [readyState, interactive, complete] of [
      ["loading", "false", "false"],
      ["interactive", "true", "false"],
      ["complete", "true", "true"],
    ]) {
      const page = makePage({ readyState });
      assert.equal(
        await page.run("wait_state", "interactive", "load"),
        interactive,
        readyState,
      );
      assert.equal(
        await page.run("wait_state", "complete", "load"),
        complete,
        readyState,
      );
    }
    const page = makePage();
    assert.deepEqual(await page.run("wait_state", "domcontentloaded", "load"), {
      error: "invalid argument",
    });
    assert.deepEqual(await page.run("wait_state", "#a", "bogus"), {
      error: "invalid argument",
    });
  },
  { timeout: 5000 },
);

test("click returns the stable centre rect for a unique visible enabled hit-tested target", async () => {
  const element = new FakeElement({ rect: rect() });
  const page = makePage({ bySelector: { "#go": [element] }, stack: [element] });
  assert.deepEqual(await page.run("click", "#go"), rect());
  assert.equal(element.scrollCalls.length, 1);
  assert.deepEqual(page.timers, [50]);
});

test("click accepts fractional iframe dimensions but not scaling or a cover", async () => {
  const button = new FakeElement({
    rect: rect({
      x: 0,
      y: 0,
      width: 390.370361328125,
      height: 45.081016540527344,
    }),
  });
  const frame = new FakeElement({
    localName: "iframe",
    rect: rect({ width: 390, height: 843.9930419921875 }),
  });
  const page = makePage({ bySelector: { "#menu": [button] }, stack: [frame] });
  Object.assign(frame, {
    ownerDocument: page.document,
    offsetWidth: 390,
    offsetHeight: 844,
    clientLeft: 0,
    clientTop: 0,
    contentDocument: {
      defaultView: { frameElement: frame },
      elementsFromPoint: () => [button],
    },
  });
  button.getRootNode = () => frame.contentDocument;
  assert.deepEqual(await page.run("click", "#menu"), {
    ...button.rectValue,
    x: 10,
    y: 20,
  });
  const blocked = { error: "click timed out: obstructed" };
  frame.rectValue.width = 195;
  assert.deepEqual(await page.run("click", "#menu"), blocked);
  frame.rectValue.width = 390;
  page.stack = [new FakeElement(), frame];
  assert.deepEqual(await page.run("click", "#menu"), blocked);
});

test("click checks the given place in the target only for a short time", async () => {
  const element = new FakeElement({ rect: rect() });
  const page = makePage({ bySelector: { "#go": [element] }, stack: [element] });
  const points = [];
  page.document.elementsFromPoint = (x, y) => {
    points.push([x, y]);
    return page.stack;
  };
  assert.deepEqual(await page.run("click", "#go", "[0.25,0.75]"), rect());
  const { x, y, width, height } = rect();
  assert.deepEqual(points, [[x + width * 0.25, y + height * 0.75]]);
  page.stack = [new FakeElement()];
  const before = page.elapsed;
  assert.deepEqual(await page.run("click", "#go", "[0.25,0.75]"), {
    error: "click timed out: obstructed",
  });
  assert.ok(page.elapsed - before <= 600);
});

test("click lets the browser wait until the page has handled the pointer release", async () => {
  const element = new FakeElement({ rect: rect() });
  const page = makePage({ bySelector: { "#go": [element] }, stack: [element] });
  await page.run("click", "#go");
  const order = [];
  const released = page.context.__browserPointerReleased.then(() =>
    order.push("released"),
  );
  await new Promise(setImmediate);
  assert.deepEqual(order, []);
  page.releasePointer();
  order.push("handlers");
  await released;
  assert.deepEqual(order, ["handlers", "released"]);
});

test("click accepts only a descendant at the top of the hit stack", async () => {
  const child = new FakeElement({ localName: "span" });
  const element = new FakeElement({ rect: rect(), children: [child] });
  const page = makePage({
    bySelector: { "#go": [element] },
    stack: [child, element],
  });
  assert.deepEqual(await page.run("click", "#go"), rect());
  // A descendant buried under another element does not receive the click.
  const blocker = new FakeElement();
  page.stack = [blocker, child, element];
  assert.deepEqual(await page.run("click", "#go"), {
    error: "click timed out: obstructed",
  });
});

test("uncheck accepts a drawing over the checkbox in its label, but not a link", async () => {
  const box = new FakeElement({
    localName: "input",
    type: "checkbox",
    checked: true,
    rect: rect(),
  });
  const link = new FakeElement({ localName: "a" });
  const inLink = new FakeElement({ closestInteractive: link });
  const page = makePage({
    bySelector: { "#remember": [box] },
    stack: [inLink, box],
  });
  assert.deepEqual(await page.run("check", "#remember", "false"), {
    error: "check timed out: obstructed",
  });
  const otherLabel = { control: new FakeElement() };
  page.stack = [new FakeElement({ closestInteractive: otherLabel }), box];
  assert.deepEqual(await page.run("check", "#remember", "false"), {
    error: "check timed out: obstructed",
  });
  page.stack = [new FakeElement({ closestInteractive: { control: box } }), box];
  assert.equal(
    (await page.run("check", "#remember", "false")).error,
    undefined,
  );
});

test("click rejects a target covered at the top of the hit stack", async () => {
  const element = new FakeElement({ rect: rect() });
  const blocker = new FakeElement();
  const page = makePage({
    bySelector: { "#go": [element] },
    stack: [blocker, element],
  });
  assert.deepEqual(await page.run("click", "#go"), {
    error: "click timed out: obstructed",
  });
});

test("click rejects missing, ambiguous, hidden, disabled and obstructed targets", async () => {
  const hidden = new FakeElement({ display: "none" });
  const disabled = new FakeElement({ disabled: true });
  const covered = new FakeElement({ rect: rect() });
  const other = new FakeElement();
  const page = makePage({
    bySelector: {
      "#missing": [],
      "#two": [covered, other],
      "#hidden": [hidden],
      "#disabled": [disabled],
      "#covered": [covered],
    },
    stack: [other],
  });
  assert.deepEqual(await page.run("click", "#missing"), {
    error: "click timed out: target not found",
  });
  assert.deepEqual(await page.run("click", "#two"), {
    error: "ambiguous target",
  });
  assert.deepEqual(await page.run("click", "#hidden"), {
    error: "click timed out: not visible",
  });
  assert.deepEqual(await page.run("click", "#disabled"), {
    error: "click timed out: disabled",
  });
  assert.deepEqual(await page.run("click", "#covered"), {
    error: "click timed out: obstructed",
  });
  assert.deepEqual(await page.run("click", "!!invalid"), {
    error: "invalid selector",
  });
  assert.deepEqual(await page.run("click", ""), { error: "invalid argument" });
});

test("click rejects a target that never stops moving during the stability wait", async () => {
  let x = 10;
  const element = new FakeElement({
    rect: () => ({ ...rect(), x: (x += 10) }),
  });
  const page = makePage({ bySelector: { "#go": [element] }, stack: [element] });
  assert.deepEqual(await page.run("click", "#go"), {
    error: "click timed out: not stable",
  });
  assert.ok(page.elapsed <= 3000);
});

test("click rejects a target replaced during the stability wait as stale", async () => {
  const original = new FakeElement({ rect: rect() });
  const replacement = new FakeElement({ rect: rect() });
  const page = makePage({
    bySelector: { "#go": [original] },
    stack: [original],
    delay: async () => {
      page.bySelector.set("#go", [replacement]);
      page.stack = [replacement];
    },
  });
  assert.deepEqual(await page.run("click", "#go"), {
    error: "stale reference",
  });
  assert.equal(page.elapsed, 50);
});

test("click rejects a target disconnected during the stability wait", async () => {
  const element = new FakeElement({ rect: rect() });
  const page = makePage({
    bySelector: { "#go": [element] },
    stack: [element],
    delay: async () => {
      element.isConnected = false;
    },
  });
  assert.deepEqual(await page.run("click", "#go"), {
    error: "stale reference",
  });
  assert.equal(page.elapsed, 50);
});

const actionKinds = [
  { name: "click", operation: "click", value: "", expected: rect() },
  { name: "hover", operation: "hover", value: "", expected: rect() },
  { name: "check", operation: "check", value: "true", expected: "ok" },
  { name: "uncheck", operation: "check", value: "false", expected: "ok" },
  { name: "select", operation: "select", value: "two", expected: "ok" },
];

const makeActionTarget = (kind) => {
  if (kind.name === "check" || kind.name === "uncheck") {
    return new FakeElement({
      localName: "input",
      type: "checkbox",
      checked: kind.name === "uncheck",
    });
  }
  if (kind.name === "select") {
    const option = new FakeElement({
      localName: "option",
      value: "two",
      index: 0,
    });
    return new FakeElement({
      localName: "select",
      options: [option],
    });
  }
  return new FakeElement({ rect: rect() });
};

test(
  "transient actionability errors retry for click, hover, check, uncheck and select",
  async () => {
    const transientErrors = [
      "target not found",
      "not visible",
      "disabled",
      "not stable",
      "obstructed",
    ];
    for (const kind of actionKinds) {
      for (const error of transientErrors) {
        const element = makeActionTarget(kind);
        const blocker = new FakeElement();
        let moving = false;
        let moveStep = 10;
        if (error === "not stable") {
          moving = true;
          element.rectValue = () => ({
            ...rect(),
            x: moving ? (moveStep += 10) : 10,
          });
        }
        if (error === "not visible") element.display = "none";
        if (error === "disabled") element.disabled = true;
        let delays = 0;
        const page = makePage({
          bySelector: {
            "#target": error === "target not found" ? [] : [element],
          },
          stack: error === "obstructed" ? [blocker, element] : [element],
          delay: async () => {
            delays += 1;
            if (error === "target not found" && delays === 1) {
              page.bySelector.set("#target", [element]);
              page.stack = [element];
            } else if (error === "not visible" && delays === 1) {
              element.display = "block";
            } else if (error === "disabled" && delays === 1) {
              element.disabled = false;
            } else if (error === "not stable" && delays === 2) {
              moving = false;
            } else if (error === "obstructed" && delays === 2) {
              page.stack = [element];
            }
          },
        });
        const label = `${kind.name} ${error}`;
        assert.deepEqual(
          await page.run(kind.operation, "#target", kind.value),
          kind.expected,
          label,
        );
        assert.ok(page.elapsed <= 3000, label);
        if (kind.name === "check" || kind.name === "uncheck") {
          assert.equal(element.clickCalls, 1, label);
          assert.equal(element.checked, kind.name === "check", label);
        }
        if (kind.name === "select") {
          assert.equal(element.selectedIndex, 0, label);
          assert.deepEqual(
            element.events,
            [
              { type: "input", bubbles: true },
              { type: "change", bubbles: true },
            ],
            label,
          );
        }
      }
    }
  },
  { timeout: 10000 },
);

test("select retries missing and disabled options before selecting once", async () => {
  const option = new FakeElement({
    localName: "option",
    value: "two",
    index: 1,
  });
  const select = new FakeElement({ localName: "select", options: [] });
  let delays = 0;
  const page = makePage({
    bySelector: { "#choice": [select] },
    stack: [select],
    delay: async () => {
      delays += 1;
      if (delays === 2) {
        option.disabled = true;
        select.options = [option];
      } else if (delays === 4) {
        option.disabled = false;
      }
    },
  });
  assert.equal(await page.run("select", "#choice", "two"), "ok");
  assert.equal(select.selectedIndex, 1);
  assert.equal(delays, 5);
  assert.deepEqual(select.events, [
    { type: "input", bubbles: true },
    { type: "change", bubbles: true },
  ]);
});

test("invalid, ambiguous and stale results do not retry", async () => {
  const first = new FakeElement({ rect: rect() });
  const second = new FakeElement({ rect: rect() });
  const ambiguous = makePage({
    bySelector: { "#two": [first, second] },
    stack: [first],
  });
  assert.deepEqual(await ambiguous.run("click", "#two"), {
    error: "ambiguous target",
  });
  assert.equal(ambiguous.elapsed, 0);
  assert.deepEqual(ambiguous.timers, []);

  const invalidSelector = makePage();
  assert.deepEqual(await invalidSelector.run("click", "!!invalid"), {
    error: "invalid selector",
  });
  assert.equal(invalidSelector.elapsed, 0);

  const invalidTarget = makePage();
  assert.deepEqual(await invalidTarget.run("click", ""), {
    error: "invalid argument",
  });
  assert.equal(invalidTarget.elapsed, 0);

  const plain = new FakeElement();
  const check = makePage({
    bySelector: { "#plain": [plain] },
    stack: [plain],
  });
  assert.deepEqual(await check.run("check", "#plain", "true"), {
    error: "invalid argument",
  });
  assert.equal(check.elapsed, 50);
  assert.equal(plain.clickCalls, 0);

  const select = makePage({
    bySelector: { "#plain": [plain] },
    stack: [plain],
  });
  assert.deepEqual(await select.run("select", "#plain", "x"), {
    error: "invalid argument",
  });
  assert.equal(select.elapsed, 50);

  const fill = makePage();
  assert.deepEqual(await fill.run("fill", "#missing", "x"), {
    error: "target not found",
  });
  assert.equal(fill.elapsed, 0);
  assert.deepEqual(fill.timers, []);
});

test("check does not repeat a click after the input fails to reach the requested state", async () => {
  const radio = new FakeElement({
    localName: "input",
    type: "radio",
    checked: true,
  });
  const page = makePage({
    bySelector: { "#radio": [radio] },
    stack: [radio],
  });
  assert.deepEqual(await page.run("check", "#radio", "false"), {
    error: "invalid argument",
  });
  assert.equal(radio.clickCalls, 1);
  assert.equal(radio.checked, true);
  assert.equal(page.elapsed, 50);
  assert.deepEqual(page.timers, [50]);

  const already = new FakeElement({
    localName: "input",
    type: "checkbox",
    checked: true,
  });
  const settled = makePage({
    bySelector: { "#box": [already] },
    stack: [already],
  });
  assert.equal(await settled.run("check", "#box", "true"), "ok");
  assert.equal(already.clickCalls, 0);
});

test("retryable failures stop after three seconds", async () => {
  const hidden = new FakeElement({ display: "none" });
  const page = makePage({
    bySelector: { "#hidden": [hidden] },
    stack: [hidden],
  });
  assert.deepEqual(await page.run("click", "#hidden"), {
    error: "click timed out: not visible",
  });
  assert.equal(page.elapsed, 3000);
  assert.ok(page.timers.length > 1);
});

test("retry timeouts name the operation for every action", async () => {
  for (const kind of actionKinds) {
    const element = makeActionTarget(kind);
    element.disabled = true;
    const page = makePage({
      bySelector: { "#target": [element] },
      stack: [element],
    });
    assert.deepEqual(
      await page.run(kind.operation, "#target", kind.value),
      { error: `${kind.operation} timed out: disabled` },
      kind.name,
    );
    assert.equal(page.elapsed, 3000, kind.name);
  }
});

test("wait_state ready stays a single probe without retries", async () => {
  const hidden = new FakeElement({ display: "none" });
  const hiddenPage = makePage({
    bySelector: { "#hidden": [hidden] },
    stack: [hidden],
  });
  assert.equal(await hiddenPage.run("wait_state", "#hidden", "ready"), "false");
  assert.equal(hiddenPage.elapsed, 0);
  assert.deepEqual(hiddenPage.timers, []);
  assert.equal(
    await hiddenPage.run("wait_state", "#missing", "ready"),
    "false",
  );
  assert.equal(hiddenPage.elapsed, 0);

  const covered = new FakeElement({ rect: rect() });
  const blocker = new FakeElement();
  const obstructed = makePage({
    bySelector: { "#covered": [covered] },
    stack: [blocker, covered],
  });
  assert.equal(
    await obstructed.run("wait_state", "#covered", "ready"),
    "false",
  );
  assert.equal(obstructed.elapsed, 50);
  assert.deepEqual(obstructed.timers, [50]);
});

test("fill replaces and type appends, dispatching one bubbling input event", async () => {
  const input = new FakeElement({
    localName: "input",
    type: "text",
    value: "old",
  });
  const page = makePage({ bySelector: { "#name": [input] } });
  assert.equal(await page.run("fill", "#name", "new"), true);
  assert.equal(input.value, "new");
  assert.equal(await page.run("type", "#name", "!"), true);
  assert.equal(input.value, "new!");
  assert.deepEqual(input.events, [
    { type: "input", bubbles: true },
    { type: "input", bubbles: true },
  ]);
  assert.equal(input.focusCalls, 2);
});

test("fill reports a page that puts the old value back, and accepts one that formats it", async () => {
  const input = new FakeElement({
    localName: "input",
    type: "text",
    value: "old",
  });
  const page = makePage({ bySelector: { "#name": [input] } });
  const dispatch = input.dispatchEvent.bind(input);
  const listen = (change) => {
    input.dispatchEvent = (event) => {
      dispatch(event);
      input.value = change(input.value);
    };
  };
  listen(() => "old");
  assert.deepEqual(await page.run("fill", "#name", "new"), {
    error: "the page restored the old value",
  });
  assert.equal(await page.run("fill", "#name", "old"), true);
  listen((value) => value.toUpperCase());
  assert.equal(await page.run("fill", "#name", "new"), true);
  assert.equal(input.value, "NEW");
});

test("fill and type edit contentEditable elements through textContent", async () => {
  const editor = new FakeElement({
    localName: "div",
    isContentEditable: true,
    textContent: "a",
  });
  const page = makePage({ bySelector: { "#editor": [editor] } });
  assert.equal(await page.run("fill", "#editor", "b"), true);
  assert.equal(editor.textContent, "b");
  assert.equal(await page.run("type", "#editor", "c"), true);
  assert.equal(editor.textContent, "bc");
});

test("fill and type reject non-editable, disabled, readonly, hidden and duplicate targets without changing values", async () => {
  const plain = new FakeElement({ localName: "div", value: "keep" });
  const disabled = new FakeElement({
    localName: "input",
    type: "text",
    disabled: true,
    value: "keep",
  });
  const readonly = new FakeElement({
    localName: "input",
    type: "text",
    readOnly: true,
    value: "keep",
  });
  const attrReadonly = new FakeElement({
    localName: "textarea",
    attrs: { readonly: "" },
    value: "keep",
  });
  const hidden = new FakeElement({
    localName: "input",
    type: "text",
    value: "keep",
    display: "none",
  });
  const hiddenType = new FakeElement({
    localName: "input",
    type: "hidden",
    value: "keep",
  });
  const file = new FakeElement({
    localName: "input",
    type: "file",
    value: "keep",
  });
  const checkbox = new FakeElement({
    localName: "input",
    type: "checkbox",
    value: "keep",
  });
  const buttonInput = new FakeElement({
    localName: "input",
    type: "button",
    value: "keep",
  });
  const dupeA = new FakeElement({
    localName: "input",
    type: "text",
    value: "keep",
  });
  const dupeB = new FakeElement({
    localName: "input",
    type: "text",
    value: "keep",
  });
  const page = makePage({
    bySelector: {
      "#plain": [plain],
      "#disabled": [disabled],
      "#readonly": [readonly],
      "#attr": [attrReadonly],
      "#hidden": [hidden],
      "#hidden-type": [hiddenType],
      "#file": [file],
      "#checkbox": [checkbox],
      "#button": [buttonInput],
      "#dupe": [dupeA, dupeB],
      "#missing": [],
    },
  });
  const cases = [
    ["#plain", "not editable"],
    ["#disabled", "disabled"],
    ["#readonly", "not editable"],
    ["#attr", "not editable"],
    ["#hidden", "not visible"],
    ["#hidden-type", "not editable"],
    ["#file", "not editable"],
    ["#checkbox", "not editable"],
    ["#button", "not editable"],
    ["#dupe", "ambiguous target"],
    ["#missing", "target not found"],
  ];
  for (const [selector, error] of cases) {
    assert.deepEqual(
      await page.run("fill", selector, "changed"),
      { error },
      selector,
    );
    assert.deepEqual(
      await page.run("type", selector, "changed"),
      { error },
      selector,
    );
  }
  for (const el of [
    plain,
    disabled,
    readonly,
    attrReadonly,
    hidden,
    hiddenType,
    file,
    checkbox,
    buttonInput,
    dupeA,
    dupeB,
  ]) {
    assert.equal(el.value, "keep");
    assert.deepEqual(el.events, []);
    assert.equal(el.focusCalls, 0);
  }
  assert.deepEqual(await page.run("fill", "!!invalid", "x"), {
    error: "invalid selector",
  });
  assert.deepEqual(await page.run("fill", "", "x"), {
    error: "invalid argument",
  });
});

test("operations reject non-string arguments instead of throwing", async () => {
  const page = makePage();
  assert.deepEqual(await page.run("count", 42), { error: "invalid argument" });
  assert.deepEqual(await page.run("click", null), {
    error: "invalid argument",
  });
  assert.deepEqual(await page.run("eval", 42), { error: "invalid argument" });
  assert.deepEqual(await page.run("unknown", "#a", "x"), {
    error: "invalid argument",
  });
});
