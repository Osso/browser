const assert = require('node:assert/strict');
const fs = require('node:fs');
const test = require('node:test');
const vm = require('node:vm');
const source = fs.readFileSync(`${__dirname}/fill.js`, 'utf8');

class Input {
  #value = '';
  events = [];
  constructor(type, form = {}, options = {}) {
    Object.assign(this, { type, form, isConnected: true, ...options });
  }
  get value() { return this.#value; }
  set value(value) { this.#value = value; }
  matches(selector) { return selector === ':disabled' && this.disabled; }
  getBoundingClientRect() { return this.rect; }
  contains(element) { return element === this; }
  dispatchEvent(event) { this.events.push([event.type, this.#value, event.bubbles]); }
}

function run(inputs, {
  pageOrigin = 'https://example.test', documentId = 'doc', subframe = false,
  inline = false, target, targetType, username = 'alex@test', password = 'pass"word',
} = {}) {
  const self = { origin: pageOrigin };
  inputs.forEach((input, index) => {
    const left = 10 + index * 50;
    input.rect ??= { left, right: left + 40, top: 10, bottom: 40 };
  });
  return vm.runInNewContext(`${source}('https://example.test', 'doc', ${JSON.stringify(username)}, ${JSON.stringify(password)}, ${inline})`, {
    document: {
      querySelectorAll: () => inputs,
      contains: (input) => inputs.includes(input),
      elementFromPoint(x, y) {
        if (x < 0 || x >= 500 || y < 0 || y >= 500) return null;
        const input = inputs.find(({ rect }) =>
          rect.left <= x && x < rect.right && rect.top <= y && y < rect.bottom);
        return input?.hit ?? input ?? null;
      },
    },
    HTMLInputElement: Input,
    Event,
    self,
    top: subframe ? {} : self,
    __enpassDocument: documentId,
    __enpassFillTarget: target,
    __enpassFillTargetType: targetType,
    innerWidth: 500,
    innerHeight: 500,
    getComputedStyle: (node) => ({
      display: node.display ?? 'block',
      visibility: node.visibility ?? 'visible',
      opacity: node.opacity ?? '1',
    }),
  });
}

test('fills the visible password and nearest preceding username in its form', () => {
  const form = {};
  const email = new Input('email', form);
  const pass = new Input('password', form);
  const unused = [
    new Input('password', form, { parentElement: { opacity: '0' } }),
    new Input('password', form, { display: 'none' }),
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
    assert.equal(run([pass], {
      ...options, inline: true, target: pass, targetType: 'password',
    }), false);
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

const hiddenFields = {
  offscreen: { rect: { left: -9999, right: -9959, top: 10, bottom: 40 } },
  'zero area': { rect: { left: 10, right: 10, top: 10, bottom: 40 } },
  covered: { hit: { localName: 'div' } },
  'wrong label': { hit: { localName: 'label', control: new Input('text') } },
  transparent: { opacity: '0' },
  'visibility hidden': { visibility: 'hidden' },
  'display none': { display: 'none' },
  'read-only': { readOnly: true },
  disabled: { disabled: true },
};

for (const [reason, options] of Object.entries(hiddenFields)) {
  test(`skips ${reason} password and username fields`, () => {
    const form = {};
    const decoyPassword = new Input('password', form, options);
    const username = new Input('email', form);
    const decoyUsername = new Input('email', form, options);
    const password = new Input('password', form);
    assert.equal(run([decoyPassword, username, decoyUsername, password]), true);
    assert.equal(username.value, 'alex@test');
    assert.equal(password.value, 'pass"word');
    for (const field of [decoyPassword, decoyUsername]) {
      assert.equal(field.value, '');
      assert.deepEqual(field.events, []);
    }
  });
}

test('hit-tests the viewport intersection and accepts the field’s label', () => {
  const password = new Input('password', {}, {
    rect: { left: -100, right: 20, top: 10, bottom: 40 },
  });
  password.hit = { localName: 'label', control: password };
  assert.equal(run([password]), true);
  assert.equal(password.value, 'pass"word');
});

test('inline username selection fills only the exact selected username', () => {
  const form = {};
  const username = new Input('email', form);
  const password = new Input('password', form);
  assert.equal(run([username, password], {
    inline: true, target: username, targetType: 'email', password: null,
  }), true);
  assert.equal(username.value, 'alex@test');
  assert.deepEqual(username.events.map(([type]) => type), ['input', 'change']);
  assert.equal(password.value, '');
  assert.deepEqual(password.events, []);
});

test('inline password selection fills only its preceding same-form username and target', () => {
  const form = {};
  const otherFormUsername = new Input('text', {});
  const username = new Input('email', form);
  const password = new Input('password', form);
  const laterPassword = new Input('password', form);
  assert.equal(run([otherFormUsername, username, password, laterPassword], {
    inline: true, target: password, targetType: 'password',
  }), true);
  assert.equal(otherFormUsername.value, '');
  assert.equal(username.value, 'alex@test');
  assert.equal(password.value, 'pass"word');
  assert.equal(laterPassword.value, '');
  assert.deepEqual(laterPassword.events, []);
});

test('inline fill rejects a detached, replaced, retyped, or hidden target', () => {
  const detached = new Input('password', {}, { isConnected: false });
  const selected = new Input('password');
  const replacement = new Input('password');
  const retyped = new Input('email');
  const hidden = new Input('password', {}, { visibility: 'hidden' });
  for (const [inputs, target, targetType] of [
    [[detached], detached, 'password'],
    [[replacement], selected, 'password'],
    [[retyped], retyped, 'password'],
    [[hidden], hidden, 'password'],
  ]) {
    assert.equal(run(inputs, { inline: true, target, targetType }), false);
    for (const input of inputs) {
      assert.equal(input.value, '');
      assert.deepEqual(input.events, []);
    }
  }
});

test('inline mode requires credentials to match the selected field kind', () => {
  const username = new Input('text');
  assert.equal(run([username], {
    inline: true, target: username, targetType: 'text', password: 'unexpected',
  }), false);
  assert.equal(username.value, '');
  assert.deepEqual(username.events, []);

  const password = new Input('password');
  assert.equal(run([password], {
    inline: true, target: password, targetType: 'password', password: null,
  }), false);
  assert.equal(password.value, '');
  assert.deepEqual(password.events, []);
});

test('does not fill anything if no password field is exposed', () => {
  const password = new Input('password', {}, hiddenFields.covered);
  assert.equal(run([password]), false);
  assert.equal(password.value, '');
});
