// Installed in the top frame before page scripts. Keep the per-view token and
// native methods private: the page can call the message handler directly.
(token => {
  'use strict';
  const handler = window.webkit.messageHandlers.browserCopy;
  const publish = handler.postMessage.bind(handler);
  const apply = Reflect.apply;
  const then = Promise.prototype.then;
  const hasFocus = document.hasFocus.bind(document);
  const activation = navigator.userActivation;
  const isActive = Object.getOwnPropertyDescriptor(UserActivation.prototype, 'isActive').get;
  const userActed = () => apply(isActive, activation, []);
  // The engine reads the text that WebKit wrote, so this sends no page text.
  const publishIfFocused = () => {
    if (hasFocus()) publish(token);
  };

  const execCommand = Document.prototype.execCommand;
  Document.prototype.execCommand = function (command) {
    const name = `${command}`.toLowerCase();
    const allowed = (name === 'copy' || name === 'cut') && userActed();
    const done = apply(execCommand, this, arguments);
    if (done && allowed) publishIfFocused();
    return done;
  };

  // WebKit exposes the Clipboard API only to secure pages.
  if (!navigator.clipboard) return;
  for (const method of ['write', 'writeText']) {
    const write = Clipboard.prototype[method];
    Clipboard.prototype[method] = function () {
      const allowed = userActed();
      const result = apply(write, this, arguments);
      // Never publish a write that WebKit rejected.
      return allowed ? apply(then, result, [publishIfFocused]) : result;
    };
  }
})('__BROWSER_COPY_TOKEN__');
