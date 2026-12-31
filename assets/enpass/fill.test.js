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
  matches(selector) {
    if (selector === ':disabled') return Boolean(this.disabled);
    assert.equal(selector, '[autocomplete~="one-time-code" i]');
    return this.autocomplete?.toLowerCase().split(/\s+/).includes('one-time-code') ?? false;
  }
  getBoundingClientRect() { return this.rect; }
  scrollIntoView() { Object.assign(this, this.afterScroll); }
  contains(element) { return element === this; }
  getRootNode() { return this.ownerDocument ?? {}; }
  focus() { this.ownerDocument.activeElement = this; }
  dispatchEvent(event) { this.events.push([event.type, this.#value, event.bubbles]); }
}

function page(inputs, {
  pageOrigin = 'https://example.test', documentId = 'doc', foreignFrame = false,
  target, targetType,
} = {}) {
  const self = { origin: pageOrigin };
  inputs.forEach((input, index) => {
    const left = 10 + index * 50;
    input.rect ??= { left, right: left + 40, top: 10, bottom: 40 };
  });
  const context = vm.createContext({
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
    __enpassIsLoginField: ({ type }) => type === 'email' || type === 'password',
    __enpassIsCodeField: (input) => ['text', 'password', 'tel', 'number'].includes(input.type)
      && input.matches('[autocomplete~="one-time-code" i]'),
    __enpassRoot: foreignFrame ? null : { __enpassDocument: documentId },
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
  for (const input of inputs) {
    input.ownerDocument = context.document;
    if (input.form) input.form.elements = inputs.filter((other) => other.form === input.form);
  }
  return {
    context,
    run({
      inline = false, username = 'alex@test', password = 'pass"word', requestId = null,
      preflight = false, secondStep, fillDocumentId = 'doc',
    } = {}) {
      const args = ['https://example.test', fillDocumentId, username, password, inline, requestId, preflight];
      if (secondStep !== undefined) args.push(secondStep);
      return vm.runInContext(`${source}(...${JSON.stringify(args)})`, context);
    },
  };
}

function run(inputs, options) {
  return page(inputs, options).run(options);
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

test('does not send credentials to a different document, origin or foreign frame', () => {
  const pass = new Input('password');
  for (const options of [{ pageOrigin: 'null' }, { pageOrigin: 'https://other.test' },
    { documentId: 'next' }, { foreignFrame: true }]) {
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

test('combined selection rejects a replaced identity and survives a controlled input render', () => {
  const form = {};
  const identity = new Input('email', form);
  const password = new Input('password', form);
  const fixture = page([identity, password], { target: password, targetType: 'password' });
  fixture.context.__enpassPair = { form, identity, password };
  identity.dispatchEvent = () => { password.value = ''; };
  assert.equal(fixture.run({ inline: true }), true);
  assert.equal(identity.value, 'alex@test');
  assert.equal(password.value, 'pass"word');
  const replacement = new Input('email', form);
  const changed = page([replacement, password], { target: password, targetType: 'password' });
  changed.context.__enpassPair = fixture.context.__enpassPair;
  password.value = '';
  assert.equal(changed.run({ inline: true }), false);
  assert.equal(replacement.value, '');
  assert.equal(password.value, '');
});

test('automatic delivery never overwrites typing or a retyped password field', () => {
  const form = {};
  const identity = new Input('email', form);
  const password = new Input('password', form);
  const fixture = page([identity, password]);
  fixture.context.__enpassAutomaticPair = () => ({ identity, password, form });
  identity.value = 'typing';
  assert.equal(fixture.run({ inline: 'automatic' }), false);
  assert.equal(identity.value, 'typing');
  assert.equal(password.value, '');
  identity.value = '';
  identity.dispatchEvent = () => { password.type = 'text'; };
  assert.equal(fixture.run({ inline: 'automatic' }), false);
  assert.equal(password.value, '');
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

test('inline shadow target must remain exposed through every shadow host', () => {
  const field = new Input('email', null);
  const fixture = page([], { target: field, targetType: 'email' });
  const doc = fixture.context.document;
  field.rect = { left: 0, right: 100, top: 0, bottom: 30 };
  field.ownerDocument = doc;
  const inner = { shadowRoot: { elementFromPoint: () => field } };
  const outer = { shadowRoot: { elementFromPoint: () => inner } };
  let hit = outer;
  doc.elementFromPoint = () => hit;
  const options = { inline: true, password: null };
  hit = { localName: 'div' };
  assert.equal(fixture.run(options), false);
  hit = outer;
  inner.shadowRoot.elementFromPoint = () => ({ localName: 'div' });
  assert.equal(fixture.run(options), false);
  assert.equal(field.value, '');
  inner.shadowRoot.elementFromPoint = () => field;
  assert.equal(fixture.run(options), true);
  assert.equal(field.value, 'alex@test');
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

for (const mode of ['toolbar', 'inline', 'automatic']) {
  test(`a login without a password from ${mode} never changes the password field`, () => {
    const form = {};
    const username = new Input('email', form);
    const password = new Input('password', form);
    const inline = { toolbar: false, inline: true, automatic: 'automatic' }[mode];
    const filled = mode !== 'automatic';
    assert.equal(run([username, password], {
      inline, target: password, targetType: 'password', password: null,
    }), filled);
    assert.equal(username.value, filled ? 'alex@test' : '');
    assert.deepEqual(password.events, []);
  });
}

test('does not fill anything if no password field is exposed', () => {
  const password = new Input('password', {}, hiddenFields.covered);
  assert.equal(run([password]), false);
  assert.equal(password.value, '');
});

const agentPreflight = { requestId: 'request-1', preflight: true, username: null, password: null };
const agentFill = { requestId: 'request-1' };

test('agent fill requires exactly one eligible field and one prior exact request', () => {
  const form = {};
  const username = new Input('email', form);
  const hidden = new Input('password', form, { opacity: '0' });
  const password = new Input('password', form);
  const fixture = page([username, hidden, password]);
  assert.equal(fixture.run(agentFill), false);
  assert.equal(fixture.run(agentPreflight), 'password');
  assert.equal(username.value, '');
  assert.equal(password.value, '');
  assert.equal(fixture.run({ ...agentFill, requestId: 'wrong-request' }), false);
  assert.equal(fixture.run(agentFill), true);
  assert.equal(username.value, 'alex@test');
  assert.equal(password.value, 'pass"word');
  assert.equal(hidden.value, '');
  assert.equal(fixture.run(agentFill), false);
});

test('agent preflight rejects absent, hidden or ambiguous login fields', () => {
  for (const [reason, fields] of [
    ['no_login_field', []],
    ['no_login_field', [new Input('text'), new Input('password', {}, hiddenFields.covered)]],
    ['several_login_fields', [new Input('password'), new Input('password')]],
    ['several_login_fields', [new Input('email'), new Input('email')]],
  ]) {
    const fixture = page(fields);
    assert.equal(fixture.run(agentPreflight), reason);
    assert.equal(fixture.run(agentFill), false);
    for (const field of fields) assert.equal(field.value, '');
  }
});

test('agent fill scrolls to fields that a notice covers or that are below the window', () => {
  const form = {};
  const [notice, inView] = [{}, { left: 10, right: 50, top: 200, bottom: 230 }];
  const email = new Input('email', form, { hit: notice, afterScroll: { hit: undefined } });
  const below = { left: 10, right: 50, top: 600, bottom: 630 };
  const pass = new Input('password', form, { rect: below, afterScroll: { rect: inView } });
  assert.equal(run([email, pass]), false, 'only a request of an agent scrolls');
  const fixture = page([email, pass]);
  assert.equal(fixture.run(agentPreflight), 'password');
  assert.equal(fixture.run(agentFill), true);
  assert.deepEqual([email.value, pass.value], ['alex@test', 'pass"word']);

  const covered = page([new Input('password', form, { hit: notice })]);
  assert.equal(covered.run(agentPreflight), 'no_login_field');
});

test('agent fill writes only the username in a first step without a password field', () => {
  const username = new Input('email');
  const hidden = new Input('password', username.form, hiddenFields.covered);
  const fixture = page([new Input('text'), username, hidden]);
  assert.equal(fixture.run(agentPreflight), 'username');
  assert.equal(fixture.run(agentFill), false, 'a password must not go into the username field');
  assert.equal(username.value, '');
  assert.equal(fixture.run(agentPreflight), 'username');
  assert.equal(fixture.run({ ...agentFill, password: null }), true);
  assert.equal(username.value, 'alex@test');
  assert.equal(hidden.value, '');
});

test('agent fill rejects changed fields in the same document', () => {
  for (const change of ['replacement', 'detached', 'hidden', 'retyped', 'ambiguous', 'username replacement']) {
    const form = {};
    const username = new Input('email', form);
    const password = new Input('password', form);
    const fields = [username, password];
    const fixture = page(fields);
    assert.equal(fixture.run(agentPreflight), 'password');
    switch (change) {
      case 'replacement': fields[1] = new Input('password', form, { rect: password.rect }); break;
      case 'detached': password.isConnected = false; break;
      case 'hidden': password.opacity = '0'; break;
      case 'retyped': password.type = 'text'; break;
      case 'ambiguous': fields.push(new Input('password', form, { rect: { left: 200, right: 250, top: 10, bottom: 40 } })); break;
      case 'username replacement': fields[0] = new Input('email', form, { rect: username.rect }); break;
    }
    assert.equal(fixture.run(agentFill), false, change);
    for (const field of [username, password, ...fields]) assert.equal(field.value, '');
  }
});

test('agent fill rejects a changed origin, document or frame after preflight', () => {
  for (const change of [context => { context.self.origin = 'https://other.test'; },
    context => { context.__enpassRoot.__enpassDocument = 'next'; },
    context => { context.__enpassRoot = null; }]) {
    const field = new Input('password');
    const fixture = page([field]);
    assert.equal(fixture.run(agentPreflight), 'password');
    change(fixture.context);
    assert.equal(fixture.run(agentFill), false);
    assert.equal(field.value, '');
  }
});

const codeAutocomplete = { autocomplete: 'section-login ONE-TIME-CODE' };
const codeFill = { secondStep: true, username: null, password: '012345' };
const codePreflight = { ...agentPreflight, secondStep: true };
const agentCodeFill = { ...agentFill, ...codeFill };

function assertUntouched(...fields) {
  for (const field of fields) {
    assert.equal(field.value, '');
    assert.deepEqual(field.events, []);
  }
}

test('agent code fill requires a matching preflight and writes only the unique explicit code field', () => {
  const form = {};
  const username = new Input('email', form);
  const password = new Input('password', form);
  const code = new Input('password', form, codeAutocomplete);
  const disabled = new Input('tel', form, { ...codeAutocomplete, disabled: true });
  const fixture = page([username, password, code, disabled]);

  assert.equal(fixture.run(agentCodeFill), false);
  assert.equal(fixture.run(codePreflight), 'code');
  assert.equal(fixture.run({ ...agentCodeFill, requestId: 'wrong-request' }), false);
  assertUntouched(username, password, code, disabled);
  assert.equal(fixture.run(agentCodeFill), true);
  assert.deepEqual(code.events, [['input', '012345', true], ['change', '012345', true]]);
  assertUntouched(username, password, disabled);
  assert.equal(fixture.run(agentCodeFill), false);
});

test('agent code preflight distinguishes missing and several eligible fields', () => {
  const noCodes = [
    new Input('text', {}, { name: 'otp', autocomplete: 'not-one-time-code' }),
    new Input('email', {}, codeAutocomplete),
    new Input('tel', {}, { ...codeAutocomplete, visibility: 'hidden' }),
  ];
  const fixture = page(noCodes);
  assert.equal(fixture.run(codePreflight), 'no_code_field');
  assert.equal(fixture.run(agentCodeFill), false);
  assertUntouched(...noCodes);

  const codes = [new Input('text', {}, codeAutocomplete), new Input('number', {}, codeAutocomplete)];
  const ambiguous = page(codes);
  assert.equal(ambiguous.run(codePreflight), 'several_code_fields');
  assert.equal(ambiguous.run(agentCodeFill), false);
  assertUntouched(...codes);
});

test('agent code fill rejects replacement, ambiguity, and eligibility changes after preflight', () => {
  const changes = {
    replacement(fields, code) { fields[0] = new Input('text', {}, { ...codeAutocomplete, rect: code.rect }); },
    detached(_fields, code) { code.isConnected = false; },
    hidden(_fields, code) { code.opacity = '0'; },
    retyped(_fields, code) { code.type = 'tel'; },
    unmarked(_fields, code) { code.autocomplete = 'username'; },
    ambiguous(_fields, _code, other) { other.autocomplete = codeAutocomplete.autocomplete; },
  };
  for (const [change, mutate] of Object.entries(changes)) {
    const code = new Input('text', {}, codeAutocomplete);
    const other = new Input('text');
    const fields = [code, other];
    const fixture = page(fields);
    assert.equal(fixture.run(codePreflight), 'code');
    mutate(fields, code, other);
    assert.equal(fixture.run(agentCodeFill), false, change);
    assertUntouched(code, ...fields);
  }
});

test('agent code fill cannot use a preflight for a different document ID or mode', () => {
  const password = new Input('password');
  const code = new Input('text', {}, codeAutocomplete);
  const fixture = page([password, code]);
  assert.equal(fixture.run(codePreflight), 'code');
  assert.equal(fixture.run(agentFill), false);
  assert.equal(fixture.run(agentPreflight), 'password');
  assert.equal(fixture.run(agentCodeFill), false);

  assert.equal(fixture.run(codePreflight), 'code');
  fixture.context.__enpassRoot.__enpassDocument = 'next';
  assert.equal(fixture.run({ ...agentCodeFill, fillDocumentId: 'next' }), false);
  assertUntouched(password, code);
});

test('manual inline code fill writes only the captured field for every supported type', () => {
  for (const type of ['text', 'password', 'tel', 'number']) {
    const form = {
      submit() { assert.fail('submitted the form'); },
      requestSubmit() { assert.fail('requested form submission'); },
    };
    const other = new Input('text', form, codeAutocomplete);
    const target = new Input(type, form, codeAutocomplete);
    const password = new Input('password', form);
    Object.defineProperty(target, 'value', { set() { assert.fail('used overridden setter'); } });
    const fixture = page([other, target, password], { target, targetType: type });
    assert.equal(fixture.run({ ...codeFill, inline: 'inline' }), true, type);
    assert.deepEqual(target.events, [['input', '012345', true], ['change', '012345', true]]);
    assertUntouched(other, password);
  }
});

test('code fill rejects toolbar, automatic, mixed modes and non-digit payloads', () => {
  const code = new Input('text', {}, codeAutocomplete);
  const fixture = page([code], { target: code, targetType: 'text' });
  const manual = { ...codeFill, inline: true };
  for (const options of [codeFill, { ...manual, inline: 'automatic' },
    { ...manual, requestId: 'request-1' }, { ...manual, preflight: true }, { ...manual, username: 'alex@test' }]) {
    assert.equal(fixture.run(options), false);
  }
  for (const password of [null, 123, '', '123\n', '12 34', '+123', '123e4', '123a', '１２３']) {
    assert.equal(fixture.run({ ...manual, password }), false, JSON.stringify(password));
  }
  assertUntouched(code);
});

test('manual inline code fill rechecks the captured type and autocomplete token', () => {
  const code = new Input('password', {}, codeAutocomplete);
  const fixture = page([code], { target: code, targetType: 'password' });
  const manual = { ...codeFill, inline: true };
  code.type = 'text';
  assert.equal(fixture.run(manual), false);
  code.type = 'password';
  code.autocomplete = 'current-password';
  assert.equal(fixture.run(manual), false);
  assertUntouched(code);
});

test('toolbar, inline, automatic and agent login fills skip explicit code fields in mixed forms', () => {
  for (const mode of ['toolbar', 'inline', 'automatic', 'agent']) {
    const form = {};
    const identity = new Input('email', form);
    const codes = ['text', 'email', 'password'].map(type => new Input(type, form, codeAutocomplete));
    const password = new Input('password', form);
    const fixture = page([identity, ...codes, password], { target: password, targetType: 'password' });
    fixture.context.__enpassAutomaticPair = () => ({ identity, password, form });
    if (mode === 'agent') assert.equal(fixture.run(agentPreflight), 'password');
    const options = { toolbar: {}, inline: { inline: true }, automatic: { inline: 'automatic' }, agent: agentFill };
    assert.equal(fixture.run(options[mode]), true, mode);
    assert.equal(identity.value, 'alex@test');
    assert.equal(password.value, 'pass"word');
    if (mode === 'automatic') assert.equal(fixture.context.document.activeElement, password);
    assertUntouched(...codes);
  }
});

test('agent username-only and captured inline login paths do not treat code fields as credentials', () => {
  const username = new Input('email');
  const masked = new Input('password', {}, codeAutocomplete);
  const emailCode = new Input('email', {}, codeAutocomplete);
  const fixture = page([username, masked, emailCode]);
  assert.equal(fixture.run(agentPreflight), 'username');
  assert.equal(fixture.run({ ...agentFill, password: null }), true);
  assert.equal(username.value, 'alex@test');

  assert.equal(run([masked], { inline: true, target: masked, targetType: 'password' }), false);
  assert.equal(run([emailCode], { inline: true, target: emailCode, targetType: 'email', password: null }), false);
  assertUntouched(masked, emailCode);
});

test('login fill stops if the username input event changes the password field into a code field', () => {
  const form = {};
  const identity = new Input('email', form);
  const password = new Input('password', form);
  const dispatch = identity.dispatchEvent.bind(identity);
  identity.dispatchEvent = (event) => {
    dispatch(event);
    if (event.type === 'input') password.autocomplete = codeAutocomplete.autocomplete;
  };
  assert.equal(run([identity, password]), false);
  assert.equal(identity.value, 'alex@test');
  assertUntouched(password);
});
