(function uploadFiles(operation, allowed, target, nonce, origin, files) {
  "use strict";

  class UploadFailure extends Error {}

  const fail = (message) => {
    throw new UploadFailure(message);
  };

  // One-use bindings live only in this isolated world, keyed by the document
  // that was current at prepare time. A replaced document has no binding, so
  // a stale nonce can never attach to a field in the new document.
  if (!(globalThis.__browserUploadBindings instanceof WeakMap)) {
    globalThis.__browserUploadBindings = new WeakMap();
  }
  const bindings = globalThis.__browserUploadBindings;

  function isVisibleFileInput(element) {
    if (!(element instanceof HTMLInputElement) || element.type !== "file") return false;
    if (!element.isConnected || element.getRootNode() !== document) return false;
    const style = getComputedStyle(element);
    const rect = element.getBoundingClientRect();
    return style.display !== "none" && style.visibility !== "hidden"
      && Number(style.opacity) !== 0 && rect.width > 0 && rect.height > 0;
  }

  function isEligible(element) {
    return isVisibleFileInput(element) && !element.matches(':disabled');
  }

  function eligibleMatches() {
    let matches;
    try {
      matches = document.querySelectorAll(target);
    } catch {
      fail("invalid file input selector");
    }
    return Array.from(matches).filter(isEligible);
  }

  function formOrigin(element) {
    const form = element.form;
    if (!form) return self.origin;
    const action = typeof form.getAttribute === "function"
      ? form.getAttribute("action") : form.action;
    if (!action) return self.origin;
    try {
      return new URL(action, document.baseURI).origin;
    } catch {
      fail("file input form is invalid");
    }
  }

  function prepare() {
    if (typeof target !== "string" || target.length === 0) {
      fail("file input selector is required");
    }
    const eligible = eligibleMatches();
    if (eligible.length === 0) fail("file input not found");
    if (eligible.length !== 1) fail("file input target is not unique");
    const element = eligible[0];
    if (formOrigin(element) !== allowed) fail("file input form is cross-origin");
    const bound = {
      nonce,
      target,
      origin: allowed,
      multiple: Boolean(element.multiple),
      element,
    };
    bindings.set(document, bound);
    return JSON.stringify({ origin: bound.origin, multiple: bound.multiple });
  }

  function decodeFile(entry) {
    if (!entry || typeof entry !== "object"
      || typeof entry.name !== "string" || entry.name.length === 0
      || typeof entry.type !== "string" || typeof entry.data !== "string") {
      fail("upload files are invalid");
    }
    if (entry.data.length % 4 !== 0) {
      fail("upload file data is invalid");
    }
    let binary;
    try {
      binary = atob(entry.data);
    } catch {
      fail("upload file data is invalid");
    }
    const bytes = new Uint8Array(binary.length);
    for (let index = 0; index < binary.length; index += 1) {
      bytes[index] = binary.charCodeAt(index);
    }
    return bytes;
  }

  function attach() {
    const bound = bindings.get(document);
    if (!bound || bound.nonce !== nonce) fail("upload target is stale");
    // An attempt consumes the binding, successful or not.
    bindings.delete(document);
    if (bound.target !== target) fail("upload target is stale");
    if (bound.origin !== origin) fail("upload origin changed");
    const element = bound.element;
    if (bound.origin !== allowed || formOrigin(element) !== allowed) {
      fail("file input form is cross-origin");
    }
    // Re-resolve only to prove the bound node is still the unique eligible
    // match. A replacement node is rejected, never adopted.
    const eligible = eligibleMatches();
    if (eligible.length !== 1 || eligible[0] !== element) fail("upload target is stale");
    if (Boolean(element.multiple) !== bound.multiple) {
      fail("file input changed since prepare");
    }
    let entries;
    try {
      entries = JSON.parse(files);
    } catch {
      fail("upload files are invalid");
    }
    if (!Array.isArray(entries)) fail("upload files are invalid");
    if (element.multiple ? entries.length === 0 : entries.length !== 1) {
      fail("file count does not match file input");
    }
    const transfer = new DataTransfer();
    for (const entry of entries) {
      transfer.items.add(new File([decodeFile(entry)], entry.name, { type: entry.type }));
    }
    try {
      element.files = transfer.files;
    } catch {
      fail("failed to attach files to file input");
    }
    if (!element.files || element.files.length !== entries.length) {
      fail("failed to attach files to file input");
    }
    element.dispatchEvent(new Event("input", { bubbles: true }));
    element.dispatchEvent(new Event("change", { bubbles: true }));
    return "ok";
  }

  function run() {
    if (self.origin !== allowed || self !== top) fail("document origin changed");
    if (typeof nonce !== "string" || nonce.length === 0) fail("upload nonce is invalid");
    if (operation === "prepare") return prepare();
    if (operation === "attach") return attach();
    fail("unsupported upload operation");
  }

  try {
    return run();
  } catch (error) {
    if (error instanceof UploadFailure) return JSON.stringify({ error: error.message });
    throw error;
  }
})
