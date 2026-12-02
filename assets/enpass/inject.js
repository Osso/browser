// Top-frame, main-world document-start script for Enpass passkey sign-in.
"use strict";

{
  const credentials = navigator.credentials;
  const originalGet = credentials?.get?.bind(credentials);
  const REQUEST = "enpass-gui-webauthn-request";
  const CANCEL = "enpass-gui-webauthn-cancel";
  const REPLY = "enpass-gui-webauthn-reply";
  const dispatchEvent = document.dispatchEvent.bind(document);
  const addEventListener = document.addEventListener.bind(document);
  const removeEventListener = document.removeEventListener.bind(document);
  const Event = CustomEvent;
  let pendingId = null;
  let nextId = 0;

  function bufferSourceBytes(source) {
    if (ArrayBuffer.isView(source)) {
      return new Uint8Array(source.buffer, source.byteOffset, source.byteLength);
    }
    if (typeof source?.byteLength !== "number") throw new TypeError("Expected a BufferSource.");
    return new Uint8Array(source);
  }

  function base64urlEncode(source) {
    const bytes = bufferSourceBytes(source);
    let binary = "";
    for (const byte of bytes) binary += String.fromCharCode(byte);
    return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  }

  function bufferOf(text) {
    const binary = atob(text.replace(/-/g, "+").replace(/_/g, "/"));
    return Uint8Array.from(binary, (char) => char.charCodeAt(0)).buffer;
  }

  function describeRequest(publicKey) {
    return {
      challenge: base64urlEncode(publicKey.challenge),
      rp_id: publicKey.rpId ?? location.hostname,
      allow_credentials: (publicKey.allowCredentials ?? []).map((credential) => base64urlEncode(credential.id)),
      user_verification: publicKey.userVerification ?? "preferred",
      timeout: publicKey.timeout,
    };
  }

  function abortReason(signal) {
    return signal.reason === undefined
      ? new DOMException("The passkey request was aborted.", "AbortError")
      : signal.reason;
  }

  function sendEvent(type, message) {
    dispatchEvent(new Event(type, { detail: JSON.stringify(message) }));
  }

  function readReply(event, id) {
    if (event.target !== document || typeof event.detail !== "string") return null;
    try {
      const message = JSON.parse(event.detail);
      return message?.id === id ? message : null;
    } catch {
      return null;
    }
  }

  function requestReply(id, request, signal) {
    return new Promise((resolve, reject) => {
      let timer;
      function cleanup() {
        pendingId = null;
        removeEventListener(REPLY, receive);
        signal?.removeEventListener("abort", abort);
        clearTimeout(timer);
      }
      function receive(event) {
        const message = readReply(event, id);
        if (message === null || pendingId !== id) return;
        cleanup();
        resolve(message.reply);
      }
      function cancel(reason) {
        if (pendingId !== id) return;
        cleanup();
        reject(reason);
        sendEvent(CANCEL, { type: "cancel", id });
      }
      function abort() {
        cancel(abortReason(signal));
      }
      pendingId = id;
      addEventListener(REPLY, receive);
      signal?.addEventListener("abort", abort, { once: true });
      if (request.timeout !== undefined) {
        timer = setTimeout(() => cancel(new DOMException("The passkey request timed out.", "AbortError")), request.timeout);
      }
      sendEvent(REQUEST, { type: "get", id, ...request });
    });
  }

  function askEnpass(request, signal) {
    if (signal?.aborted) return Promise.reject(abortReason(signal));
    if (pendingId !== null) {
      return Promise.reject(new DOMException("A passkey request is already pending.", "NotAllowedError"));
    }
    const id = `${Date.now()}-${nextId++}`;
    return requestReply(id, request, signal);
  }

  function buildResponse(response) {
    const userHandle = response.userHandle === null ? null : bufferOf(response.userHandle);
    const prototype = window.AuthenticatorAssertionResponse?.prototype ?? Object.prototype;
    return Object.create(prototype, {
      clientDataJSON: { value: bufferOf(response.clientDataJSON), enumerable: true },
      authenticatorData: { value: bufferOf(response.authenticatorData), enumerable: true },
      signature: { value: bufferOf(response.signature), enumerable: true },
      userHandle: { value: userHandle, enumerable: true },
    });
  }

  function normalizeReply(reply) {
    return {
      id: reply.credential_id,
      rawId: reply.credential_id,
      type: "public-key",
      authenticatorAttachment: "cross-platform",
      response: {
        clientDataJSON: reply.client_data_json,
        authenticatorData: reply.authenticator_data,
        signature: reply.signature,
        userHandle: reply.user_handle ?? null,
      },
      clientExtensionResults: {},
    };
  }

  function buildCredential(reply) {
    const json = normalizeReply(reply);
    const toJSON = () => ({ ...json, response: { ...json.response }, clientExtensionResults: {} });
    return Object.create(window.PublicKeyCredential.prototype, {
      id: { value: json.id, enumerable: true },
      rawId: { value: bufferOf(json.rawId), enumerable: true },
      type: { value: json.type, enumerable: true },
      authenticatorAttachment: { value: json.authenticatorAttachment, enumerable: true },
      response: { value: buildResponse(json.response), enumerable: true },
      getClientExtensionResults: { value: () => ({}), writable: true, configurable: true },
      toJSON: { value: toJSON, writable: true, configurable: true },
    });
  }

  function fallback(options) {
    if (originalGet) return originalGet(options);
    throw new DOMException("No passkey is available for this request.", "NotAllowedError");
  }

  function resolveReply(reply, options) {
    switch (reply?.type) {
      case "assertion":
        return buildCredential(reply);
      case "no_credential":
      case "unavailable":
      case "error":
        return fallback(options);
      case "denied":
        throw new DOMException("The passkey request was denied in Enpass.", "NotAllowedError");
      case "not_allowed":
        throw new DOMException("The passkey request is not allowed.", "NotAllowedError");
      case "cancelled":
        throw new DOMException("The passkey request was cancelled.", "NotAllowedError");
      default:
        throw new Error(`Unexpected Enpass passkey reply type: ${String(reply?.type)}`);
    }
  }

  const traceGoogle = location.origin === 'https://accounts.google.com';
  function trace(stage) {
    if (traceGoogle) dispatchEvent(new Event('enpass-passkey-stage', {detail: stage}));
  }

  async function get(options) {
    trace(options?.publicKey ? (options.mediation === 'conditional' ? 'conditional' : 'explicit') : 'other-get');
    const handled = options?.publicKey && options.mediation !== "conditional";
    if (!handled) return fallback(options);

    if (options.signal?.aborted) { trace('aborted'); throw abortReason(options.signal); }
    let request;
    try { request = describeRequest(options.publicKey); } catch (error) { trace('describe-error'); throw error; }
    trace('encoded');
    const reply = await askEnpass(request, options.signal);
    if (options.signal?.aborted) throw abortReason(options.signal);
    return resolveReply(reply, options);
  }

  async function create() {
    throw new DOMException("Passkey creation is not supported.", "NotSupportedError");
  }

  function installCredentialAPI() {
    if (!window.PublicKeyCredential) {
      window.PublicKeyCredential = class PublicKeyCredential {
        static async isUserVerifyingPlatformAuthenticatorAvailable() { return false; }
        static async isConditionalMediationAvailable() { return false; }
      };
    }
    if (credentials) {
      credentials.get = get;
    } else {
      Object.defineProperty(navigator, "credentials", { value: { get, create }, configurable: true });
    }
  }

  installCredentialAPI();
  if (traceGoogle) {
    document.addEventListener('DOMContentLoaded', () => {
      trace('installed');
      trace(typeof window.PublicKeyCredential.parseRequestOptionsFromJSON === 'function' ? 'json-parser' : 'no-json-parser');
      trace(typeof window.PublicKeyCredential.getClientCapabilities === 'function' ? 'capabilities' : 'no-capabilities');
    }, {once: true});
    const classify = (message) => {
      if (typeof message !== 'string') return;
      if (message.includes('parseRequestOptionsFromJSON')) trace('parser-error');
      else if (message.includes('getClientCapabilities')) trace('capabilities-error');
      else trace('page-error');
    };
    window.addEventListener('error', e => classify(e.message));
    window.addEventListener('unhandledrejection', e => classify(e.reason?.message));
  }
}
