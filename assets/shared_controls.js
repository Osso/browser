(() => {
  "use strict";
  // Document-start, top frame only. Persistent isolated world: a new document
  // gets a fresh closure, so refs from a previous document are stale here.
  if (self !== top || globalThis.__browserControls) return;
  const err = (error) => ({ error });
  const clean = (t) =>
    String(t ?? "")
      .replace(/\s+/g, " ")
      .trim();
  const REF = /^@d[0-9a-z]+\.\d+$/;
  const prefix =
    "@d" + crypto.getRandomValues(new BigUint64Array(1))[0].toString(36);
  let refSeq = 0;
  // Opaque refs bind to the exact live node: stable across reorder, never
  // recycled, stale once the node is replaced or its document is gone.
  const byRef = new Map(),
    refOfNode = new WeakMap();
  const released = new FinalizationRegistry((ref) => byRef.delete(ref));
  const refFor = (el) => {
    let ref = refOfNode.get(el);
    if (!ref) {
      ref = `${prefix}.${++refSeq}`;
      byRef.set(ref, new WeakRef(el));
      refOfNode.set(el, ref);
      released.register(el, ref);
    }
    return ref;
  };
  // Ownership: climb frameElement.contentDocument up to this top document.
  const reachesTop = (el) => {
    if (!el?.isConnected) return false;
    let doc = el.ownerDocument;
    while (doc !== document) {
      const frame = doc.defaultView?.frameElement;
      if (!frame?.isConnected || frame.contentDocument !== doc) return false;
      doc = frame.ownerDocument;
    }
    return true;
  };
  const lookupRef = (ref) => {
    const el = byRef.get(ref)?.deref?.();
    return el && reachesTop(el) ? el : null;
  };
  const kids = (node) => Array.from(node.children);
  function eachElement(root, visit) {
    if (root.nodeType === 1) {
      visit(root);
      if (root.shadowRoot) eachElement(root.shadowRoot, visit);
      if (root.localName === "iframe" && root.contentDocument)
        eachElement(root.contentDocument, visit);
    }
    for (const child of root.children) eachElement(child, visit);
  }
  // Editable values never contribute text (label or context).
  const isBearing = (el) => {
    const tag = el.localName;
    if (tag === "textarea" || tag === "select") return true;
    if (tag === "input")
      return !["button", "submit", "reset", "image"].includes(
        (el.type || "").toLowerCase(),
      );
    if (el.isContentEditable) return true;
    const role = (el.getAttribute?.("role") || "")
      .trim()
      .split(/\s+/)[0]
      ?.toLowerCase();
    return role === "textbox" || role === "searchbox";
  };
  const textOf = (node, exclude) => {
    if (!node || node.nodeType === 3) return node?.data || "";
    if (node.nodeType !== 1 || node === exclude || isBearing(node)) return "";
    const tag = node.localName;
    if (["script", "style", "noscript"].includes(tag)) return "";
    if (tag === "input" && (node.type || "").toLowerCase() === "image")
      return clean(node.getAttribute("alt"));
    if (tag === "br") return " ";
    let out = "";
    for (const child of Array.from(node.childNodes ?? []))
      out += textOf(child, exclude);
    return out;
  };
  const rootOf = (el) => el.getRootNode();
  const byId = (root, id) => {
    const el = root.getElementById(id);
    for (let current = el; current; current = current.parentElement) {
      if (current.localName === "option" || isBearing(current)) return null;
    }
    return el;
  };
  const roleOf = (el) => {
    const explicit = (el.getAttribute?.("role") || "")
      .trim()
      .split(/\s+/)[0]
      ?.toLowerCase();
    if (
      explicit &&
      /^(button|link|textbox|searchbox|checkbox|radio|switch|combobox|listbox|slider|spinbutton|tab|menuitem|menuitemcheckbox|menuitemradio|treeitem|option)$/.test(
        explicit,
      )
    )
      return explicit;
    const tag = el.localName;
    if (tag === "a" || tag === "area")
      return el.hasAttribute?.("href") ? "link" : null;
    if (tag === "button" || tag === "summary") return "button";
    if (tag === "textarea") return "textbox";
    if (tag === "select")
      return el.multiple || (el.size || 1) > 1 ? "listbox" : "combobox";
    if (tag === "option") return "option";
    if (tag === "input") {
      const type = (el.type || "text").toLowerCase();
      if (type === "hidden") return null;
      if (["button", "submit", "reset", "image", "file"].includes(type))
        return "button";
      if (type === "checkbox") return "checkbox";
      if (type === "radio") return "radio";
      if (type === "range") return "slider";
      if (type === "number") return "spinbutton";
      if (type === "search") return "searchbox";
      return "textbox";
    }
    return el.isContentEditable ? "textbox" : null;
  };
  const isInteractive = (el) =>
    !["option", "optgroup"].includes(el.localName) && roleOf(el) !== null;
  const labelOf = (el) => {
    const namedBy = el.getAttribute?.("aria-labelledby");
    if (namedBy) {
      const root = rootOf(el);
      const text = namedBy
        .split(/\s+/)
        .filter(Boolean)
        .map((id) => clean(textOf(byId(root, id))))
        .filter(Boolean)
        .join(" ");
      if (text) return text.slice(0, 500);
    }
    const ariaLabel = clean(el.getAttribute?.("aria-label"));
    if (ariaLabel) return ariaLabel.slice(0, 500);
    const root = rootOf(el),
      labels = [],
      seen = new Set();
    const addLabel = (lab) => {
      if (lab && !seen.has(lab)) {
        seen.add(lab);
        const text = clean(textOf(lab, el));
        if (text) labels.push(text);
      }
    };
    if (el.id)
      for (const lab of Array.from(root?.querySelectorAll?.("label") ?? []))
        if (lab.getAttribute?.("for") === el.id) addLabel(lab);
    addLabel(el.closest?.("label") ?? null);
    if (labels.length) return labels.join(" ").slice(0, 500);
    if (el.localName === "input") {
      const type = (el.type || "").toLowerCase();
      if (type === "image" && clean(el.getAttribute("alt")))
        return clean(el.getAttribute("alt")).slice(0, 500);
      if (["button", "submit", "reset"].includes(type) && clean(el.value))
        return clean(el.value).slice(0, 500);
    }
    const text = clean(textOf(el));
    if (text) return text.slice(0, 500);
    return clean(
      el.getAttribute("title") ||
        el.getAttribute("placeholder") ||
        el.getAttribute("aria-placeholder"),
    ).slice(0, 500);
  };
  const isVisible = (el) => {
    const rect = el.getBoundingClientRect();
    if (!el.isConnected || !rect.width || !rect.height) return false;
    const frame = el.ownerDocument.defaultView.frameElement;
    if (frame && !isVisible(frame)) return false;
    for (let node = el; node; node = node.parentElement) {
      const style = node.ownerDocument.defaultView.getComputedStyle(node);
      if (
        style.display === "none" ||
        style.visibility !== "visible" ||
        Number(style.opacity) === 0
      )
        return false;
    }
    return true;
  };
  const boundaryOf = (el) => {
    const parts = [];
    let node = el;
    for (let g = 0; node && g++ < 16;) {
      const root = rootOf(node);
      if (!root || root === document) break;
      if (root.host) {
        const host = root.host;
        parts.push(`in ${host.id ? `#${host.id}` : host.localName}`);
        node = host;
        continue;
      }
      const frame = root.defaultView?.frameElement;
      if (!frame) break;
      const title = clean(frame.getAttribute?.("title")),
        name = clean(frame.getAttribute?.("name"));
      parts.push(
        `in ${title ? `frame "${title}"` : name ? `frame "${name}"` : frame.id ? `frame #${frame.id}` : "frame"}`,
      );
      node = frame;
    }
    return parts.reverse().join(" · ");
  };
  const contextOf = (el) => {
    const parts = [],
      boundary = boundaryOf(el);
    if (boundary) parts.push(boundary);
    const row = el.closest?.("tr, li");
    if (row) {
      let text = "";
      if (row.localName === "tr") {
        for (const cell of kids(row)) {
          text = clean(textOf(cell, el));
          if (text) break;
        }
      } else text = clean(textOf(row, el));
      if (text) parts.push(text.slice(0, 120));
    }
    return parts.length ? parts.join(" · ") : null;
  };
  const rowFor = (el, idCounts) => {
    const row = { ref: refFor(el), role: roleOf(el), label: labelOf(el) };
    const context = contextOf(el);
    if (context) row.context = context;
    if (el.disabled === true || el.getAttribute?.("aria-disabled") === "true")
      row.disabled = true;
    if (
      el.readOnly === true ||
      el.hasAttribute?.("readonly") ||
      el.getAttribute?.("aria-readonly") === "true"
    )
      row.readonly = true;
    const ariaChecked = el.getAttribute?.("aria-checked");
    if (ariaChecked)
      row.checked = ariaChecked === "mixed" ? "mixed" : ariaChecked === "true";
    else if (
      el.localName === "input" &&
      (el.type === "checkbox" || el.type === "radio")
    )
      row.checked = el.indeterminate ? "mixed" : Boolean(el.checked);
    if (el.localName === "select") {
      const captions = Array.from(el.selectedOptions ?? [])
        .map((o) => clean(textOf(o)))
        .filter(Boolean);
      if (captions.length) row.selected = captions.join(", ").slice(0, 500);
    } else if (el.getAttribute?.("aria-selected"))
      row.selected = el.getAttribute("aria-selected") === "true";
    if (el.id && idCounts.get(el.id) === 1)
      row.selector = `#${CSS.escape(el.id)}`;
    return row;
  };
  const collect = (scopeEl) => {
    const idCounts = new Map();
    eachElement(document, (el) => {
      if (el.id) idCounts.set(el.id, (idCounts.get(el.id) ?? 0) + 1);
    });
    const rows = [];
    eachElement(scopeEl ?? document, (el) => {
      if (!isInteractive(el) || !isVisible(el)) return;
      const row = rowFor(el, idCounts);
      rows.push(row);
    });
    return rows;
  };
  const findAll = (predicate) => {
    const found = [];
    eachElement(document, (el) => {
      if (predicate(el)) found.push(el);
    });
    return found;
  };
  const resolve = (selector) => {
    if (typeof selector !== "string" || !selector.trim())
      return err("invalid argument");
    if (selector.startsWith("@")) {
      if (!REF.test(selector)) return err("invalid selector");
      const el = lookupRef(selector);
      return el ? { found: [el] } : err("stale reference");
    }
    if (selector.trimStart().startsWith("role=")) {
      const match =
        /^role=([A-Za-z][A-Za-z0-9_-]*)(?:\[name=([\s\S]*)\])?$/.exec(
          selector.trim(),
        );
      if (!match) return err("invalid selector");
      const name =
        match[2] === undefined ? null : clean(match[2]).toLowerCase();
      return {
        found: findAll(
          (el) =>
            roleOf(el) === match[1].toLowerCase() &&
            (name === null || labelOf(el).toLowerCase() === name),
        ),
      };
    }
    try {
      document.querySelectorAll(selector);
    } catch {
      return err("invalid selector");
    }
    try {
      return { found: findAll((el) => el.matches?.(selector) === true) };
    } catch {
      return err("invalid selector");
    }
  };
  const baselines = new WeakMap();
  // A search passes `keep` false, so that the next diff still starts at the user's snapshot.
  const snapshot = (scope, diff, keep = true) => {
    if (diff !== undefined && typeof diff !== "boolean")
      return err("invalid argument");
    let scopeEl = null;
    if (scope !== null && scope !== undefined) {
      if (typeof scope !== "string" || !scope.trim())
        return err("invalid argument");
      const resolved = resolve(scope);
      if (resolved.error)
        return err(
          resolved.error === "invalid selector"
            ? "invalid argument"
            : resolved.error,
        );
      if (resolved.found.length === 0) return err("target not found");
      if (resolved.found.length > 1) return err("ambiguous target");
      scopeEl = resolved.found[0];
    }
    const key = scopeEl ?? document;
    const previous = diff ? baselines.get(key) : undefined;
    if (diff && !previous) return err("invalid argument");
    const rows = collect(scopeEl);
    if (keep) baselines.set(key, rows);
    if (previous === undefined) return JSON.stringify(rows);
    const beforeByRef = new Map(previous.map((row) => [row.ref, row])),
      currentRefs = new Set(rows.map((row) => row.ref)),
      out = [];
    for (const row of rows) {
      const before = beforeByRef.get(row.ref);
      if (!before) out.push({ ...row, change: "+" });
      else if (JSON.stringify(before) !== JSON.stringify(row))
        out.push({ ...row, change: "~" });
    }
    for (const row of previous)
      if (!currentRefs.has(row.ref)) out.push({ ...row, change: "-" });
    return JSON.stringify(out);
  };
  function box(el) {
    let { x, y, width, height } = el.getBoundingClientRect();
    let doc = el.ownerDocument;
    while (doc !== document) {
      const frame = doc.defaultView.frameElement;
      const rect = frame.getBoundingClientRect();
      x += rect.left + frame.clientLeft;
      y += rect.top + frame.clientTop;
      doc = frame.ownerDocument;
    }
    return { x, y, width, height, ref: refFor(el) };
  }
  function layout(target) {
    const viewport = { width: innerWidth, height: innerHeight };
    if (target !== null) {
      const result = resolve(target);
      if (result.error) return result;
      if (!result.found.length) return err("target not found");
      if (result.found.length !== 1) return err("ambiguous target");
      const el = result.found[0];
      if (!isVisible(el)) return err("not visible");
      return { ...viewport, boxes: [box(el)] };
    }
    const boxes = [];
    eachElement(document, (el) => {
      if (isInteractive(el) && isVisible(el)) boxes.push(box(el));
    });
    return { ...viewport, boxes };
  }
  Object.defineProperty(globalThis, "__browserControls", {
    value: Object.freeze({ resolve, snapshot, layout }),
  });
})();
