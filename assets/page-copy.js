// Installed in the top frame before page scripts. Keep the per-view prefix and
// native methods private: the page can call the message handler directly.
(prefix => {
  'use strict';
  const clipboard = navigator.clipboard;
  if (!clipboard?.writeText) return;
  const handler = window.webkit.messageHandlers.browserCopy;
  const publish = handler.postMessage.bind(handler);
  const write = Clipboard.prototype.writeText;
  const apply = Reflect.apply;
  const then = Promise.prototype.then;
  const hasFocus = document.hasFocus.bind(document);
  const phase = Object.getOwnPropertyDescriptor(Event.prototype, 'eventPhase').get;
  let click;
  window.addEventListener('click', event => {
    if (event.isTrusted) click = event;
  }, true);

  Clipboard.prototype.writeText = function writeText(text) {
    const result = apply(write, this, arguments);
    if (this !== clipboard || typeof text !== 'string' || !click || !apply(phase, click, [])) {
      return result;
    }
    // Never publish a rejected WebKit write or read the display-wide pasteboard.
    return apply(then, result, [() => {
      if (hasFocus()) publish(prefix + text);
    }]);
  };
})('__BROWSER_COPY_PREFIX__');
