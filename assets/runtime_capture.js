(function () {
  "use strict";

  var MAX_ENTRIES = 128;
  var MAX_TEXT = 1024;
  var MAX_LOCATION = 1024;
  var CONSOLE_METHODS = ["log", "debug", "info", "warn", "error", "trace", "assert"];

  if (typeof self !== "undefined" && typeof top !== "undefined" && self !== top) return;
  if (typeof globalThis.__browserRuntime === "function") return;

  var consoleEntries = [];
  var exceptionEntries = [];

  function truncate(value) {
    var text = String(value);
    return text.length > MAX_TEXT ? text.slice(0, MAX_TEXT) : text;
  }

  function sanitizeLocation(value) {
    if (typeof value !== "string" || value.length === 0) return undefined;
    var path = value;
    var query = path.indexOf("?");
    if (query !== -1) path = path.slice(0, query);
    var fragment = path.indexOf("#");
    if (fragment !== -1) path = path.slice(0, fragment);
    var schemeEnd = path.indexOf("://");
    if (schemeEnd !== -1) {
      var authorityStart = schemeEnd + 3;
      var authorityEnd = path.indexOf("/", authorityStart);
      if (authorityEnd === -1) authorityEnd = path.length;
      var authority = path.slice(authorityStart, authorityEnd);
      var at = authority.lastIndexOf("@");
      if (at !== -1) {
        path = path.slice(0, authorityStart) + authority.slice(at + 1) + path.slice(authorityEnd);
      }
    }
    if (path.length === 0) return undefined;
    return path.length > MAX_LOCATION ? path.slice(0, MAX_LOCATION) : path;
  }

  function parseStack(stack, skipCaptureFrames) {
    var empty = { url: undefined, lineNumber: undefined, columnNumber: undefined };
    if (typeof stack !== "string" || stack.length === 0) return empty;
    var lines = stack.split("\n");
    var captureUrl;
    for (var i = 0; i < lines.length; i += 1) {
      var line = lines[i];
      var match = /^(.*?)@(\S+):(\d+):(\d+)\s*$/.exec(line.trim());
      var url;
      var lineText;
      var columnText;
      if (match) {
        url = match[2];
        lineText = match[3];
        columnText = match[4];
      } else if ((match = /^\s*at\s+.*?\((.+):(\d+):(\d+)\)\s*$/.exec(line))) {
        url = match[1];
        lineText = match[2];
        columnText = match[3];
      } else if ((match = /^\s*at\s+(\S+):(\d+):(\d+)\s*$/.exec(line))) {
        url = match[1];
        lineText = match[2];
        columnText = match[3];
      } else {
        continue;
      }
      url = sanitizeLocation(url);
      if (skipCaptureFrames) {
        if (captureUrl === undefined) captureUrl = url;
        if (url === captureUrl) continue;
      }
      var lineNumber = Number(lineText);
      var columnNumber = Number(columnText);
      if (!Number.isInteger(lineNumber) || lineNumber <= 0) lineNumber = undefined;
      if (!Number.isInteger(columnNumber) || columnNumber <= 0) columnNumber = undefined;
      return { url: url, lineNumber: lineNumber, columnNumber: columnNumber };
    }
    return empty;
  }

  function locationFromStack(stack) {
    try {
      return parseStack(stack);
    } catch {
      return { url: undefined, lineNumber: undefined, columnNumber: undefined };
    }
  }

  function currentLocation() {
    try {
      return parseStack(new Error().stack, true);
    } catch {
      return { url: undefined, lineNumber: undefined, columnNumber: undefined };
    }
  }

  function formatValue(value, depth) {
    if (value === null) return "null";
    if (value === undefined) return "undefined";
    var kind = typeof value;
    if (kind === "string") return depth === 0 ? value : JSON.stringify(value);
    if (kind === "number" || kind === "boolean" || kind === "bigint") return String(value);
    if (kind === "symbol") return "[Symbol]";
    if (kind === "function") return "[Function]";
    if (depth > 0) return Array.isArray(value) ? "[Array]" : "[Object]";
    try {
      if (value instanceof Error) return value.name + ": " + value.message;
    } catch {
      return "[Error]";
    }
    try {
      if (Array.isArray(value)) return "[Array " + value.length + "]";
    } catch {
      return "[Array]";
    }
    return "[Object]";
  }

  function formatArgs(args) {
    if (args.length === 0) return "";
    var first = args[0];
    if (typeof first !== "string") {
      var parts = [];
      for (var i = 0; i < args.length; i += 1) parts.push(formatValue(args[i], 0));
      return parts.join(" ");
    }
    var used = 0;
    var text = first.replace(/%[sdifFoOc%]/g, function (placeholder) {
      if (placeholder === "%%") return "%";
      if (used + 1 >= args.length) return placeholder;
      var value = args[used + 1];
      used += 1;
      switch (placeholder) {
        case "%s": return formatValue(value, 0);
        case "%d":
        case "%i": return String(Number(value));
        case "%f": return String(parseFloat(value));
        case "%o":
        case "%O": return formatValue(value, 0);
        case "%c": return "";
        default: return placeholder;
      }
    });
    var rest = [];
    for (var j = used + 1; j < args.length; j += 1) rest.push(formatValue(args[j], 0));
    return rest.length ? text + " " + rest.join(" ") : text;
  }

  function readString(source, key) {
    try {
      var value = source[key];
      return typeof value === "string" ? value : undefined;
    } catch {
      return undefined;
    }
  }

  function readNumber(source, key) {
    try {
      var value = source[key];
      return typeof value === "number" && Number.isFinite(value) && value > 0
        ? Math.floor(value)
        : undefined;
    } catch {
      return undefined;
    }
  }

  function pushEntry(entries, entry) {
    entries.push(entry);
    if (entries.length > MAX_ENTRIES) entries.splice(0, entries.length - MAX_ENTRIES);
  }

  function withLocation(entry, location) {
    if (location.url !== undefined) entry.url = location.url;
    if (location.lineNumber !== undefined) entry.lineNumber = location.lineNumber;
    if (location.columnNumber !== undefined) entry.columnNumber = location.columnNumber;
    return entry;
  }

  function recordConsole(type, args) {
    if (type === "assert" && args.length > 0 && args[0]) return;
    try {
      var text = type === "assert" ? formatArgs(args.slice(1)) : formatArgs(args);
      var location = currentLocation();
      var entry = { type: type, text: truncate(text) };
      pushEntry(consoleEntries, withLocation(entry, location));
    } catch {
      // Capture must never break page code.
    }
  }

  for (var m = 0; m < CONSOLE_METHODS.length; m += 1) {
    var method = CONSOLE_METHODS[m];
    try {
      var originalFn = console[method];
      if (typeof originalFn !== "function") continue;
      (function (name, original) {
        console[name] = function () {
          var args = Array.prototype.slice.call(arguments);
          recordConsole(name, args);
          return original.apply(console, args);
        };
      })(method, originalFn);
    } catch {
      // A read-only console method stays unwrapped.
    }
  }

  function recordException(message, url, lineNumber, columnNumber) {
    try {
      var entry = { message: truncate(message) };
      var location = {
        url: sanitizeLocation(url),
        lineNumber: lineNumber,
        columnNumber: columnNumber,
      };
      pushEntry(exceptionEntries, withLocation(entry, location));
    } catch {
      // Capture must never break page code.
    }
  }

  function onError(event) {
    try {
      var message = readString(event, "message");
      if (message === undefined) {
        var error = event.error;
        message = typeof error === "string" ? error : "Uncaught";
        if (typeof message !== "string") message = "Uncaught";
      }
      var url = readString(event, "filename");
      recordException(message, url, readNumber(event, "lineno"), readNumber(event, "colno"));
    } catch {
      // Capture must never break page code.
    }
  }

  function onUnhandledRejection(event) {
    try {
      var reason = event.reason;
      var message;
      if (typeof reason === "string") {
        message = reason;
      } else if (reason instanceof Error) {
        try {
          message = reason.name + ": " + reason.message;
        } catch {
          message = "Uncaught";
        }
        var location = locationFromStack(readString(reason, "stack"));
        recordException(message, location.url, location.lineNumber, location.columnNumber);
        return;
      } else if (reason !== null && typeof reason === "object") {
        var name = readString(reason, "name");
        var detail = readString(reason, "message");
        if (name !== undefined && detail !== undefined) {
          var errorLocation = locationFromStack(readString(reason, "stack"));
          recordException(name + ": " + detail, errorLocation.url, errorLocation.lineNumber, errorLocation.columnNumber);
          return;
        }
        message = "Uncaught (in promise)";
      } else {
        message = "Uncaught (in promise)";
      }
      recordException(message, undefined, undefined, undefined);
    } catch {
      // Capture must never break page code.
    }
  }

  if (typeof addEventListener === "function") {
    addEventListener("error", onError);
    addEventListener("unhandledrejection", onUnhandledRejection);
  } else if (typeof globalThis.addEventListener === "function") {
    globalThis.addEventListener("error", onError);
    globalThis.addEventListener("unhandledrejection", onUnhandledRejection);
  }

  globalThis.__browserRuntime = function (kind) {
    try {
      if (kind === "console") {
        return consoleEntries.map(function (entry) {
          var copy = { type: entry.type, text: entry.text };
          if (entry.url !== undefined) copy.url = entry.url;
          if (entry.lineNumber !== undefined) copy.lineNumber = entry.lineNumber;
          if (entry.columnNumber !== undefined) copy.columnNumber = entry.columnNumber;
          return copy;
        });
      }
      if (kind === "exceptions") {
        return exceptionEntries.map(function (entry) {
          var copy = { message: entry.message };
          if (entry.url !== undefined) copy.url = entry.url;
          if (entry.lineNumber !== undefined) copy.lineNumber = entry.lineNumber;
          if (entry.columnNumber !== undefined) copy.columnNumber = entry.columnNumber;
          return copy;
        });
      }
    } catch {
      return [];
    }
    return [];
  };
})();
