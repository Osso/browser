const assert = require('node:assert/strict');
const fs = require('node:fs');
const test = require('node:test');
const vm = require('node:vm');

const source = fs.readFileSync(`${__dirname}/address.js`, 'utf8');
const address = {
  street: '21 Oak Street',
  city: 'Dallas',
  postalCode: '75201',
  country: ' us ',
  state: 'Texas',
};

class Control extends EventTarget {
  disabled = false;
  events = [];

  constructor(name) {
    super();
    this.name = name;
    for (const type of ['input', 'change']) {
      this.addEventListener(type, event => this.events.push([type, this.value, event.bubbles]));
    }
  }

  matches(selector) {
    assert.equal(selector, ':disabled');
    return this.disabled;
  }
}

class Input extends Control {
  #value = '';
  type = 'text';
  readOnly = false;

  get value() { return this.#value; }
  set value(value) { this.#value = value; }
}

class Select extends Control {
  #index = 0;
  multiple = false;

  constructor(button, options) {
    super('');
    this.previousElementSibling = button;
    this.options = options;
  }

  get selectedIndex() { return this.#index; }
  set selectedIndex(index) { this.#index = index; }
  get value() { return this.options[this.#index]?.value ?? ''; }
}

function option(value, text, disabled = false) {
  return { value, text, matches: selector => selector === ':disabled' && disabled };
}

function combobox(attributes, textContent) {
  return {
    labels: [],
    textContent,
    getAttribute: name => attributes[name] ?? null,
    matches: selector => selector === 'button[role="combobox"]',
  };
}

function mountForm(doc, elements) {
  const form = {
    ownerDocument: doc,
    isConnected: true,
    elements,
    contains: control => elements.includes(control),
  };
  for (const control of elements) control.form = form;
  return form;
}

function page() {
  const street = new Input('address_line1');
  const city = new Input('city');
  const zip = new Input('zipcode');
  const gift = new Input('gift_code');
  const otherStreet = new Input('address_line1');
  const country = new Select(combobox({ 'aria-labelledby': 'countryLabel' }, 'Canada'), [
    option('CA', 'Canada'),
    option('US', 'United States'),
  ]);
  const stateButton = combobox({ 'aria-labelledby': 'countryLabel' }, 'Select a state');
  stateButton.labels = [{ textContent: 'State' }];
  const state = new Select(stateButton, [option('', 'Select a state'), option('TX', 'Texas')]);
  const unrelated = new Select(combobox({}, 'Currency'), [option('CAD', 'Canadian dollar')]);
  const doc = {
    activeElement: street,
    getElementById: id => id === 'countryLabel' ? { textContent: 'Country' } : null,
  };
  const form = mountForm(doc, [street, city, zip, gift, country, state, unrelated]);
  mountForm(doc, [otherStreet]);
  const context = vm.createContext({ document: doc, HTMLInputElement: Input, HTMLSelectElement: Select, Event });
  vm.runInContext(source, context);
  return {
    doc, form, context, street, city, zip, gift, otherStreet, country, state, unrelated,
    target: context.__enpassAddressTarget,
  };
}

function replaceControl(form, original) {
  const replacement = new Input(original.name);
  replacement.form = form;
  form.elements[form.elements.indexOf(original)] = replacement;
  original.form = null;
  return replacement;
}

function rejectInstanceSetter(control, property) {
  const { get } = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(control), property);
  Object.defineProperty(control, property, {
    get,
    set() { assert.fail(`Used the instance ${property} setter`); },
  });
}

function assertFilled(control, value) {
  assert.deepEqual(control.events, [['input', value, true], ['change', value, true]]);
}

test('fills only the original form when Enpass returns an address directly', async () => {
  const { doc, street, city, zip, gift, otherStreet, country, state, unrelated, target } = page();
  rejectInstanceSetter(street, 'value');
  rejectInstanceSetter(country, 'selectedIndex');
  gift.value = 'GIFT-123';
  const fill = target(street);
  assert.equal(street.value, '');
  assert.deepEqual(street.events, []);
  city.value = 'Typed city';
  doc.activeElement = gift;
  assert.equal(await fill(address), true);
  assertFilled(street, address.street);
  assert.equal(city.value, 'Typed city');
  assertFilled(zip, address.postalCode);
  assertFilled(country, 'US');
  assertFilled(state, 'TX');
  assert.equal(gift.value, 'GIFT-123');
  assert.equal(otherStreet.value, '');
  assert.equal(unrelated.value, 'CAD');
  assert.equal(doc.activeElement, gift);
  for (const control of [city, gift, otherStreet, unrelated]) assert.deepEqual(control.events, []);
});

test('offers address fill only from a focused, writable address input', () => {
  const { doc, street, city, zip, gift, otherStreet, country, target } = page();
  assert.equal(target(city), null);
  for (const control of [gift, otherStreet, country]) {
    doc.activeElement = control;
    assert.equal(target(control), null);
  }
  for (const input of [street, city, zip]) {
    doc.activeElement = input;
    assert.equal(typeof target(input), 'function');
  }
  zip.readOnly = true;
  assert.equal(target(zip), null);
});

test('does not retarget when the document or a same-name input changes', async () => {
  const moved = page();
  const fillAfterNavigation = moved.target(moved.street);
  moved.context.document = page().doc;
  assert.equal(await fillAfterNavigation(address), false);
  assert.deepEqual(moved.street.events, []);

  const { form, street, city, country, target } = page();
  const fill = target(street);
  const replacement = replaceControl(form, city);
  assert.equal(await fill(address), false);
  for (const control of [street, city, country, replacement]) assert.deepEqual(control.events, []);
});

test('uses the State options updated by the Country change', async () => {
  const { street, country, state, target } = page();
  state.options = [option('', 'Select a state')];
  country.addEventListener('change', () => queueMicrotask(() => {
    state.options = [option('', 'Select a state'), option('Texas', 'Texas')];
  }));
  assert.equal(await target(street)({ country: 'United States', state: ' texas ' }), true);
  assertFilled(country, 'US');
  assertFilled(state, 'Texas');
  assert.deepEqual(street.events, []);
});

test('does not dispatch events for the selected country', async () => {
  const { street, city, country, state, target } = page();
  country.selectedIndex = 1;
  assert.equal(await target(street)(address), true);
  assert.equal(country.value, 'US');
  assert.deepEqual(country.events, []);
  assertFilled(city, address.city);
  assertFilled(state, 'TX');
});

test('stops if Country change removes another address field', async () => {
  const { form, country, street, city, state, target } = page();
  country.addEventListener('change', () => queueMicrotask(() => replaceControl(form, city)));
  assert.equal(await target(street)(address), false);
  assertFilled(country, 'US');
  for (const control of [street, city, state, form.elements[1]]) assert.deepEqual(control.events, []);
});

test('does not clear missing values or choose unavailable options', async () => {
  const { city, street, zip, country, state, target } = page();
  city.value = 'Typed city';
  state.options = [option('', 'Select a state'), option('TX', 'Texas', true)];
  const fill = target(street);
  const unusable = { city: ' ', country: 'GB', state: 'Texas', postalCode: 75201 };
  assert.equal(await fill(unusable), false);
  assert.equal(await fill({ ...unusable, street: address.street }), true);
  assertFilled(street, address.street);
  assert.equal(city.value, 'Typed city');
  assert.equal(country.value, 'CA');
  assert.equal(state.value, '');
  for (const control of [city, zip, country, state]) assert.deepEqual(control.events, []);
});
