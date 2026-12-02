// Top-frame, isolated-world Enpass login affordance.
"use strict";

{
  const doc = document;
  const parsedOrigin = self.origin === "null" ? null : new URL(self.origin);
  const eligibleOrigin = parsedOrigin !== null && (parsedOrigin.protocol === "https:"
    || (parsedOrigin.protocol === "http:" && parsedOrigin.hostname === "localhost"));
  if (self === top && eligibleOrigin) {
    const nativeEnpass = globalThis.webkit?.messageHandlers?.enpass;
    const postMessage = nativeEnpass?.postMessage?.bind(nativeEnpass);
    if (postMessage) {
      let host = null;
      let button = null;
      let markedInput = null;
      let visible = false;

      function isLoginField(input) {
        if (!(input instanceof HTMLInputElement) || input.type === "hidden") return false;
        const autocomplete = input.autocomplete.toLowerCase().split(/\s+/);
        if (autocomplete.includes("one-time-code")) return false;
        if (input.type === "password") return true;
        if (input.type !== "text" && input.type !== "email") return false;
        const identity = `${input.name} ${input.id} ${input.getAttribute("aria-label") ?? ""} ${input.placeholder ?? ""}`.toLowerCase();
        if (/search|otp|one.?time|verification.?code|auth.?code|pin/.test(identity)) return false;
        return input.type === "email" || autocomplete.includes("username")
          || /user.?name|e-?mail|login|account/.test(identity);
      }

      function visibleAndEnabled(input) {
        if (!input.isConnected || input.disabled || input.readOnly) return false;
        for (let node = input; node; node = node.parentElement) {
          const style = getComputedStyle(node);
          if (style.display === "none" || style.visibility !== "visible" || Number(style.opacity) <= 0) return false;
        }
        const rect = input.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0 && rect.right > 0 && rect.bottom > 0
          && rect.left < innerWidth && rect.top < innerHeight;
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

      function createButton() {
        if (host || !doc.documentElement) return Boolean(host);
        host = doc.createElement("span");
        const shadow = host.attachShadow({ mode: "closed" });
        button = doc.createElement("button");
        const style = doc.createElement("style");
        style.textContent = `
          :host { all: initial; position: fixed; z-index: 2147483647; pointer-events: none; }
          button { all: initial; box-sizing: border-box; width: 24px; height: 24px;
            display: grid; place-items: center; border: 1px solid #68717d; border-radius: 4px;
            background: #fff; color: #202833; box-shadow: 0 1px 4px #0008;
            cursor: pointer; pointer-events: auto; }
          button:hover, button:focus-visible { background: #e8edf3; outline: 2px solid #475569; }
          svg { display: block; width: 18px; height: 18px; }
        `;
        button.type = "button";
        button.setAttribute("aria-label", "Open Enpass logins");
        button.append(appIcon());
        shadow.append(style, button);
        doc.documentElement.append(host);
        button.addEventListener("pointerdown", (event) => event.preventDefault());
        button.addEventListener("click", (event) => {
          if (!event.isTrusted || !visible || !markedInput || !visibleAndEnabled(markedInput)) return;
          globalThis.__enpassFillTarget = markedInput;
          globalThis.__enpassFillTargetType = markedInput.type;
          postMessage({
            type: "open_logins",
            document_id: globalThis.__enpassDocument,
            document_origin: self.origin,
            username_only: markedInput.type !== "password",
          });
        });
        return true;
      }

      function hide() {
        visible = false;
        if (host) host.style.display = "none";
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

      function position() {
        if (!markedInput || !visibleAndEnabled(markedInput) || !createButton()) {
          hide();
          return;
        }
        adaptButtonToInput(markedInput);
        const rect = markedInput.getBoundingClientRect();
        host.style.left = `${Math.max(0, Math.min(innerWidth - 24, rect.right - 26))}px`;
        host.style.top = `${Math.max(0, Math.min(innerHeight - 24, rect.top + (rect.height - 24) / 2))}px`;
        host.style.display = "block";
        visible = true;
      }

      doc.addEventListener("focusin", (event) => {
        if (event.target === host && markedInput) {
          position();
          return;
        }
        if (isLoginField(event.target) && visibleAndEnabled(event.target)) {
          markedInput = event.target;
          position();
        } else {
          markedInput = null;
          hide();
        }
      }, true);

      doc.addEventListener("focusout", (event) => {
        if (event.target !== markedInput && event.target !== host) return;
        queueMicrotask(() => {
          if (doc.activeElement !== markedInput && doc.activeElement !== host) {
            markedInput = null;
            hide();
          }
        });
      }, true);

      addEventListener("scroll", position, true);
      addEventListener("resize", position);
    }
  }
}
