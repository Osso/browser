(function attachFiles(allowed, target, files) {
  "use strict";

  class UploadFailure extends Error {}

  const fail = (message) => {
    throw new UploadFailure(message);
  };

  function isVisibleFileInput(element) {
    if (!(element instanceof HTMLInputElement) || element.type !== "file")
      return false;
    if (!element.isConnected || element.getRootNode() !== document)
      return false;
    const style = getComputedStyle(element);
    const rect = element.getBoundingClientRect();
    return (
      style.display !== "none" &&
      style.visibility !== "hidden" &&
      Number(style.opacity) !== 0 &&
      rect.width > 0 &&
      rect.height > 0
    );
  }

  function isEligible(element) {
    return isVisibleFileInput(element) && !element.matches(":disabled");
  }

  function findInput() {
    if (typeof target !== "string" || target.length === 0) {
      fail("file input selector is required");
    }
    let matches;
    try {
      matches = document.querySelectorAll(target);
    } catch {
      fail("invalid file input selector");
    }
    const eligible = Array.from(matches).filter(isEligible);
    if (eligible.length === 0) fail("file input not found");
    if (eligible.length !== 1) fail("file input target is not unique");
    return eligible[0];
  }

  function formOrigin(element) {
    const form = element.form;
    if (!form) return self.origin;
    const action = form.getAttribute("action");
    if (!action) return self.origin;
    try {
      return new URL(action, document.baseURI).origin;
    } catch {
      fail("file input form is invalid");
    }
  }

  function decodeFile(entry) {
    if (
      !entry ||
      typeof entry !== "object" ||
      typeof entry.name !== "string" ||
      entry.name.length === 0 ||
      typeof entry.type !== "string" ||
      typeof entry.data !== "string"
    ) {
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

  function parseFiles() {
    let entries;
    try {
      entries = JSON.parse(files);
    } catch {
      fail("upload files are invalid");
    }
    if (!Array.isArray(entries)) fail("upload files are invalid");
    return entries;
  }

  function attach() {
    if (self.origin !== allowed || self !== top)
      fail("document origin changed");
    const element = findInput();
    if (formOrigin(element) !== allowed)
      fail("file input form is cross-origin");
    const entries = parseFiles();
    if (element.multiple ? entries.length === 0 : entries.length !== 1) {
      fail("file count does not match file input");
    }
    const transfer = new DataTransfer();
    for (const entry of entries) {
      transfer.items.add(
        new File([decodeFile(entry)], entry.name, { type: entry.type }),
      );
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

  try {
    return attach();
  } catch (error) {
    if (error instanceof UploadFailure)
      return JSON.stringify({ error: error.message });
    throw error;
  }
})
