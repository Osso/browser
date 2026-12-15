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
const { resolve: resolveMatches } = globalThis.__browserControls;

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

// Only the top element at the centre receives the click; an element lower in
// the stack is covered even though elementsFromPoint still lists it.
const pointerRect = (element, rect) => {
  let { x, y, width, height } = rect;
  let node = element;
  while (node) {
    const root = node.getRootNode();
    const hit = root.elementsFromPoint(x + width / 2, y + height / 2)[0];
    if (!hit || !node.contains(hit)) return null;
    if (root === document) return { x, y, width, height };
    if (root.host) {
      node = root.host;
      continue;
    }
    node = root.defaultView?.frameElement;
    if (!node || node.contentDocument !== root) return null;
    const frame = node.getBoundingClientRect();
    if (frame.width !== node.offsetWidth || frame.height !== node.offsetHeight)
      return null;
    x += frame.x + node.clientLeft;
    y += frame.y + node.clientTop;
  }
  return null;
};

const actionableTarget = async (selector) => {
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
  const rect = pointerRect(element, after);
  if (!rect) return fail("obstructed");
  return { element, rect };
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

switch (operation) {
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
    const element = resolved.element;
    const position = () =>
      target
        ? [element.scrollLeft, element.scrollTop]
        : [window.scrollX, window.scrollY];
    const [left, top] = position();
    element.scrollBy({ left: x, top: y, behavior: "instant" });
    const [nextLeft, nextTop] = position();
    if (left === nextLeft && top === nextTop) return fail("unavailable");
    // Unmapped WPE views change offsets but defer native scroll events until
    // presentation. Notify the page without bringing a background tab forward.
    if (!mapped) {
      const receiver = target ? element : document;
      receiver.dispatchEvent(new Event("scroll", { bubbles: !target }));
    }
    return "ok";
  }
  case "select":
  case "check": {
    const result = await actionableTarget(target);
    if (result.error) return result;
    const el = result.element;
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
  }
  case "hover":
  case "click": {
    const actionable = await actionableTarget(target);
    if (actionable.error) return actionable;
    const { x, y, width, height } = actionable.rect;
    return { x, y, width, height };
  }
  case "snapshot":
    return globalThis.__browserControls.snapshot(
      target || null,
      value === "true",
    );
  case "fill":
  case "type": {
    if (typeof value !== "string") return fail("invalid argument");
    const resolved = editableTarget(target);
    if (resolved.error) return resolved;
    const element = resolved.element;
    element.focus();
    if (element.isContentEditable === true) {
      element.textContent =
        operation === "type" ? element.textContent + value : value;
    } else {
      element.value = operation === "type" ? element.value + value : value;
    }
    element.dispatchEvent(new Event("input", { bubbles: true }));
    return true;
  }
  default:
    return fail("invalid argument");
}
