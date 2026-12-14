const assert = require('node:assert/strict');
const fs = require('node:fs');
const test = require('node:test');
const vm = require('node:vm');
const source = fs.readFileSync(`${__dirname}/upload.js`, 'utf8');

class FileMock {
  constructor(parts, name, options = {}) {
    this.parts = parts;
    this.name = name;
    this.type = options.type ?? '';
  }
  bytes() {
    return Buffer.concat(this.parts.map((part) => Buffer.from(Array.from(part))));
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
    type = 'file', multiple = false, disabled = false, form = null,
    display, visibility, opacity, rect,
  } = {}) {
    Object.assign(this, { type, multiple, disabled, form, display, visibility, opacity });
    this.isConnected = true;
    this.files = null;
    this.events = [];
    this.ownerDocument = null;
    this.rect = rect ?? { width: 10, height: 10 };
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
      if (selector === '!!invalid') throw new SyntaxError('invalid selector');
      return bySelector[selector] ?? [];
    },
  };
}

function page({
  origin = 'https://example.test', inputs = [], bySelector = {}, subframe = false,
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
    getComputedStyle: (element) => ({
      display: element.display ?? 'block',
      visibility: element.visibility ?? 'visible',
      opacity: element.opacity ?? '1',
    }),
  });
  const run = (args) => vm.runInContext(`${source}(...${JSON.stringify(args)})`, context);
  return {
    context,
    document: documentMock,
    bySelector,
    origin,
    run,
    setDocument(next) {
      context.document = next;
    },
    prepare(target = '#upload', nonce = 'nonce-1') {
      return run(['prepare', origin, target, nonce, '', '[]']);
    },
    attach({
      target = '#upload', nonce = 'nonce-1', attachOrigin = origin,
      files = [fileEntry('hello.txt', 'hello')],
    } = {}) {
      return run(['attach', origin, target, nonce, attachOrigin, JSON.stringify(files)]);
    },
  };
}

const fileEntry = (name, text, type = 'text/plain') => ({
  name,
  type,
  data: Buffer.from(text).toString('base64'),
});

const failure = (result) => JSON.parse(result)?.error;

const formWithAction = (action) => ({
  getAttribute: (name) => (name === 'action' ? action : null),
});

function assertUntouched(input) {
  assert.equal(input.files, null);
  assert.deepEqual(input.events, []);
}

test('prepare binds the unique visible file input and returns origin and multiple', () => {
  const input = new Input();
  const fixture = page({ inputs: [input], bySelector: { '#upload': [input] } });
  assert.deepEqual(JSON.parse(fixture.prepare()), {
    origin: 'https://example.test',
    multiple: false,
  });
});

test('prepare reports multiple for a multiple file input', () => {
  const input = new Input({ multiple: true });
  const fixture = page({ inputs: [input], bySelector: { '#upload': [input] } });
  assert.deepEqual(JSON.parse(fixture.prepare()), {
    origin: 'https://example.test',
    multiple: true,
  });
});

test('prepare rejects missing, hidden, disabled, disconnected and non-file targets', () => {
  const cases = [
    {},
    { '#upload': [new Input({ display: 'none' })] },
    { '#upload': [new Input({ visibility: 'hidden' })] },
    { '#upload': [new Input({ opacity: '0' })] },
    { '#upload': [new Input({ rect: { width: 0, height: 10 } })] },
    { '#upload': [new Input({ disabled: true })] },
    { '#upload': [new Input({ type: 'text' })] },
  ];
  for (const bySelector of cases) {
    const inputs = Object.values(bySelector).flat();
    const fixture = page({ inputs, bySelector });
    assert.equal(failure(fixture.prepare()), 'file input not found');
  }
  const disconnected = new Input();
  disconnected.isConnected = false;
  const fixture = page({
    inputs: [disconnected],
    bySelector: { '#upload': [disconnected] },
  });
  assert.equal(failure(fixture.prepare()), 'file input not found');
});

test('prepare rejects when two visible file inputs match the target', () => {
  const first = new Input();
  const second = new Input();
  const fixture = page({
    inputs: [first, second],
    bySelector: { '#upload': [first, second] },
  });
  assert.equal(failure(fixture.prepare()), 'file input target is not unique');
});

test('prepare binds the only eligible input when another match is hidden', () => {
  const hidden = new Input({ display: 'none' });
  const visible = new Input();
  const fixture = page({
    inputs: [hidden, visible],
    bySelector: { '#upload': [hidden, visible] },
  });
  assert.deepEqual(JSON.parse(fixture.prepare()), {
    origin: 'https://example.test',
    multiple: false,
  });
});

test('prepare rejects an invalid selector, an empty nonce and a changed origin', () => {
  const input = new Input();
  const fixture = page({ inputs: [input], bySelector: { '#upload': [input] } });
  assert.equal(failure(fixture.prepare('!!invalid')), 'invalid file input selector');
  assert.equal(failure(fixture.prepare('#upload', '')), 'upload nonce is invalid');
  assert.equal(
    failure(fixture.run(['prepare', 'https://other.test', '#upload', 'n', '', '[]'])),
    'document origin changed',
  );
});

test('prepare is rejected in a subframe', () => {
  const input = new Input();
  const fixture = page({
    inputs: [input],
    bySelector: { '#upload': [input] },
    subframe: true,
  });
  assert.equal(failure(fixture.prepare()), 'document origin changed');
});

test('prepare returns the same-origin form origin and a cross-origin form origin', () => {
  const sameOrigin = new Input({ form: formWithAction('/upload') });
  const same = page({ inputs: [sameOrigin], bySelector: { '#upload': [sameOrigin] } });
  assert.deepEqual(JSON.parse(same.prepare()), {
    origin: 'https://example.test',
    multiple: false,
  });

  const crossOrigin = new Input({ form: formWithAction('https://other.test/upload') });
  const cross = page({ inputs: [crossOrigin], bySelector: { '#upload': [crossOrigin] } });
  assert.deepEqual(JSON.parse(cross.prepare()), {
    origin: 'https://other.test',
    multiple: false,
  });
});

test('attach sets decoded files and dispatches only input and change', () => {
  const input = new Input();
  const fixture = page({ inputs: [input], bySelector: { '#upload': [input] } });
  fixture.prepare();
  assert.equal(fixture.attach(), 'ok');
  assert.equal(input.files.length, 1);
  assert.equal(input.files[0].name, 'hello.txt');
  assert.equal(input.files[0].type, 'text/plain');
  assert.equal(input.files[0].bytes().toString(), 'hello');
  assert.deepEqual(input.events, [['input', true], ['change', true]]);
});

test('attach attaches every file, including arbitrary bytes, to a multiple input', () => {
  const input = new Input({ multiple: true });
  const fixture = page({ inputs: [input], bySelector: { '#upload': [input] } });
  fixture.prepare();
  const binary = {
    name: 'blob.bin',
    type: 'application/octet-stream',
    data: Buffer.from([0, 255, 10]).toString('base64'),
  };
  const result = fixture.attach({
    files: [fileEntry('a.txt', 'a'), binary],
  });
  assert.equal(result, 'ok');
  assert.deepEqual(input.files.map((file) => file.name), ['a.txt', 'blob.bin']);
  assert.deepEqual([...input.files[1].bytes()], [0, 255, 10]);
  assert.deepEqual(input.events, [['input', true], ['change', true]]);
});

for (const [reason, mutate] of Object.entries({
  disconnected: (input) => { input.isConnected = false; },
  disabled: (input) => { input.disabled = true; },
  hidden: (input) => { input.display = 'none'; },
  transparent: (input) => { input.opacity = '0'; },
})) {
  test(`attach rejects a target that became ${reason} after prepare`, () => {
    const input = new Input();
    const fixture = page({ inputs: [input], bySelector: { '#upload': [input] } });
    fixture.prepare();
    mutate(input);
    assert.equal(failure(fixture.attach()), 'upload target is stale');
    assertUntouched(input);
  });
}

test('attach rejects a wrong nonce and a mismatched target without touching the input', () => {
  const input = new Input();
  const fixture = page({ inputs: [input], bySelector: { '#upload': [input] } });
  fixture.prepare();
  assert.equal(failure(fixture.attach({ nonce: 'wrong' })), 'upload target is stale');
  assert.equal(failure(fixture.attach({ target: '#other' })), 'upload target is stale');
  assertUntouched(input);
});

test('attach consumes the binding so a second attempt is stale', () => {
  const input = new Input();
  const fixture = page({ inputs: [input], bySelector: { '#upload': [input] } });
  fixture.prepare();
  assert.equal(fixture.attach(), 'ok');
  assert.equal(failure(fixture.attach()), 'upload target is stale');
  assert.deepEqual(input.events, [['input', true], ['change', true]]);
  assert.equal(input.files.length, 1);
});

test('attach rejects a replacement node instead of adopting it', () => {
  const original = new Input();
  const replacement = new Input();
  const bySelector = { '#upload': [original] };
  const fixture = page({ inputs: [original, replacement], bySelector });
  fixture.prepare();
  bySelector['#upload'] = [replacement];
  assert.equal(failure(fixture.attach()), 'upload target is stale');
  assertUntouched(original);
  assertUntouched(replacement);
});

test('attach never attaches to a file input in a replaced document', () => {
  const first = new Input();
  const fixture = page({ inputs: [first], bySelector: { '#upload': [first] } });
  fixture.prepare();
  const second = new Input();
  const nextDocument = makeDocument(fixture.origin, { '#upload': [second] });
  second.ownerDocument = nextDocument;
  fixture.setDocument(nextDocument);
  assert.equal(failure(fixture.attach()), 'upload target is stale');
  assertUntouched(first);
  assertUntouched(second);
});

test('a new prepare replaces the pending binding for the document', () => {
  const first = new Input();
  const second = new Input();
  const bySelector = { '#first': [first], '#second': [second] };
  const fixture = page({ inputs: [first, second], bySelector });
  fixture.prepare('#first', 'nonce-1');
  fixture.prepare('#second', 'nonce-2');
  assert.equal(
    failure(fixture.attach({ target: '#first', nonce: 'nonce-1' })),
    'upload target is stale',
  );
  assertUntouched(first);
  assert.equal(
    fixture.attach({ target: '#second', nonce: 'nonce-2' }),
    'ok',
  );
  assert.deepEqual(second.events, [['input', true], ['change', true]]);
});

test('attach rejects a file count that does not match the multiple attribute', () => {
  const single = new Input();
  const singleFixture = page({
    inputs: [single],
    bySelector: { '#upload': [single] },
  });
  singleFixture.prepare();
  assert.equal(
    failure(singleFixture.attach({
      files: [fileEntry('a.txt', 'a'), fileEntry('b.txt', 'b')],
    })),
    'file count does not match file input',
  );
  assertUntouched(single);

  const multiple = new Input({ multiple: true });
  const multipleFixture = page({
    inputs: [multiple],
    bySelector: { '#upload': [multiple] },
  });
  multipleFixture.prepare();
  assert.equal(
    failure(multipleFixture.attach({ files: [] })),
    'file count does not match file input',
  );
  assertUntouched(multiple);
});

test('attach rejects when the multiple attribute changes after prepare', () => {
  const input = new Input();
  const fixture = page({ inputs: [input], bySelector: { '#upload': [input] } });
  fixture.prepare();
  input.multiple = true;
  assert.equal(failure(fixture.attach()), 'file input changed since prepare');
  assertUntouched(input);
});

test('attach rejects a cross-origin form even when given its prepared origin', () => {
  const input = new Input({ form: formWithAction('https://other.test/upload') });
  const fixture = page({ inputs: [input], bySelector: { '#upload': [input] } });
  assert.deepEqual(JSON.parse(fixture.prepare()), {
    origin: 'https://other.test',
    multiple: false,
  });
  assert.equal(
    failure(fixture.attach({ attachOrigin: 'https://other.test' })),
    'file input form is cross-origin',
  );
  assertUntouched(input);
});

test('attach rejects when the form action becomes cross-origin after prepare', () => {
  let action = '/upload';
  const form = { getAttribute: (name) => (name === 'action' ? action : null) };
  const input = new Input({ form });
  const fixture = page({ inputs: [input], bySelector: { '#upload': [input] } });
  fixture.prepare();
  action = 'https://other.test/upload';
  assert.equal(failure(fixture.attach()), 'file input form is cross-origin');
  assertUntouched(input);
});

test('attach rejects a mismatched origin argument', () => {
  const input = new Input();
  const fixture = page({ inputs: [input], bySelector: { '#upload': [input] } });
  fixture.prepare();
  assert.equal(
    failure(fixture.attach({ attachOrigin: 'https://other.test' })),
    'upload origin changed',
  );
  assertUntouched(input);
});

test('attach rejects invalid base64 and malformed file entries', () => {
  const cases = [
    [[{ name: 'x.txt', type: 'text/plain', data: '!!!' }], 'upload file data is invalid'],
    [[{ name: 'x.txt', type: 'text/plain', data: 'aGk' }], 'upload file data is invalid'],
    [[{ type: 'text/plain', data: 'aGk=' }], 'upload files are invalid'],
    [[{ name: '', type: 'text/plain', data: 'aGk=' }], 'upload files are invalid'],
    [[{ name: 'x.txt', data: 'aGk=' }], 'upload files are invalid'],
    [[{ name: 'x.txt', type: 'text/plain' }], 'upload files are invalid'],
    [['not-an-object'], 'upload files are invalid'],
  ];
  for (const [files, expected] of cases) {
    const input = new Input();
    const fixture = page({ inputs: [input], bySelector: { '#upload': [input] } });
    fixture.prepare();
    assert.equal(failure(fixture.attach({ files })), expected);
    assertUntouched(input);
  }
});
