const assert = require('node:assert/strict');
const fs = require('node:fs');
const test = require('node:test');
const vm = require('node:vm');
const source = fs.readFileSync(`${__dirname}/fill.js`, 'utf8');

class Input {
  #value = '';
  events = [];
  constructor(type, form = {}, options = {}) {
    Object.assign(this, { type, form, ...options });
  }
  get value() { return this.#value; }
  set value(value) { this.#value = value; }
  matches(selector) { return selector === ':disabled' && this.disabled; }
  getClientRects() { return this.hidden ? [] : [{}]; }
  dispatchEvent(event) { this.events.push([event.type, this.#value, event.bubbles]); }
}

function run(inputs, { pageOrigin = 'https://example.test', documentId = 'doc', subframe = false } = {}) {
  const self = { origin: pageOrigin };
  return vm.runInNewContext(`${source}('https://example.test', 'doc', 'alex@test', 'pass"word')`, {
    document: { querySelectorAll: () => inputs },
    HTMLInputElement: Input,
    Event,
    self,
    top: subframe ? {} : self,
    __enpassDocument: documentId,
    getComputedStyle: (node) => ({ visibility: node.visibility ?? 'visible', opacity: node.opacity ?? '1' }),
  });
}

test('fills the visible password and nearest preceding username in its form', () => {
  const form = {};
  const email = new Input('email', form);
  const pass = new Input('password', form);
  const unused = [
    new Input('password', form, { parentElement: { opacity: '0' } }),
    new Input('password', form, { hidden: true }),
    new Input('text', form),
    new Input('text', {}, {}),
    new Input('email', form, { disabled: true }),
    new Input('email', form),
  ];
  const [transparent, hidden, early, otherForm, disabled, later] = unused;
  Object.defineProperty(pass, 'value', { set() { assert.fail('used overridden setter'); } });
  assert.equal(run([transparent, hidden, early, email, otherForm, disabled, pass, later]), true);
  assert.deepEqual(email.events, [['input', 'alex@test', true], ['change', 'alex@test', true]]);
  assert.deepEqual(pass.events, [['input', 'pass"word', true], ['change', 'pass"word', true]]);
  for (const field of unused) assert.deepEqual(field.events, []);
});

test('does not send credentials to a different document, origin or frame', () => {
  const pass = new Input('password');
  for (const options of [{ pageOrigin: 'null' }, { pageOrigin: 'https://other.test' },
    { documentId: 'next' }, { subframe: true }]) {
    assert.equal(run([pass], options), false);
  }
  assert.equal(pass.value, '');
  assert.deepEqual(pass.events, []);
});

test('fills a standalone password without choosing an unrelated text input', () => {
  const email = new Input('email', null);
  const pass = new Input('password', null);
  assert.equal(run([email, pass]), true);
  assert.equal(email.value, '');
  assert.equal(pass.value, 'pass"word');
});

test('does not fill a read-only password', () => {
  const pass = new Input('password', {}, { readOnly: true });
  assert.equal(run([pass]), false);
  assert.equal(pass.value, '');
});
