const assert = require("node:assert/strict");
const fs = require("node:fs");
const test = require("node:test");
const vm = require("node:vm");
const source = fs.readFileSync(`${__dirname}/upload.js`, "utf8");

class FileMock {
  constructor(parts, name, options = {}) {
    this.parts = parts;
    this.name = name;
    this.type = options.type ?? "";
  }
  bytes() {
    return Buffer.concat(
      this.parts.map((part) => Buffer.from(Array.from(part))),
    );
  }
}

class DataTransferMock {
  constructor() {
    this._files = [];
    this.items = { files: this._files, add: (file) => this._files.push(file) };
  }
  get files() {
    return this._files;
  }
}

class Input {
  constructor({
    type = "file",
    multiple = false,
    disabled = false,
    form = null,
    rect = { width: 10, height: 10 },
  } = {}) {
    Object.assign(this, {
      type,
      multiple,
      disabled,
      form,
      rect,
    });
    this.isConnected = true;
    this.files = null;
    this.events = [];
    this.ownerDocument = null;
  }
  matches(selector) {
    return selector === ":disabled" && this.disabled;
  }
  getRootNode() {
    return this.ownerDocument;
  }
  getBoundingClientRect() {
    return this.rect;
  }
  dispatchEvent(event) {
    this.events.push([event.type, event.bubbles]);
    return true;
  }
}

function makeDocument(origin, bySelector) {
  return {
    documentElement: {},
    baseURI: `${origin}/`,
    querySelectorAll(selector) {
      if (selector === "!!invalid") throw new SyntaxError("invalid selector");
      return bySelector[selector] ?? [];
    },
  };
}

function page({
  origin = "https://example.test",
  inputs = [],
  bySelector = {},
  subframe = false,
} = {}) {
  const documentMock = makeDocument(origin, bySelector);
  for (const input of inputs) input.ownerDocument = documentMock;
  const selfObject = { origin };
  const context = vm.createContext({
    document: documentMock,
    self: selfObject,
    top: subframe ? {} : selfObject,
    HTMLInputElement: Input,
    Event,
    atob,
    URL,
    File: FileMock,
    DataTransfer: DataTransferMock,
    getComputedStyle: ({ rect }) => ({
      display: rect.width ? "block" : "none",
      visibility: "visible",
      opacity: "1",
    }),
  });
  const run = (args) =>
    vm.runInContext(`${source}(...${JSON.stringify(args)})`, context);
  return {
    run,
    attach({
      target = "#upload",
      files = [fileEntry("hello.txt", "hello")],
    } = {}) {
      return run([origin, target, JSON.stringify(files)]);
    },
  };
}

const fileEntry = (name, text, type = "text/plain") => ({
  name,
  type,
  data: Buffer.from(text).toString("base64"),
});

const failure = (result) => JSON.parse(result)?.error;

const formWithAction = (action) => ({
  getAttribute: (name) => (name === "action" ? action : null),
});

function assertUntouched(input) {
  assert.equal(input.files, null);
  assert.deepEqual(input.events, []);
}

const single = (options) => {
  const input = new Input(options);
  return {
    input,
    fixture: page({ inputs: [input], bySelector: { "#upload": [input] } }),
  };
};

test("attach sets decoded files and dispatches only input and change", () => {
  const { input, fixture } = single();
  assert.equal(fixture.attach(), "ok");
  assert.equal(input.files.length, 1);
  assert.equal(input.files[0].name, "hello.txt");
  assert.equal(input.files[0].type, "text/plain");
  assert.equal(input.files[0].bytes().toString(), "hello");
  assert.deepEqual(input.events, [
    ["input", true],
    ["change", true],
  ]);
});

test("attach attaches every file, including arbitrary bytes, to a multiple input", () => {
  const { input, fixture } = single({ multiple: true });
  const binary = {
    name: "blob.bin",
    type: "application/octet-stream",
    data: Buffer.from([0, 255, 10]).toString("base64"),
  };
  assert.equal(
    fixture.attach({ files: [fileEntry("a.txt", "a"), binary] }),
    "ok",
  );
  assert.deepEqual(
    input.files.map((file) => file.name),
    ["a.txt", "blob.bin"],
  );
  assert.deepEqual([...input.files[1].bytes()], [0, 255, 10]);
});

test("attach accepts a hidden input", () => {
  const { input, fixture } = single({
    rect: { width: 0, height: 0 },
  });
  assert.equal(fixture.attach(), "ok");
  assert.equal(input.files[0].name, "hello.txt");
});

test("attach rejects missing, disabled, disconnected and non-file targets", () => {
  const disconnected = new Input();
  disconnected.isConnected = false;
  const cases = [
    [],
    [new Input({ disabled: true })],
    [new Input({ type: "text" })],
    [disconnected],
  ];
  for (const inputs of cases) {
    const fixture = page({ inputs, bySelector: { "#upload": inputs } });
    assert.equal(failure(fixture.attach()), "file input not found");
    inputs.forEach(assertUntouched);
  }
});

test("attach rejects two eligible matches but uses the only eligible one", () => {
  const [first, second] = [new Input(), new Input()];
  const both = page({
    inputs: [first, second],
    bySelector: { "#upload": [first, second] },
  });
  assert.equal(failure(both.attach()), "file input target is not unique");
  assertUntouched(first);
  const disabled = new Input({ disabled: true });
  const enabled = new Input();
  const one = page({
    inputs: [disabled, enabled],
    bySelector: { "#upload": [disabled, enabled] },
  });
  assert.equal(one.attach(), "ok");
  assertUntouched(disabled);
});

test("attach rejects an invalid selector, another origin and a subframe", () => {
  const { input, fixture } = single();
  assert.equal(
    failure(fixture.attach({ target: "!!invalid" })),
    "invalid file input selector",
  );
  assert.equal(
    failure(fixture.run(["https://other.test", "#upload", "[]"])),
    "document origin changed",
  );
  const frame = page({
    inputs: [input],
    bySelector: { "#upload": [input] },
    subframe: true,
  });
  assert.equal(failure(frame.attach()), "document origin changed");
  assertUntouched(input);
});

test("attach accepts only same-origin forms", () => {
  const same = new Input({ form: formWithAction("/upload") });
  assert.equal(
    page({ inputs: [same], bySelector: { "#upload": [same] } }).attach(),
    "ok",
  );
  const cross = new Input({
    form: formWithAction("https://other.test/upload"),
  });
  const fixture = page({ inputs: [cross], bySelector: { "#upload": [cross] } });
  assert.equal(failure(fixture.attach()), "file input form is cross-origin");
  assertUntouched(cross);
});

test("attach rejects a file count that does not match the multiple attribute", () => {
  const one = single();
  const two = [fileEntry("a.txt", "a"), fileEntry("b.txt", "b")];
  assert.equal(
    failure(one.fixture.attach({ files: two })),
    "file count does not match file input",
  );
  assertUntouched(one.input);
  const many = single({ multiple: true });
  assert.equal(
    failure(many.fixture.attach({ files: [] })),
    "file count does not match file input",
  );
  assertUntouched(many.input);
});

test("attach rejects invalid base64 and malformed file entries", () => {
  const cases = [
    [
      [{ name: "x.txt", type: "text/plain", data: "!!!" }],
      "upload file data is invalid",
    ],
    [
      [{ name: "x.txt", type: "text/plain", data: "aGk" }],
      "upload file data is invalid",
    ],
    [[{ type: "text/plain", data: "aGk=" }], "upload files are invalid"],
    [
      [{ name: "", type: "text/plain", data: "aGk=" }],
      "upload files are invalid",
    ],
    [[{ name: "x.txt", data: "aGk=" }], "upload files are invalid"],
    [[{ name: "x.txt", type: "text/plain" }], "upload files are invalid"],
    [["not-an-object"], "upload files are invalid"],
  ];
  for (const [files, expected] of cases) {
    const { input, fixture } = single();
    assert.equal(failure(fixture.attach({ files })), expected);
    assertUntouched(input);
  }
});
