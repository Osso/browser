if (self.origin !== allowed) return { error: "document changed" };

const fail = (error) => ({ error });
const delay = (milliseconds) =>
  new Promise((resolve) => setTimeout(resolve, milliseconds));

const visible = (element) => {
  if (!element.isConnected) return false;
  const style = getComputedStyle(element);
  const rect = element.getBoundingClientRect();
  return (
    style.display !== "none" &&
    style.visibility !== "hidden" &&
    Number(style.opacity) !== 0 &&
    rect.width > 0 &&
    rect.height > 0
  );
};

if (typeof target !== "string") return fail("invalid argument");
if (operation === "eval") return JSON.stringify((0, eval)(target) ?? null);
// Resolve lazily: ops that do not need selectors (title, url, eval already
// returned above) must not fail when the injected controls script is absent
// for this document (e.g. view created before install, or its early return
// fired). Selector ops then fail with a named error, not a destructure throw.
const resolveMatches = (selector) => {
  const controls = globalThis.__browserControls;
  if (!controls?.resolve) return { error: "controls unavailable" };
  return controls.resolve(selector);
};

const uniqueTarget = (selector) => {
  const resolved = resolveMatches(selector);
  if (resolved.error) return resolved;
  if (resolved.found.length === 0) return { error: "target not found" };
  if (resolved.found.length !== 1) return { error: "ambiguous target" };
  return { element: resolved.found[0] };
};

const isDisabled = (element) =>
  Boolean(
    element.disabled ||
    element.getAttribute?.("aria-disabled") === "true" ||
    element.matches?.(":disabled"),
  );

const rectsEqual = (first, second) =>
  first.x === second.x &&
  first.y === second.y &&
  first.width === second.width &&
  first.height === second.height;

// A label passes a click to its control, but not from a link or a button in it.
const isInOwnLabel = (element, hit) =>
  hit.closest("label,a[href],button,input,select,textarea")?.control ===
  element;

// Only the top element at the point receives the click; an element lower in
// the stack is covered even though elementsFromPoint still lists it. `place`
// is the point as fractions of the size of the element.
const pointerRect = (element, rect, place) => {
  let { x, y, width, height } = rect;
  const [left, top] = [width * place[0], height * place[1]];
  let node = element;
  while (node) {
    const root = node.getRootNode();
    const hit = root.elementsFromPoint(x + left, y + top)[0];
    if (!hit) return null;
    if (!node.contains(hit) && !isInOwnLabel(node, hit)) return null;
    if (root === document) return { x, y, width, height };
    if (root.host) {
      node = root.host;
      continue;
    }
    node = root.defaultView?.frameElement;
    if (!node || node.contentDocument !== root) return null;
    const frame = node.getBoundingClientRect();
    // Offset dimensions are integer CSS pixels, even at fractional page zoom.
    if (
      Math.round(frame.width) !== node.offsetWidth ||
      Math.round(frame.height) !== node.offsetHeight
    )
      return null;
    x += frame.x + node.clientLeft;
    y += frame.y + node.clientTop;
  }
  return null;
};

const CENTRE = [0.5, 0.5];

const actionableTarget = async (selector, place = CENTRE) => {
  const resolved = uniqueTarget(selector);
  if (resolved.error) return resolved;
  let element = resolved.element;
  if (!visible(element)) return fail("not visible");
  if (isDisabled(element)) return fail("disabled");
  element.scrollIntoView({
    behavior: "instant",
    block: "center",
    inline: "center",
  });
  if (!element.isConnected) return fail("stale reference");
  const before = element.getBoundingClientRect();
  if (before.width <= 0 || before.height <= 0) return fail("not visible");
  await delay(50);
  if (!element.isConnected) return fail("stale reference");
  const current = uniqueTarget(selector);
  if (current.error || current.element !== element)
    return fail("stale reference");
  element = current.element;
  if (!visible(element)) return fail("not visible");
  if (isDisabled(element)) return fail("disabled");
  const after = element.getBoundingClientRect();
  if (!rectsEqual(before, after)) return fail("not stable");
  const rect = pointerRect(element, after, place);
  if (!rect) return fail("obstructed");
  return { element, rect };
};

const RETRYABLE_ERRORS = new Set([
  "target not found",
  "not visible",
  "disabled",
  "not stable",
  "obstructed",
]);
const RETRY_WINDOW_MS = 3000;
const RETRY_DELAY_MS = 50;
// The pointer has moved to the target before this check.
const RECHECK_WINDOW_MS = 500;

const retryTransient = async (retryWindow) => {
  const deadline = performance.now() + retryWindow;
  let result;
  do {
    result = await performAction(operation, target, value);
    if (!RETRYABLE_ERRORS.has(result.error)) return result;
    const remaining = deadline - performance.now();
    if (remaining > 0) await delay(Math.min(RETRY_DELAY_MS, remaining));
  } while (performance.now() < deadline);
  return fail(`${operation} timed out: ${result.error}`);
};

// The message arrives after the pointerup, mouseup and click handlers and the
// default action. Unlike a timer, it is not throttled in a background tab.
const pointerRelease = (element) =>
  new Promise((resolve) => {
    const { port1, port2 } = new MessageChannel();
    port1.onmessage = () => resolve();
    element.ownerDocument.defaultView.addEventListener(
      "pointerup",
      () => port2.postMessage(null),
      { capture: true, once: true },
    );
  });

const isPointerAction = (operation) =>
  operation === "click" || operation === "hover";

const performAction = async (operation, target, value) => {
  const place =
    isPointerAction(operation) && value ? JSON.parse(value) : CENTRE;
  const result = await actionableTarget(target, place);
  if (result.error) return result;
  const el = result.element;
  if (operation === "click") {
    globalThis.__browserPointerReleased = pointerRelease(el);
    return result.rect;
  }
  if (operation === "hover") return result.rect;
  if (operation === "select") {
    if (el.localName !== "select") return fail("invalid argument");
    const option = [...el.options].find((item) => item.value === value);
    if (!option) return fail("target not found");
    if (option.matches(":disabled")) return fail("disabled");
    el.selectedIndex = option.index;
    for (const event of ["input", "change"])
      el.dispatchEvent(new Event(event, { bubbles: true }));
    return "ok";
  }
  if (!el.matches("input[type=checkbox],input[type=radio]"))
    return fail("invalid argument");
  const checked = value === "true";
  if (el.checked !== checked) el.click();
  return el.checked === checked ? "ok" : fail("invalid argument");
};

const textInputTypes = new Set([
  "",
  "text",
  "search",
  "tel",
  "url",
  "email",
  "password",
  "number",
]);

const editableTarget = (selector) => {
  const resolved = uniqueTarget(selector);
  if (resolved.error) return resolved;
  const element = resolved.element;
  const editable =
    (element.isContentEditable === true &&
      element.getAttribute?.("contenteditable") !== "false" &&
      element.getAttribute?.("aria-readonly") !== "true") ||
    element.localName === "textarea" ||
    (element.localName === "input" &&
      textInputTypes.has((element.type || "").toLowerCase()));
  if (!editable) return { error: "not editable" };
  if (isDisabled(element)) return { error: "disabled" };
  const readonly =
    element.readOnly === true ||
    element.hasAttribute?.("readonly") === true ||
    (element.getAttribute?.("readonly") !== null &&
      element.getAttribute?.("readonly") !== undefined);
  if (readonly) return { error: "not editable" };
  if (!visible(element)) return { error: "not visible" };
  return { element };
};

const isSecretInput = (element) =>
  element.localName === "input" &&
  (element.type === "password" ||
    element.matches('[autocomplete~="one-time-code" i]') ||
    (self.origin === "https://github.com" &&
      (element.id === "app_totp" || element.name === "sudo_app_otp")));

// Copies go to a document without a window: images do not load there and the
// page's custom elements do not run.
const inertCopy = (element) =>
  document.implementation.createHTMLDocument("").importNode(element, true);

const secretInputs = (root) =>
  [...root.querySelectorAll("input, template")].flatMap((element) => {
    if (element.localName === "template")
      return secretInputs(element.content);
    return isSecretInput(element) ? [element] : [];
  });

const htmlWithoutSecrets = (element) => {
  const copy = inertCopy(element);
  const secrets = secretInputs(copy.content ?? copy);
  // The copy's document has no scripting, which changes how <noscript> reads.
  if (secrets.length === 0) return element.innerHTML;
  for (const input of secrets) input.removeAttribute("value");
  return copy.innerHTML;
};

const readValue = (element) => {
  if (!element.matches("input, textarea, select"))
    return fail("invalid argument");
  return isSecretInput(element) ? fail("denied") : element.value;
};

const readAttribute = (element, name) => {
  if (isSecretInput(element) && name.toLowerCase() === "value")
    return fail("denied");
  return JSON.stringify(element.getAttribute(name));
};

const HTML_NUMBER = /^-?(\d+(\.\d+)?|\.\d+)(e[-+]?\d+)?$/i;

const fillRange = (element, value) => {
  if (isDisabled(element)) return fail("disabled");
  if (!visible(element)) return fail("not visible");
  // A slider moves any value to its nearest step, so try the value on a copy.
  const copy = inertCopy(element);
  copy.value = value;
  if (!HTML_NUMBER.test(value) || Number(copy.value) !== Number(value))
    return fail("invalid argument");
  element.focus();
  element.value = value;
  for (const event of ["input", "change"])
    element.dispatchEvent(new Event(event, { bubbles: true }));
  return true;
};

switch (operation) {
  case "value":
  case "attr":
  case "html": {
    const resolved = uniqueTarget(target);
    if (resolved.error) return resolved;
    if (operation === "value") return readValue(resolved.element);
    if (operation === "attr") return readAttribute(resolved.element, value);
    return htmlWithoutSecrets(resolved.element);
  }
  case "url":
    return location.href;
  case "title":
    return document.title;
  case "count": {
    const resolved = resolveMatches(target);
    if (resolved.error) return resolved;
    return String(resolved.found.length);
  }
  case "text": {
    if (target === null || target === undefined || target === "") {
      return document.body?.innerText || "";
    }
    const resolved = resolveMatches(target);
    if (resolved.error) return resolved;
    return resolved.found[0]?.innerText || "";
  }
  case "wait_state": {
    if (
      typeof target !== "string" ||
      !["attached", "visible", "ready", "text", "url", "load"].includes(value)
    ) {
      return fail("invalid argument");
    }
    switch (value) {
      case "load": {
        if (target !== "interactive" && target !== "complete")
          return fail("invalid argument");
        if (target === "complete")
          return String(document.readyState === "complete");
        return String(
          document.readyState === "interactive" ||
            document.readyState === "complete",
        );
      }
      case "url": {
        if (target.length === 0) return fail("invalid argument");
        return String(location.href.includes(target));
      }
      case "text": {
        if (target.length === 0) return fail("invalid argument");
        return String((document.body?.innerText || "").includes(target));
      }
      case "attached":
      case "visible": {
        const resolved = resolveMatches(target);
        if (resolved.error) return resolved;
        return String(
          value === "visible"
            ? resolved.found.some(visible)
            : resolved.found.some((element) => element.isConnected),
        );
      }
      case "ready": {
        const resolved = resolveMatches(target);
        if (resolved.error) return resolved;
        const actionable = await actionableTarget(target);
        return String(!actionable.error);
      }
      default:
        return fail("invalid argument");
    }
  }
  case "scroll": {
    const [x, y] = JSON.parse(value);
    const resolved = target ? uniqueTarget(target) : { element: window };
    if (resolved.error) return resolved;
    resolved.element.scrollBy({ left: x, top: y, behavior: "instant" });
    return "ok";
  }
  case "select":
  case "check":
  case "hover":
  case "click":
    return retryTransient(
      isPointerAction(operation) && value ? RECHECK_WINDOW_MS : RETRY_WINDOW_MS,
    );
  case "snapshot": {
    const controls = globalThis.__browserControls;
    if (!controls?.snapshot) return fail("controls unavailable");
    const { diff, baseline } = JSON.parse(value);
    return controls.snapshot(target || null, diff, baseline);
  }
  case "fill":
  case "type": {
    if (typeof value !== "string") return fail("invalid argument");
    if (operation === "fill") {
      const { element } = uniqueTarget(target);
      if (element?.matches("input[type=range]"))
        return fillRange(element, value);
    }
    const resolved = editableTarget(target);
    if (resolved.error) return resolved;
    const element = resolved.element;
    element.focus();
    const property =
      element.isContentEditable === true ? "textContent" : "value";
    const old = element[property];
    const wanted = operation === "type" ? old + value : value;
    element[property] = wanted;
    element.dispatchEvent(new Event("input", { bubbles: true }));
    if (wanted !== old && element[property] === old)
      return fail("the page restored the old value");
    return true;
  }
  default:
    return fail("invalid argument");
}
