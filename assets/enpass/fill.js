(function fillLogin(origin, documentId, username, password, inline, requestId, preflight, secondStep) {
  "use strict";
  requestId ??= null;
  secondStep ??= false;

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

  function declaresCode(input) {
    // Exclude the token even on types that cannot receive a code.
    return isCodeField(input) || input.matches('[autocomplete~="one-time-code" i]');
  }

  function isCodeField(input) {
    return globalThis.__enpassIsCodeField?.(input, requestId !== null && secondStep);
  }

  function precedingUsername(inputs, passwordField) {
    const form = passwordField.form;
    if (!form) return null;
    const preceding = inputs.slice(0, inputs.indexOf(passwordField));
    return preceding.findLast((input) => {
      const usernameType = input.type === "text" || input.type === "email";
      return input.form === form && usernameType && !declaresCode(input) && canFill(input);
    });
  }

  function isEligiblePassword(input) {
    return input.type === "password" && !declaresCode(input) && canFill(input);
  }

  function findLoginCandidates(inputs) {
    const passwords = inputs.filter(isEligiblePassword);
    if (passwords.length) return passwords;
    // The first step of a login can ask only for the username.
    return inputs.filter((input) => {
      const loginField = globalThis.__enpassIsLoginField?.(input);
      return loginField && input.type !== "password" && !declaresCode(input) && canFill(input);
    });
  }

  function preflightStatus(field, count) {
    if (secondStep) {
      if (field) return "code";
      return count ? "several_code_fields" : "no_code_field";
    }
    if (!field) return count ? "several_login_fields" : "no_login_field";
    return field.type === "password" ? "password" : "username";
  }

  function selectAgentField(inputs) {
    const candidates = secondStep ? inputs.filter((input) => isCodeField(input) && canFill(input))
      : findLoginCandidates(inputs);
    const field = candidates.length === 1 ? candidates[0] : null;
    const identity = field && !secondStep ? precedingUsername(inputs, field) : null;
    if (preflight) {
      // Store actual nodes, not selectors or IDs that another node could reuse.
      globalThis.__enpassAgentTarget = field && {
        requestId, document, documentId, secondStep, field, type: field.type, username: identity,
      };
      return preflightStatus(field, candidates.length);
    }
    const target = globalThis.__enpassAgentTarget;
    if (target?.requestId !== requestId) return false;
    globalThis.__enpassAgentTarget = null;
    if (target.secondStep !== secondStep) return false;
    if (target.document !== document || target.documentId !== documentId) return false;
    if (!field || !field.isConnected || !document.contains(field)) return false;
    if (field !== target.field || field.type !== target.type || identity !== target.username) return false;
    return field;
  }

  function isCurrentInlineTarget(field) {
    if (!field.isConnected || field.getRootNode({ composed: true }) !== document) return false;
    return field.type === globalThis.__enpassFillTargetType && canFill(field);
  }

  function writeField(input, value) {
    const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
    setValue.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
    input.dispatchEvent(new Event("change", { bubbles: true }));
  }

  function fillCode(field) {
    if (typeof password !== "string" || !/^[0-9]+$/.test(password)) return false;
    if (!canFill(field) || !isCodeField(field)) return false;
    writeField(field, password);
    return true;
  }

  // Check again in WebKit: navigation can start after the engine schedules this.
  if (self.origin !== origin) return false;
  if (globalThis.__enpassRoot?.__enpassDocument !== documentId) return false;
  const hasRequest = requestId !== null;
  const automatic = inline === "automatic";
  if (secondStep) {
    if (username !== null || automatic) return false;
    if (hasRequest && inline) return false;
    if (!hasRequest && (!inline || preflight)) return false;
  }

  const inputs = Array.from(document.querySelectorAll("input"));
  const agentField = hasRequest ? selectAgentField(inputs) : null;
  if (hasRequest && (preflight || !agentField)) return agentField;

  const pair = automatic ? globalThis.__enpassAutomaticPair?.() : inline && globalThis.__enpassPair;
  function selectedField() {
    if (automatic) return pair?.password;
    if (hasRequest) return agentField;
    if (inline) return globalThis.__enpassFillTarget;
    return inputs.find(isEligiblePassword);
  }
  const field = selectedField();
  if (!field) return false;
  if (inline && !automatic && !isCurrentInlineTarget(field)) return false;
  if (secondStep) return fillCode(field);
  if (declaresCode(field)) return false;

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
  // Controlled forms can change the next field after each input event.
  for (const [input, value] of [[usernameField, username], [passwordField, password]]) {
    if (!input || value === null) continue;
    if (!input.isConnected || !canFill(input) || declaresCode(input)) return false;
    if (input === passwordField && (input.type !== "password" || (pair && input.form !== pair.form))) return false;
    if (automatic && input.value) return false;
    writeField(input, value);
  }
  if (automatic && !formInputs.includes(document.activeElement)) passwordField.focus();
  return true;
})