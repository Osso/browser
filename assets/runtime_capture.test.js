const assert = require("node:assert/strict");
const fs = require("node:fs");
const test = require("node:test");
const vm = require("node:vm");

const source = fs.readFileSync(`${__dirname}/runtime_capture.js`, "utf8");

class FakeEventTarget {
  constructor() {
    this.listeners = new Map();
  }
  addEventListener(type, listener) {
    const listeners = this.listeners.get(type) ?? [];
    listeners.push(listener);
    this.listeners.set(type, listeners);
  }
  dispatch(type, event) {
    for (const listener of this.listeners.get(type) ?? []) listener(event);
  }
}

function makePage(options = {}) {
  const calls = [];
  const record = (type) => (...args) => {
    calls.push({ type, args });
  };
  const consoleMock = {
    log: record("log"),
    debug: record("debug"),
    info: record("info"),
    warn: record("warn"),
    error: record("error"),
    trace: record("trace"),
    assert: record("assert"),
  };
  const target = new FakeEventTarget();
  const sandbox = {
    console: consoleMock,
    addEventListener: target.addEventListener.bind(target),
  };
  if (!options.subframe) {
    sandbox.self = sandbox;
    sandbox.top = sandbox;
  } else {
    sandbox.self = sandbox;
    sandbox.top = {};
  }
  vm.createContext(sandbox);
  vm.runInContext(source, sandbox, { filename: "runtime_capture.js" });
  return { sandbox, console: consoleMock, calls, target };
}

function runInPage(page, code) {
  return vm.runInContext(code, page.sandbox, { filename: "page.js" });
}

// Entries are created inside the vm realm; round-trip through JSON so
// deepStrictEqual compares against host-realm literals by value.
const runtime = (page, kind) =>
  JSON.parse(JSON.stringify(page.sandbox.__browserRuntime(kind)));

test("exposes an empty array read before anything is captured", () => {
  const page = makePage();
  assert.equal(typeof page.sandbox.__browserRuntime, "function");
  assert.deepEqual(runtime(page, "console"), []);
  assert.deepEqual(runtime(page, "exceptions"), []);
  assert.deepEqual(runtime(page, "other"), []);
  assert.deepEqual(runtime(page), []);
});

test("captures each console method with its type and text", () => {
  const page = makePage();
  for (const method of ["log", "debug", "info", "warn", "error", "trace"]) {
    page.console[method](`hello ${method}`);
  }
  assert.deepEqual(
    runtime(page, "console").map((entry) => [entry.type, entry.text]),
    [
      ["log", "hello log"],
      ["debug", "hello debug"],
      ["info", "hello info"],
      ["warn", "hello warn"],
      ["error", "hello error"],
      ["trace", "hello trace"],
    ],
  );
});

test("preserves the original console behaviour and arguments", () => {
  const page = makePage();
  page.console.log("value", 42, { nested: true });
  page.console.warn("plain");
  assert.equal(page.calls.length, 2);
  assert.equal(page.calls[0].type, "log");
  assert.equal(page.calls[0].args[0], "value");
  assert.equal(page.calls[0].args[1], 42);
  assert.deepEqual(page.calls[0].args[2], { nested: true });
  assert.deepEqual(page.calls[1].args, ["plain"]);
  assert.deepEqual(
    runtime(page, "console").map((entry) => entry.text),
    ["value 42 [Object]", "plain"],
  );
});

test("console.assert records failures only and still forwards", () => {
  const page = makePage();
  page.console.assert(true, "ok");
  page.console.assert(false, "bad %s", "thing");
  page.console.assert(0, "zero");
  assert.equal(page.calls.length, 3);
  assert.deepEqual(
    runtime(page, "console").map((entry) => [entry.type, entry.text]),
    [
      ["assert", "bad thing"],
      ["assert", "zero"],
    ],
  );
});

test("printf placeholders are formatted and leftover arguments appended", () => {
  const page = makePage();
  page.console.log("%s=%d %f %%", "count", "42", "1.5", "extra", false);
  page.console.log("%o %O", { a: 1 }, [1, 2]);
  page.console.log("%s", { noGetter: true });
  assert.equal(
    runtime(page, "console")[0].text,
    "count=42 1.5 % extra false",
  );
  assert.equal(runtime(page, "console")[1].text, "[Object] [Array 2]");
  assert.equal(runtime(page, "console")[2].text, "[Object]");
});

test("objects, arrays, functions and symbols are not inspected", () => {
  const page = makePage();
  let reads = 0;
  const hostile = {};
  Object.defineProperty(hostile, "secret", {
    get() {
      reads += 1;
      throw new Error("do not read");
    },
  });
  const evilArray = [];
  page.console.log(hostile, evilArray, () => {}, Symbol("s"), null, undefined);
  assert.equal(reads, 0);
  assert.equal(
    runtime(page, "console")[0].text,
    "[Object] [Array 0] [Function] [Symbol] null undefined",
  );
});

test("keeps only the 128 most recent entries per kind", () => {
  const page = makePage();
  for (let i = 0; i < 130; i += 1) page.console.log(`m${i}`);
  for (let i = 0; i < 130; i += 1) {
    page.target.dispatch("error", { message: `e${i}`, filename: "https://example.test/a.js", lineno: 1, colno: 1 });
  }
  assert.equal(runtime(page, "console").length, 128);
  assert.equal(runtime(page, "console")[0].text, "m2");
  assert.equal(runtime(page, "console").at(-1).text, "m129");
  assert.equal(runtime(page, "exceptions").length, 128);
  assert.equal(runtime(page, "exceptions")[0].message, "e2");
});

test("truncates text and messages to 1024 characters", () => {
  const page = makePage();
  page.console.log("x".repeat(2000));
  page.console.error("y".repeat(2000));
  page.target.dispatch("error", { message: "z".repeat(2000), filename: "", lineno: 0, colno: 0 });
  const entries = runtime(page, "console");
  assert.equal(entries[0].text.length, 1024);
  assert.equal(entries[1].text.length, 1024);
  assert.equal(runtime(page, "exceptions")[0].message.length, 1024);
});

test("captures window error events with a sanitized location", () => {
  const page = makePage();
  page.target.dispatch("error", {
    message: "boom",
    filename: "https://user:pass@example.test:8080/app.js?token=secret#frag",
    lineno: 12,
    colno: 34,
  });
  page.target.dispatch("error", { message: "no location", filename: "", lineno: 0, colno: 0 });
  assert.deepEqual(runtime(page, "exceptions"), [
    {
      message: "boom",
      url: "https://example.test:8080/app.js",
      lineNumber: 12,
      columnNumber: 34,
    },
    { message: "no location" },
  ]);
});

test("error events without a message fall back without reading getters", () => {
  const page = makePage();
  let reads = 0;
  const event = {};
  Object.defineProperty(event, "message", {
    get() {
      reads += 1;
      throw new Error("do not read");
    },
  });
  Object.defineProperty(event, "error", { value: "string failure" });
  page.target.dispatch("error", event);
  assert.equal(reads, 1);
  assert.deepEqual(runtime(page, "exceptions"), [{ message: "string failure" }]);
});

test("captures unhandled rejections from strings, errors and other reasons", () => {
  const page = makePage();
  const located = new Error("kaboom");
  located.stack = [
    "Error: kaboom",
    "    at top (https://user:pass@example.test/lib.js?v=1#x:7:9)",
  ].join("\n");
  page.target.dispatch("unhandledrejection", { reason: "nope" });
  page.target.dispatch("unhandledrejection", { reason: located });
  page.target.dispatch("unhandledrejection", { reason: { code: 1 } });
  assert.deepEqual(runtime(page, "exceptions"), [
    { message: "nope" },
    {
      message: "Error: kaboom",
      url: "https://example.test/lib.js",
      lineNumber: 7,
      columnNumber: 9,
    },
    { message: "Uncaught (in promise)" },
  ]);
});

test("console entries carry the calling page location without query strings", () => {
  const page = makePage();
  runInPage(
    page,
    "console.log('located'); console.warn('second');",
  );
  const [first, second] = runtime(page, "console");
  assert.equal(first.text, "located");
  assert.equal(first.url, "page.js");
  assert.equal(typeof first.lineNumber, "number");
  assert.equal(typeof first.columnNumber, "number");
  assert.equal(second.text, "second");
  assert.equal(second.url, "page.js");
});

test("a throwing user toString is not called while formatting", () => {
  const page = makePage();
  const hostile = {
    toString() {
      throw new Error("do not call");
    },
  };
  page.console.log(hostile);
  assert.equal(runtime(page, "console")[0].text, "[Object]");
});

test("the read function returns detached copies", () => {
  const page = makePage();
  page.console.log("original");
  const first = runtime(page, "console");
  first[0].text = "mutated";
  first.push({ type: "log", text: "injected" });
  const second = runtime(page, "console");
  assert.equal(second.length, 1);
  assert.equal(second[0].text, "original");
  assert.notEqual(first, second);
});

test("is inert in a subframe", () => {
  const page = makePage({ subframe: true });
  assert.equal(page.sandbox.__browserRuntime, undefined);
  page.console.log("frame");
  assert.equal(page.calls.length, 1);
});

test("long locations are truncated to 1024 characters", () => {
  const page = makePage();
  const longUrl = `https://example.test/${"a".repeat(2000)}.js`;
  page.target.dispatch("error", {
    message: "long",
    filename: longUrl,
    lineno: 3,
    colno: 4,
  });
  const [entry] = runtime(page, "exceptions");
  assert.equal(entry.url.length, 1024);
  assert.ok(!entry.url.includes("?"));
});
