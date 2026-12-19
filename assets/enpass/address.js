// Isolated-world helper for manual address fill.
"use strict";

{
  const doc = document;
  const textKeys = new Map([
    ["address_line1", "street"],
    ["city", "city"],
    ["zipcode", "postalCode"],
  ]);
  // Country can change the options on the original State select.
  const fillOrder = ["country", "state", ...textKeys.values()];
  const selectKeys = new Set(["country", "state"]);
  const setInputValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
  const setSelectIndex = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "selectedIndex").set;

  function normalize(text) {
    return text.trim().toLowerCase();
  }

  function readButtonLabel(button) {
    const nativeLabel = Array.from(button.labels, label => label.textContent).join(" ").trim();
    if (nativeLabel) return nativeLabel;
    const labelIds = button.getAttribute("aria-labelledby")?.trim();
    const referencedLabel = labelIds?.split(/\s+/).map(id => doc.getElementById(id)?.textContent).join(" ");
    return referencedLabel?.trim() || button.getAttribute("aria-label")?.trim() || button.textContent;
  }

  function readAddressKey(control) {
    if (control instanceof HTMLInputElement && control.type === "text") return textKeys.get(control.name);
    if (!(control instanceof HTMLSelectElement)) return undefined;
    if (control.name || control.multiple) return undefined;
    const button = control.previousElementSibling;
    if (!button?.matches('button[role="combobox"]')) return undefined;
    const label = normalize(readButtonLabel(button)).replace(/\s*\*$/, "");
    return selectKeys.has(label) ? label : undefined;
  }

  function findAddressControls(form) {
    const controls = new Map();
    for (const control of form.elements) {
      if (!form.contains(control)) continue;
      const key = readAddressKey(control);
      if (!key) continue;
      if (controls.has(key)) return null;
      controls.set(key, control);
    }
    const hasTextFields = [...textKeys.values()].every(key => controls.has(key));
    return hasTextFields ? controls : null;
  }

  function findOptionIndex(select, value) {
    const match = normalize(value);
    const options = Array.from(select.options);
    const canSelect = option => !option.matches(":disabled");
    const byValue = options.findIndex(option => canSelect(option) && normalize(option.value) === match);
    if (byValue !== -1) return byValue;
    return options.findIndex(option => canSelect(option) && normalize(option.text) === match);
  }

  function isWritable(control) {
    return !control.readOnly && !control.matches(":disabled");
  }

  function writeAddressValue(control, value) {
    if (!isWritable(control)) return false;
    if (control instanceof HTMLSelectElement) {
      const index = findOptionIndex(control, value);
      if (index === -1 || index === control.selectedIndex) return false;
      setSelectIndex.call(control, index);
      return true;
    }
    if (control.value) return false;
    setInputValue.call(control, value);
    return true;
  }

  function hasOriginalControls(form, controls) {
    const isOriginalDocument = document === doc && form.ownerDocument === doc;
    if (!isOriginalDocument || !form.isConnected) return false;
    return [...controls.values()].every(control => control.form === form && form.contains(control));
  }

  function readAddressValues(address, controls) {
    const keys = fillOrder.filter(key => controls.has(key));
    return keys.map(key => [key, address[key]])
      .filter(([, value]) => typeof value === "string" && value.trim());
  }

  async function fillAddress(form, controls, address) {
    if (address === null || typeof address !== "object") return false;
    const matchesOriginalKeys = [...controls].every(([key, control]) => readAddressKey(control) === key);
    if (!matchesOriginalKeys || !hasOriginalControls(form, controls)) return false;
    let filled = false;
    for (const [key, value] of readAddressValues(address, controls)) {
      const control = controls.get(key);
      if (readAddressKey(control) !== key || !hasOriginalControls(form, controls)) return false;
      if (!writeAddressValue(control, value)) continue;
      control.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
      if (!hasOriginalControls(form, controls)) return false;
      control.dispatchEvent(new Event("change", { bubbles: true }));
      filled = true;
      if (key === "country") await Promise.resolve();
    }
    return filled && hasOriginalControls(form, controls);
  }

  globalThis.__enpassAddressTarget = function addressTarget(input) {
    if (doc.activeElement !== input || !(input instanceof HTMLInputElement)) return null;
    const form = input.form;
    if (!form?.isConnected || form.ownerDocument !== doc || !isWritable(input)) return null;
    const controls = findAddressControls(form);
    if (controls?.get(readAddressKey(input)) !== input) return null;
    return fillAddress.bind(null, form, controls);
  };
}
