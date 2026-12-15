(() => {
  'use strict';
  if (self !== top || globalThis.__browserRuntime) return;

  const limit = 128;
  const events = { console: [], exceptions: [] };
  const methods = ['log', 'debug', 'info', 'warn', 'error', 'trace', 'assert'];
  const truncate = text => text.slice(0, 1024);

  function location(url, line, column) {
    const result = {};
    if (url) {
      const path = url.split(/[?#]/, 1)[0].replace(/^(https?:\/\/)[^/]*@/i, '$1');
      result.url = truncate(path);
    }
    if (Number.isInteger(line) && line > 0) result.lineNumber = line;
    if (Number.isInteger(column) && column > 0) result.columnNumber = column;
    return result;
  }

  function stackLocation(stack, skip) {
    if (typeof stack !== 'string') return {};
    const frames = stack.split('\n').map(line =>
      /(?:@|\(|at )([^\s()]+):(\d+):(\d+)\)?$/.exec(line)).filter(Boolean);
    const caller = frames.find(frame => !skip || frame[1] !== frames[0][1]);
    return caller ? location(caller[1], Number(caller[2]), Number(caller[3])) : {};
  }

  function record(kind, entry) {
    const rows = events[kind];
    if (rows.length === limit) rows.shift();
    rows.push(entry);
  }

  function describe(value) {
    if (value === null) return 'null';
    switch (typeof value) {
      case 'symbol': return '[Symbol]';
      case 'function': return '[Function]';
      case 'object': return Array.isArray(value) ? '[Array]' : '[Object]';
      default: return String(value);
    }
  }

  function format(args) {
    const values = args.map(describe);
    if (typeof args[0] !== 'string') return values.join(' ');
    let index = 1;
    const text = values[0].replace(/%[sdifoOc%]/g, token => {
      if (token === '%%') return '%';
      if (index === values.length) return token;
      const value = values[index++];
      return token === '%c' ? '' : value;
    });
    return [text, ...values.slice(index)].join(' ');
  }

  for (const type of methods) {
    const original = console[type];
    if (typeof original !== 'function') continue;
    console[type] = function (...args) {
      const result = original.apply(this, args);
      if (type === 'assert' && args.shift()) return result;
      try {
        record('console', { type, text: truncate(format(args)), ...stackLocation(new Error().stack, true) });
      } catch {
        // A revoked proxy can throw even on Array.isArray. Never retry a console call.
        record('console', { type, text: '[unavailable]' });
      }
      return result;
    };
  }

  addEventListener('error', event => {
    const message = typeof event.message === 'string' ? event.message : 'Uncaught';
    record('exceptions', { message: truncate(message), ...location(event.filename, event.lineno, event.colno) });
  });

  addEventListener('unhandledrejection', ({ reason }) => {
    const entry = { message: 'Uncaught (in promise)' };
    if (typeof reason === 'string') entry.message = truncate(reason);
    if (reason instanceof Error) {
      entry.message = truncate(`${reason.name}: ${reason.message}`);
      Object.assign(entry, stackLocation(reason.stack, false));
    }
    record('exceptions', entry);
  });

  Object.defineProperty(globalThis, '__browserRuntime', {
    value: kind => (kind === 'console' || kind === 'exceptions')
      ? events[kind].map(row => ({ ...row })) : [],
  });
})();
