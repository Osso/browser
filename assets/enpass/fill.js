(function fillLogin(origin, documentId, username, password) {
  "use strict";

  function isExposedInViewport(input) {
    const rect = input.getBoundingClientRect();
    const left = Math.max(0, rect.left);
    const top = Math.max(0, rect.top);
    const right = Math.min(innerWidth, rect.right);
    const bottom = Math.min(innerHeight, rect.bottom);
    if (left >= right || top >= bottom) return false;

    const hit = document.elementFromPoint((left + right) / 2, (top + bottom) / 2);
    const hitLabel = hit?.localName === "label" && hit.control === input;
    return input.contains(hit) || hitLabel;
  }

  function canFill(input) {
    if (input.readOnly || input.matches(":disabled")) return false;
    const style = getComputedStyle(input);
    if (style.display === "none" || style.visibility !== "visible") return false;
    for (let node = input; node; node = node.parentElement) {
      if (!(Number(getComputedStyle(node).opacity) > 0)) return false;
    }
    return isExposedInViewport(input);
  }

  function precedingUsername(inputs, passwordField) {
    const form = passwordField.form;
    if (!form) return null;
    const preceding = inputs.slice(0, inputs.indexOf(passwordField));
    return preceding.findLast((input) => {
      const usernameType = input.type === "text" || input.type === "email";
      return input.form === form && usernameType && canFill(input);
    });
  }

  // Check again in WebKit: navigation can start after the engine schedules this.
  if (self !== top || self.origin !== origin) return false;
  if (globalThis.__enpassDocument !== documentId) return false;
  const inputs = Array.from(document.querySelectorAll("input"));
  const passwordField = inputs.find((input) => input.type === "password" && canFill(input));
  if (!passwordField) return false;

  const usernameField = precedingUsername(inputs, passwordField);
  const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
  if (usernameField) setValue.call(usernameField, username);
  setValue.call(passwordField, password);
  for (const input of [usernameField, passwordField]) {
    if (!input) continue;
    input.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
    input.dispatchEvent(new Event("change", { bubbles: true }));
  }
  return true;
})