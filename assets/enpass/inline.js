// Isolated-world Enpass login affordance, in the top document and in frames whose ancestors all share its origin.
"use strict";

{
  const doc = document;
  const parsedOrigin = self.origin === "null" ? null : new URL(self.origin);
  const eligibleOrigin = parsedOrigin !== null && (parsedOrigin.protocol === "https:"
    || (parsedOrigin.protocol === "http:" && parsedOrigin.hostname === "localhost"));
  // The bridge sets the top document's window, or null in a frame with a foreign ancestor.
  const root = globalThis.__enpassRoot;
  if (root && eligibleOrigin) {
    const nativeEnpass = globalThis.webkit?.messageHandlers?.enpass;
    const postMessage = nativeEnpass?.postMessage?.bind(nativeEnpass);
    if (postMessage) {
      let host = null;
      let button = null;
      // The focused field. It can still be invisible, for example during a fade-in.
      let markedInput = null;
      let markedLabel = "";
      let visible = false;
      const iconSize = 24;
      const rightInset = 8;

      function autocompleteTokens(input) {
        return (input.getAttribute("autocomplete") ?? input.autocomplete).trim().toLowerCase().split(/\s+/);
      }

      function labelText(label) {
        return [label?.ariaLabel, label?.alt, label?.textContent].filter(Boolean).join(" ");
      }

      function isGitHubAuthenticator(input) {
        return self.origin === "https://github.com" && input.getAttribute("type") === "text"
          && input.name === "sudo_app_otp" && input.id === "app_totp"
          && input.getAttribute("autocomplete") === "off" && input.getAttribute("inputmode") === "numeric";
      }

      function isCodeField(input, delegated = false) {
        if (!(input instanceof HTMLInputElement) || !["text", "tel", "number", "password"].includes(input.type)) return false;
        if (!autocompleteTokens(input).includes("one-time-code") && !(delegated && isGitHubAuthenticator(input))) return false;
        const labels = Array.from(input.labels ?? [], labelText);
        const references = input.getAttribute("aria-labelledby")?.trim().split(/\s+/);
        const name = references?.map((id) => labelText(input.getRootNode().getElementById(id))).join(" ");
        const hints = [input.name, input.id, input.placeholder, input.getAttribute("aria-label"), name, ...labels];
        return !hints.some((hint) => /(?:backup|recovery)[\s_-]*code/i.test(hint));
      }
      globalThis.__enpassIsCodeField = isCodeField;

      function isLoginField(input) {
        if (!(input instanceof HTMLInputElement) || input.type === "hidden") return false;
        const autocomplete = autocompleteTokens(input);
        if (autocomplete.includes("one-time-code")) return false;
        if (input.type === "password") return true;
        if (input.type !== "text" && input.type !== "email") return false;
        const identity = `${input.name} ${input.id} ${input.getAttribute("aria-label") ?? ""} ${input.placeholder ?? ""}`.toLowerCase();
        if (/search|otp|one.?time|verification.?code|auth.?code|pin/.test(identity)) return false;
        return input.type === "email" || autocomplete.includes("username") || autocomplete.at(-1) === "webauthn"
          || /user.?name|e-?mail|login|account/.test(identity);
      }
      globalThis.__enpassIsLoginField = isLoginField;

      function composedParent(node) {
        return node.assignedSlot ?? node.parentElement ?? node.getRootNode().host;
      }

      function visibleFieldRect(input) {
        if (!input.isConnected || input.disabled || input.readOnly) return null;
        for (let node = input; node; node = composedParent(node)) {
          const style = getComputedStyle(node);
          if (style.display === "none" || style.visibility !== "visible" || Number(style.opacity) <= 0) return null;
        }
        const rect = input.getBoundingClientRect();
        const visible = rect.width > 0 && rect.height > 0 && rect.right > 0 && rect.bottom > 0
          && rect.left < innerWidth && rect.top < innerHeight;
        return visible ? rect : null;
      }

      function exposed(input) {
        const rect = visibleFieldRect(input);
        if (!rect || input.matches(":disabled")) return false;
        const x = (Math.max(0, rect.left) + Math.min(innerWidth, rect.right)) / 2;
        const y = (Math.max(0, rect.top) + Math.min(innerHeight, rect.bottom)) / 2;
        const hit = input.getRootNode().elementFromPoint(x, y);
        return hit === input || (hit?.localName === "label" && hit.control === input);
      }

      function loginPair(form) {
        if (!form) return null;
        const fields = Array.from(form.elements).filter(input => isLoginField(input) && exposed(input));
        if (fields.length !== 2) return null;
        const [identity, password] = fields;
        if (identity.type === "password" || password.type !== "password") return null;
        if (autocompleteTokens(password).includes("new-password")) return null;
        return { identity, password, form };
      }

      function emptyLoginPair() {
        if (doc.visibilityState !== "visible" || !doc.hasFocus()) return null;
        const passwords = Array.from(doc.querySelectorAll('input[type="password" i]')).filter(exposed);
        if (passwords.length !== 1) return null;
        const pair = loginPair(passwords[0].form);
        if (!pair || pair.identity.value || pair.password.value) return null;
        if (new URL(pair.form.action, doc.baseURI).origin !== self.origin) return null;
        return pair;
      }

      function watchForLogin() {
        let requested = false;
        const observer = new MutationObserver(consider);
        function consider() {
          if (requested) return;
          const pair = emptyLoginPair();
          if (!pair) return;
          requested = true;
          observer.disconnect();
          globalThis.__enpassAutomaticPair = () => {
            const current = emptyLoginPair();
            return current?.identity === pair.identity && current.password === pair.password
              && current.form === pair.form ? pair : null;
          };
          postMessage({
            type: "auto_fill", document_id: globalThis.__enpassDocument, document_origin: self.origin,
          });
        }
        observer.observe(doc, { subtree: true, childList: true, attributes: true,
          attributeFilter: ["type", "hidden", "disabled", "readonly", "autocomplete"] });
        addEventListener("focus", consider, true);
        doc.addEventListener("visibilitychange", consider);
        consider();
      }

      globalThis.__enpassReady?.then(() => {
        if (!globalThis.__enpassAutomatic) return;
        if (doc.readyState === "loading") doc.addEventListener("DOMContentLoaded", watchForLogin, { once: true });
        else watchForLogin();
      });

      function capturePickerTarget(input) {
        globalThis.__enpassAutomaticPair = null;
        const pair = input.type === "password" ? null : loginPair(input.form);
        const combined = pair?.identity === input;
        globalThis.__enpassFillTarget = combined ? pair.password : input;
        globalThis.__enpassFillTargetType = globalThis.__enpassFillTarget.type;
        globalThis.__enpassPair = combined ? pair : null;
        root.__enpassInlineFill = globalThis.__enpassFill;
        return globalThis.__enpassFillTargetType !== "password";
      }

      // Use the Enpass GUI's E and violet dot. Build SVG nodes directly so the
      // icon does not require a remote image, a data URL, or an HTML parser.
      function appIcon() {
        function svgNode(name, attributes) {
          const node = doc.createElementNS("http://www.w3.org/2000/svg", name);
          for (const [key, value] of Object.entries(attributes)) node.setAttribute(key, value);
          return node;
        }
        const svg = svgNode("svg", { viewBox: "0 0 64 64", "aria-hidden": "true" });
        svg.append(
          svgNode("rect", { width: 64, height: 64, rx: 14, fill: "#0a0a0c" }),
          svgNode("path", { d: "M22 20h20v6H28.5v5H40v6H28.5v5H42v6H22z", fill: "#ededef" }),
          svgNode("circle", { cx: 46, cy: 44, r: 4, fill: "#5e6ad2" }),
        );
        return svg;
      }

      function addressTarget(input) {
        if (!globalThis.__enpassDesktop || doc.visibilityState !== "visible") return null;
        return globalThis.__enpassAddressTarget(input);
      }

      // The native side places the picker in the coordinates of the top document.
      function boundsInTopDocument({ left, top, right, bottom }) {
        let x = 0;
        let y = 0;
        for (let view = globalThis; view !== root; view = view.parent) {
          const frame = view.frameElement;
          const rect = frame.getBoundingClientRect();
          const style = view.parent.getComputedStyle(frame);
          x += rect.left + frame.clientLeft + parseFloat(style.paddingLeft);
          y += rect.top + frame.clientTop + parseFloat(style.paddingTop);
        }
        return { left: left + x, top: top + y, right: right + x, bottom: bottom + y };
      }

      function createButton() {
        if (host || !doc.documentElement) return Boolean(host);
        host = doc.createElement("span");
        const shadow = host.attachShadow({ mode: "closed" });
        button = doc.createElement("button");
        const style = doc.createElement("style");
        style.textContent = `
          :host { all: initial; position: fixed; z-index: 2147483647; pointer-events: none; }
          button { all: initial; box-sizing: border-box; width: ${iconSize}px; height: ${iconSize}px;
            display: grid; place-items: center; border: 1px solid #68717d; border-radius: 4px;
            background: #fff; color: #202833; box-shadow: 0 1px 4px #0008;
            cursor: pointer; pointer-events: auto; }
          button:hover, button:focus-visible { background: #e8edf3; outline: 2px solid #475569; }
          svg { display: block; width: 18px; height: 18px; }
        `;
        button.type = "button";
        button.append(appIcon());
        shadow.append(style, button);
        button.addEventListener("pointerdown", (event) => event.preventDefault());
        button.addEventListener("click", (event) => {
          if (!event.isTrusted || !visible || !markedInput) return;
          const rect = visibleFieldRect(markedInput);
          if (!rect) return;
          const fieldBounds = boundsInTopDocument(rect);
          const fill = addressTarget(markedInput);
          if (fill) {
            const request = crypto.randomUUID();
            globalThis.__enpassFillAddress = { request, fill };
            postMessage({
              type: "open_logins", address_request: request, username_only: false,
              field_bounds: fieldBounds,
              document_id: globalThis.__enpassDocument,
              document_origin: self.origin,
            });
            return;
          }
          const code = root.__enpassDesktop && isCodeField(markedInput);
          if (!code && !isLoginField(markedInput)) return;
          const usernameOnly = capturePickerTarget(markedInput);
          postMessage({
            type: "open_logins",
            document_id: root.__enpassDocument,
            document_origin: self.origin,
            field_bounds: fieldBounds,
            username_only: !code && usernameOnly,
            ...(code ? { one_time_code: true } : {}),
            // Only the top document can have a conditional passkey request.
            webauthn: !code && root === globalThis && autocompleteTokens(markedInput).at(-1) === "webauthn",
          });
        });
        return true;
      }

      function hide() {
        visible = false;
        if (host) {
          if (host.matches(":popover-open")) host.hidePopover();
          host.style.display = "none";
        }
      }

      function adaptButtonToInput(input) {
        const background = getComputedStyle(input).backgroundColor;
        const channels = background.match(/[\d.]+/g)?.map(Number);
        if (!channels || channels.length < 3) return;
        const [red, green, blue] = channels.slice(0, 3).map((channel) => channel / 255);
        const luminance = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
        button.style.background = luminance < 0.35 ? "#f8fafc" : "#263238";
        button.style.color = luminance < 0.35 ? "#17212b" : "#ffffff";
      }

      function mountButton(input) {
        // A document-level overlay is inert behind a modal dialog.
        let dialog = input;
        while (dialog && !dialog.matches("dialog:modal")) dialog = composedParent(dialog);
        const container = dialog ?? doc.documentElement;
        if (host.parentElement !== container) container.append(host);
        if (dialog) {
          host.popover = "manual";
          host.style.margin = "0";
          host.style.right = "auto";
          host.style.bottom = "auto";
          if (!host.matches(":popover-open")) host.showPopover();
        } else {
          host.removeAttribute("popover");
        }
      }

      function position() {
        const rect = markedInput && visibleFieldRect(markedInput);
        if (!rect || !createButton()) {
          hide();
          return;
        }
        mountButton(markedInput);
        adaptButtonToInput(markedInput);
        button.setAttribute("aria-label", markedLabel);
        host.style.left = `${Math.max(0, Math.min(innerWidth - iconSize, rect.right - iconSize - rightInset))}px`;
        host.style.top = `${Math.max(0, Math.min(innerHeight - iconSize, rect.top + (rect.height - iconSize) / 2))}px`;
        host.style.display = "block";
        visible = true;
      }

      // Focus changes within one component need not reach the document.
      const observedRoots = new WeakSet();
      function onFocus(event) {
        const path = event.composedPath();
        for (const node of path) {
          if (node instanceof ShadowRoot && !observedRoots.has(node)) {
            observedRoots.add(node);
            node.addEventListener("focusin", onFocus, true);
            node.addEventListener("focusout", onBlur, true);
          }
        }
        const target = path[0];
        if (target === host && markedInput) {
          position();
          return;
        }
        const address = addressTarget(target);
        const code = root.__enpassDesktop && isCodeField(target);
        markedInput = address || code || isLoginField(target) ? target : null;
        markedLabel = address ? "Fill address from Enpass" : "Open Enpass logins";
        if (code) markedLabel = "Fill one-time code from Enpass";
        position();
      }

      function onBlur(event) {
        const target = event.composedPath()[0];
        if (target !== markedInput && target !== host) return;
        queueMicrotask(() => {
          let active = doc.activeElement;
          while (active?.shadowRoot?.activeElement) active = active.shadowRoot.activeElement;
          if (active !== markedInput && active !== host) {
            markedInput = null;
            hide();
          }
        });
      }

      // The native side sees only top-level navigations, not a removed or navigated frame.
      function cancelFrameLogin() {
        if (root.__enpassInlineFill !== globalThis.__enpassFill) return;
        root.__enpassInlineFill = null;
        postMessage({ type: "cancel_inline_login", document_id: root.__enpassDocument });
      }

      if (root !== globalThis) addEventListener("pagehide", cancelFrameLogin);
      doc.addEventListener("focusin", onFocus, true);
      doc.addEventListener("focusout", onBlur, true);
      addEventListener("scroll", position, true);
      addEventListener("resize", position);
      // These can show or move the focused field without a new focus.
      for (const name of ["animationend", "transitionend", "pointerdown"]) {
        doc.addEventListener(name, position, true);
      }
    }
  }
}
