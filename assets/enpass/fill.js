(function fillLogin(origin, documentId, username, password, inline, requestId, preflight) {
  "use strict";
  requestId ??= null;

  function isExposedInViewport(input) {
    const rect = input.getBoundingClientRect();
    const left = Math.max(0, rect.left);
    const top = Math.max(0, rect.top);
    const right = Math.min(innerWidth, rect.right);
    const bottom = Math.min(innerHeight, rect.bottom);
    if (left >= right || top >= bottom) return false;

    const x = (left + right) / 2;
    const y = (top + bottom) / 2;
    let hit = document.elementFromPoint(x, y);
    while (hit?.shadowRoot && hit !== input) {
      const inner = hit.shadowRoot.elementFromPoint(x, y);
      if (inner === hit) break;
      hit = inner;
    }
    const hitLabel = hit?.localName === "label" && hit.control === input;
    return input.contains(hit) || hitLabel;
  }

  function canFill(input) {
    if (input.readOnly || input.matches(":disabled")) return false;
    const style = getComputedStyle(input);
    if (style.display === "none" || style.visibility !== "visible") return false;
    for (let node = input; node; node = node.assignedSlot ?? node.parentElement ?? node.getRootNode().host) {
      if (!(Number(getComputedStyle(node).opacity) > 0)) return false;
    }
    return isExposedInViewport(input) || (requestId !== null && isExposedAfterScroll(input));
  }

  // Nobody scrolls the page for an agent. A cookie notice can cover the field, or the window can be too small.
  function isExposedAfterScroll(input) {
    input.scrollIntoView({ block: "center", inline: "nearest", behavior: "instant" });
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
  if (self.origin !== origin) return false;
  if (globalThis.__enpassRoot?.__enpassDocument !== documentId) return false;
  const inputs = Array.from(document.querySelectorAll("input"));
  function isEligiblePassword(input) {
    return input.type === "password" && canFill(input);
  }

  let agentField = null;
  if (requestId !== null) {
    const passwords = inputs.filter(isEligiblePassword);
    // The first step of a login can ask only for the username.
    const candidates = passwords.length ? passwords
      : inputs.filter((input) => input.type !== "password" && globalThis.__enpassIsLoginField?.(input) && canFill(input));
    agentField = candidates.length === 1 ? candidates[0] : null;
    // Store actual nodes, not selectors or IDs that another node could reuse.
    const identityField = agentField && precedingUsername(inputs, agentField);
    if (preflight) {
      globalThis.__enpassAgentTarget = agentField && {
        requestId, field: agentField, username: identityField,
      };
      if (!agentField) return candidates.length ? "several_login_fields" : "no_login_field";
      return agentField.type === "password" ? "password" : "username";
    }
    const target = globalThis.__enpassAgentTarget;
    if (target?.requestId !== requestId) return false;
    globalThis.__enpassAgentTarget = null;
    if (!agentField || !agentField.isConnected || !document.contains(agentField)
        || agentField !== target.field || identityField !== target.username) return false;
  }

  const automatic = inline === "automatic";
  const pair = automatic ? globalThis.__enpassAutomaticPair?.() : inline && globalThis.__enpassPair;
  function selectedField() {
    if (automatic) return pair?.password;
    if (requestId !== null) return agentField;
    if (inline) return globalThis.__enpassFillTarget;
    return inputs.find(isEligiblePassword);
  }
  const field = selectedField();
  if (!field) return false;
  if (inline && !automatic && (!field.isConnected || field.getRootNode({ composed: true }) !== document
      || field.type !== globalThis.__enpassFillTargetType || !canFill(field))) return false;

  const usernameOnly = (inline || requestId !== null) && (field.type === "email" || field.type === "text");
  if (usernameOnly && password !== null) return false;
  // A saved login can have no password. Then a selection fills only the username.
  const identityOnly = password === null && !automatic && requestId === null;
  if (!usernameOnly && (field.type !== "password" || !(identityOnly || typeof password === "string"))) return false;
  const passwordField = usernameOnly ? null : field;
  const formInputs = inline && passwordField?.form ? Array.from(passwordField.form.elements)
    .filter((element) => element instanceof HTMLInputElement) : inputs;
  const usernameField = usernameOnly ? field : precedingUsername(formInputs, field);
  if (pair && (pair.identity !== usernameField || pair.password !== passwordField
      || pair.form !== passwordField.form || !usernameField.isConnected)) return false;
  if (identityOnly && !usernameField) return false;
  const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
  // Controlled forms can restore the other field after each input event.
  for (const [input, value] of [[usernameField, username], [passwordField, password]]) {
    if (!input || value === null) continue;
    if (!input.isConnected || !canFill(input)) return false;
    if (input === passwordField && (input.type !== "password" || (pair && input.form !== pair.form))) return false;
    if (automatic && input.value) return false;
    setValue.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
    input.dispatchEvent(new Event("change", { bubbles: true }));
  }
  if (automatic && !formInputs.includes(document.activeElement)) passwordField.focus();
  return true;
})