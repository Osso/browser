(function fillLogin(origin, documentId, username, password) {
  "use strict";

  function canFill(input) {
    if (input.readOnly || input.matches(":disabled")) return false;
    if (!input.getClientRects().length) return false;
    if (getComputedStyle(input).visibility !== "visible") return false;
    for (let node = input; node; node = node.parentElement) {
      if (getComputedStyle(node).opacity === "0") return false;
    }
    return true;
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