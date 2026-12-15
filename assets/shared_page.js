if (self.origin !== allowed) return { error: "document changed" };

const fail = (error) => ({ error });
const delay = (milliseconds) =>
  new Promise((resolve) => setTimeout(resolve, milliseconds));

const visible = (element) => {
  if (!(element instanceof Element) || !element.isConnected) return false;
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

const label = (element) =>
  (
    element.getAttribute("aria-label") ||
    element.innerText ||
    element.getAttribute("title") ||
    ""
  )
    .trim()
    .replace(/\s+/g, " ")
    .slice(0, 500);

const cssSelector = (element) => {
  if (element.id) {
    const selector = `#${CSS.escape(element.id)}`;
    if (document.querySelectorAll(selector).length === 1) return selector;
  }
  const parts = [];
  for (
    let current = element;
    current && current.nodeType === Node.ELEMENT_NODE;
    current = current.parentElement
  ) {
    if (current === document.documentElement) {
      parts.unshift("html");
      break;
    }
    const siblings = [...(current.parentElement?.children || [])].filter(
      (sibling) => sibling.localName === current.localName,
    );
    parts.unshift(
      `${current.localName}:nth-of-type(${siblings.indexOf(current) + 1})`,
    );
  }
  return parts.join(" > ");
};

const resolveMatches = (selector) => {
  if (typeof selector !== "string" || selector.length === 0) {
    return { error: "invalid argument" };
  }
  try {
    return { found: [...document.querySelectorAll(selector)] };
  } catch {
    return { error: "invalid selector" };
  }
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

// Only the top element at the centre receives the click; an element lower in
// the stack is covered even though elementsFromPoint still lists it.
const hitTest = (element, rect) => {
  const top = document.elementsFromPoint?.(
    rect.x + rect.width / 2,
    rect.y + rect.height / 2,
  )?.[0];
  return top === element || element.contains?.(top) === true;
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
  if (!hitTest(element, after)) return fail("obstructed");
  return { element, rect: after };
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
  case "eval": {
    if (typeof target !== "string") return fail("invalid argument");
    const result = (0, eval)(target);
    return JSON.stringify(result ?? null);
  }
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
  case "click": {
    const actionable = await actionableTarget(target);
    if (actionable.error) return actionable;
    const { x, y, width, height } = actionable.rect;
    return { x, y, width, height };
  }
  case "snapshot": {
    const controls = [
      ...document.querySelectorAll(
        "a[href], button, input[type=button], input[type=submit], [role=button], [role=link]",
      ),
    ].filter((element) => visible(element) && label(element));
    return JSON.stringify(
      controls.map((element) => ({
        label: label(element),
        role:
          element.getAttribute("role") ||
          (element.matches("a[href]") ? "link" : "button"),
        selector: cssSelector(element),
        disabled: Boolean(
          element.disabled || element.getAttribute("aria-disabled") === "true",
        ),
      })),
    );
  }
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
